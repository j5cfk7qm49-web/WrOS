//! Versioned output directory publishing for Markdown exports.
//!
//! The chosen export folder is never moved or replaced. It holds:
//!
//! ```text
//! <chosen folder>/
//!   .wros-markdown-export   marker file (written once, if missing)
//!   LATEST.txt              one line: the name of the newest complete folder, e.g. "export-0007"
//!   .wros-markdown-export.readers   empty lock file that readers share while they read
//!   export-0007/            the Markdown files of the newest complete export
//! ```
//!
//! Publishing one export runs in six steps:
//!
//! 1. Validate the chosen folder (missing, empty, or carrying [`EXPORT_MARKER`]
//!    are allowed; a non-folder, symlink, or folder of other files is refused).
//!    If the folder is missing and a sibling `.<name>.previous-*` backup from
//!    an interrupted legacy swap exists, put the newest one back first.
//! 2. Write [`EXPORT_MARKER`] if it is missing and sync it.
//! 3. Stage files inside `<chosen>/.staging-<pid>-<seq>/`, which starts with
//!    the exporter's own folder marker, syncing each file and the staging
//!    directory. Cancellation or a write error removes the
//!    staging directory and leaves everything else unchanged.
//! 4. Pick the next free `export-NNNN` name (four digits, wider if needed) and
//!    rename the staging directory to it without replacing anything, then sync
//!    the chosen folder.
//! 5. Write `.wros-latest.tmp-<pid>-<seq>` inside the newly promoted
//!    `export-NNNN` folder with the new folder name and a newline, sync it and
//!    the folder, atomically rename it over [`LATEST_FILENAME`] in the chosen
//!    folder, and sync the chosen folder.
//! 6. Best-effort cleanup: remove every older `export-NNNN` folder that
//!    carries the exporter's own folder marker, and stale
//!    `.staging-<pid>-<seq>` folders that carry it, then sync the chosen
//!    folder. Any temporary pointer left after a crash sits inside its owned
//!    folder and goes with it. Anything else in the chosen folder, such as a
//!    file the writer saved there, old loose `LATEST.txt.tmp-*` files, or the
//!    pages of an old flat export, is left alone. Cleanup failures never fail
//!    the export.
//!
//! An export can be told what `LATEST.txt` must still say when it publishes
//! ([`StagingDir::expecting`]). If another export changed it meanwhile, the
//! export fails before step 4 and leaves that export in place.
//!
//! Steps 4 to 6 hold an exclusive lock on [`EXPORT_MARKER`], so exports to
//! the same folder publish one at a time.
//!
//! Readers that call [`open_latest_markdown_export`] hold a shared lock on
//! [`EXPORT_READERS_LOCK`] until they drop the returned value. Step 6 removes
//! older `export-*` folders only while it holds that file's exclusive lock,
//! and leaves them for a later export when a reader holds it, so a folder a
//! reader was given is never removed while that reader is still using it.
//!
//! A stop at any point leaves [`LATEST_FILENAME`] naming a complete export (or
//! absent on a first export). Leftovers are removed by the next successful
//! export.

use std::borrow::Cow;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::graph::query::CancelHandle;
use crate::storage;

use super::ExportError;

static STAGING_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Hidden file that marks a folder as a Markdown export this exporter owns
/// and may manage.
pub const EXPORT_MARKER: &str = ".wros-markdown-export";

/// Pointer file inside the chosen folder naming the newest complete
/// `export-NNNN` folder.
pub const LATEST_FILENAME: &str = "LATEST.txt";

/// Empty file in the chosen folder that readers lock shared while they read
/// an export, and that cleanup locks exclusively before it removes older
/// exports. Cleanup never removes it.
pub const EXPORT_READERS_LOCK: &str = ".wros-markdown-export.readers";

const EXPORT_DIR_PREFIX: &str = "export-";
const STAGING_PREFIX: &str = ".staging-";
const LATEST_TMP_PREFIX: &str = ".wros-latest.tmp-";

const EXPORT_MARKER_TEXT: &[u8] = b"This folder is a WrOS Brain Markdown export.\n\
Exporting to it again replaces the numbered export folders it made.\n";

/// Hidden file inside each staging and `export-NNNN` folder this exporter
/// made. Cleanup removes a numbered folder only when it carries this file, so
/// a folder of the writer's own that happens to be named `export-0042` stays.
const EXPORT_FOLDER_MARKER: &str = ".wros-markdown-export-folder";

/// Maximum byte length of a valid `LATEST.txt` pointer
/// file (`export-` + up to 20 digits + CRLF is 29 bytes; 64 leaves ample room
/// while bounding reads of unknown files).
const MAX_LATEST_POINTER_BYTES: u64 = 64;

/// Identity of a real directory on disk (device and inode on Unix).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FolderIdentity {
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

impl FolderIdentity {
    pub(crate) fn from_metadata(meta: &fs::Metadata) -> Self {
        #[cfg(unix)]
        {
            let (dev, ino) = identity(meta);
            Self { dev, ino }
        }
        #[cfg(not(unix))]
        {
            let _ = meta;
            Self {}
        }
    }
}

/// What `LATEST.txt` must say when an export publishes, so it replaces only
/// the earlier export the writer agreed to replace.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LatestBeforeExport {
    /// Publish whatever `LATEST.txt` says.
    #[default]
    Unchecked,
    /// `LATEST.txt` must still be missing.
    Missing,
    /// `LATEST.txt` must still name this `export-NNNN` folder.
    Names(String),
}

/// What folder identity an export expects at its chosen destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExpectedFolder {
    /// The destination folder did not exist (and had no marked backup) when
    /// the writer chose it.
    Missing,
    /// The destination folder (or the marked backup that will be put back)
    /// had this exact identity on disk when the writer chose it.
    Identity(FolderIdentity),
}

/// What `LATEST.txt` (and the `export-NNNN` folder it names) an export
/// expects when it publishes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExpectedLatest {
    /// `LATEST.txt` was absent when the writer chose the folder.
    Missing,
    /// `LATEST.txt` named this `export-NNNN` folder, which had this identity.
    Export {
        name: String,
        identity: FolderIdentity,
    },
}

/// The exact folder and earlier export the writer consented to replace (or
/// confirmed was absent/empty). Checked under the publication lock immediately
/// before commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportConsent {
    pub folder: ExpectedFolder,
    pub latest: ExpectedLatest,
}

/// Result of inspecting a chosen export destination once before starting or
/// asking for confirmation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DestinationCheck {
    /// Missing or empty folder: no confirmation needed, but still bound to the
    /// recorded [`ExportConsent`] so an export arriving meanwhile is kept.
    Ready(ExportConsent),
    /// Earlier WrOS export (or marked interrupted-swap backup): ask the writer
    /// before replacing, bound to the recorded [`ExportConsent`].
    NeedsConfirm(ExportConsent),
}

pub(crate) const REPLACED_AFTER_CHOICE_HINT: &str = "after you chose it, so it was kept";

pub(crate) fn replaced_after_choice_error(destination: &Path) -> ExportError {
    ExportError::InvalidDestination(format!(
        "another Markdown export was saved to '{}' after you chose it, so it was kept.          Export again to replace it",
        destination.display()
    ))
}

/// Identity of a regular file exclusively created by an [`ExportSink`],
/// obtained directly from the opened file handle (never from a path lookup).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreatedFileIdentity {
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

impl CreatedFileIdentity {
    /// Capture the on-disk identity of a file handle just opened with
    /// `create_new(true)`.
    pub fn from_file(file: &File) -> io::Result<Self> {
        #[cfg(unix)]
        {
            let (dev, ino) = identity(&file.metadata()?);
            Ok(Self { dev, ino })
        }
        #[cfg(not(unix))]
        {
            let _ = file;
            Ok(Self {})
        }
    }
}

/// Abstraction over writing files into the staging directory so tests can
/// inject deterministic write failures without modifying filesystem permissions.
pub trait ExportSink {
    /// Exclusively create `filename` inside `dir` and write `contents`.
    ///
    /// Returns the identity of the file this sink actually created (taken from
    /// the opened handle, never from a path lookup) — even when a subsequent
    /// write or sync on that handle fails — or `None` when no file was created
    /// (for example on `AlreadyExists`).
    fn write_file(
        &mut self,
        dir: &Path,
        filename: &str,
        contents: &[u8],
    ) -> (Option<CreatedFileIdentity>, io::Result<()>);
}

/// Default durable filesystem sink: writes each file and calls `sync_all`.
#[derive(Debug, Default)]
pub struct FsExportSink;

impl ExportSink for FsExportSink {
    fn write_file(
        &mut self,
        dir: &Path,
        filename: &str,
        contents: &[u8],
    ) -> (Option<CreatedFileIdentity>, io::Result<()>) {
        let path = dir.join(filename);
        // `create_new` never follows a link or reuses a file already there,
        // so nothing outside the staging folder can be written through.
        let mut file = match File::options().write(true).create_new(true).open(&path) {
            Ok(file) => file,
            Err(err) => return (None, Err(err)),
        };
        let created = match CreatedFileIdentity::from_file(&file) {
            Ok(id) => Some(id),
            Err(err) => return (None, Err(err)),
        };
        let res = file.write_all(contents).and_then(|()| file.sync_all());
        (created, res)
    }
}

/// The newest complete export, held open for reading. Exports to the same
/// folder do not remove [`LatestMarkdownExport::path`] until this value is
/// dropped.
#[derive(Debug)]
pub struct LatestMarkdownExport {
    path: PathBuf,
    _readers: File,
}

impl LatestMarkdownExport {
    /// The `export-NNNN` folder that [`LATEST_FILENAME`] named when this
    /// value was opened.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Like [`latest_markdown_export`], but keeps the folder it returns in place
/// until the returned value is dropped: it holds a shared lock on
/// [`EXPORT_READERS_LOCK`], and cleanup removes older exports only under that
/// file's exclusive lock. Returns `Ok(None)` if the chosen folder or
/// [`LATEST_FILENAME`] does not exist.
pub fn open_latest_markdown_export(chosen: &Path) -> io::Result<Option<LatestMarkdownExport>> {
    let readers = match open_readers_lock(chosen) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    readers.lock_shared()?;
    Ok(
        latest_markdown_export(chosen)?.map(|path| LatestMarkdownExport {
            path,
            _readers: readers,
        }),
    )
}

/// Open a regular file at `path` for reading without following symlinks.
fn open_regular_no_follow(path: &Path) -> io::Result<File> {
    let meta = path.symlink_metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("'{}' is not a regular file", path.display()),
        ));
    }
    #[cfg(all(target_os = "linux", feature = "runtime"))]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)?
    };
    #[cfg(not(all(target_os = "linux", feature = "runtime")))]
    let file = File::open(path)?;
    let opened = file.metadata()?;
    if !opened.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("'{}' is not a regular file", path.display()),
        ));
    }
    #[cfg(unix)]
    if identity(&opened) != identity(&meta) {
        return Err(io::Error::other(format!(
            "'{}' changed while it was being opened",
            path.display()
        )));
    }
    Ok(file)
}

/// Open [`EXPORT_READERS_LOCK`] in `chosen`, creating it if it is missing,
/// without ever following a symlink.
fn open_readers_lock(chosen: &Path) -> io::Result<File> {
    let path = chosen.join(EXPORT_READERS_LOCK);
    match open_regular_no_follow(&path) {
        Ok(file) => Ok(file),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            match OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(file) => Ok(file),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                    open_regular_no_follow(&path)
                }
                Err(err) => Err(err),
            }
        }
        Err(err) => Err(err),
    }
}

/// Read [`LATEST_FILENAME`] inside `chosen` and return the complete versioned
/// export folder it names, or `Ok(None)` if [`LATEST_FILENAME`] does not exist.
///
/// A later export to the same folder may remove the returned folder. To read
/// its files, use [`open_latest_markdown_export`], which keeps it in place.
///
/// Refuses any value that is not a plain `export-NNNN` folder name (at least
/// four ASCII digits, with no path separators or `..`).
pub fn latest_markdown_export(chosen: &Path) -> io::Result<Option<PathBuf>> {
    let latest_path = chosen.join(LATEST_FILENAME);
    let raw = match fs::read_to_string(&latest_path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let name = strip_single_trailing_newline(&raw);
    if !is_valid_export_dir_name(name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "Invalid Markdown export pointer in '{}': {name:?}",
                latest_path.display()
            ),
        ));
    }
    Ok(Some(chosen.join(name)))
}

/// A fresh staging directory inside the chosen export folder that removes
/// itself automatically if dropped before step 4 promotes it.
/// One regular file created inside a [`StagingDir`], bound to its on-disk
/// identity so uncommitted cleanup removes only what this export made.
struct CreatedEntry {
    name: String,
    #[cfg(unix)]
    id: (u64, u64),
}

pub struct StagingDir {
    destination: PathBuf,
    /// The staging folder's name inside `destination`.
    path: PathBuf,
    /// The staging folder itself, held open so writes go into it even if its
    /// name is later replaced, and so promotion can check it is still there.
    held: HeldFolder,
    /// Every file this `StagingDir` created, each checked by identity before
    /// uncommitted cleanup unlinks it.
    created_entries: Vec<CreatedEntry>,
    committed: bool,
    /// What `LATEST.txt` must say when this export publishes.
    expected_latest: LatestBeforeExport,
    /// The exact folder and earlier export identity the writer consented to.
    consent: Option<ExportConsent>,
}

/// A folder held open, with its identity on disk.
struct HeldFolder {
    folder: File,
    #[cfg(unix)]
    identity: (u64, u64),
}

impl HeldFolder {
    /// Open the folder just made at `path`, refusing a link or anything that
    /// changed between looking at it and opening it.
    fn open(path: &Path) -> io::Result<Self> {
        let before = path.symlink_metadata()?;
        if !before.is_dir() {
            return Err(io::Error::other(format!(
                "'{}' is not a folder",
                path.display()
            )));
        }
        let folder = File::open(path)?;
        let held = Self {
            #[cfg(unix)]
            identity: identity(&folder.metadata()?),
            folder,
        };
        if !held.is_at(path)? {
            return Err(io::Error::other(format!(
                "'{}' changed while it was being opened",
                path.display()
            )));
        }
        Ok(held)
    }

    fn folder_identity(&self) -> FolderIdentity {
        #[cfg(unix)]
        {
            FolderIdentity {
                dev: self.identity.0,
                ino: self.identity.1,
            }
        }
        #[cfg(not(unix))]
        {
            FolderIdentity {}
        }
    }

    /// Whether `path` names this folder itself, not a link or another folder.
    fn is_at(&self, path: &Path) -> io::Result<bool> {
        let meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(err),
        };
        #[cfg(unix)]
        return Ok(meta.is_dir() && identity(&meta) == self.identity);
        #[cfg(not(unix))]
        return Ok(meta.is_dir());
    }

    /// A path that reaches this folder through the open handle where the
    /// system offers one, so a replaced name cannot redirect it.
    fn path_or<'a>(&self, name: &'a Path) -> Cow<'a, Path> {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            let through = Path::new("/proc/self/fd").join(self.folder.as_raw_fd().to_string());
            if through.exists() {
                return Cow::Owned(through);
            }
        }
        Cow::Borrowed(name)
    }
}

#[cfg(unix)]
fn identity(meta: &fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}

impl StagingDir {
    /// Validate `destination`, ensure the marker exists, and create a fresh
    /// `.staging-<pid>-<seq>` directory inside `destination`.
    #[cfg(test)]
    pub fn create_for(destination: &Path) -> Result<Self, ExportError> {
        Self::create_for_with_consent(destination, None)
    }

    /// Like [`Self::create_for`], binding the export to `consent` recorded
    /// when the writer chose the folder (including the missing/empty case).
    pub fn create_for_with_consent(
        destination: &Path,
        mut consent: Option<ExportConsent>,
    ) -> Result<Self, ExportError> {
        let (parent, name) = validate_destination(destination)?;
        fs::create_dir_all(&parent)?;
        match consent.as_ref().map(|c| c.folder) {
            Some(ExpectedFolder::Missing) => {
                if destination.symlink_metadata().is_ok()
                    || newest_marked_backup(&parent, &name)?.is_some()
                {
                    return Err(replaced_after_choice_error(destination));
                }
                match fs::create_dir(destination) {
                    Ok(()) => storage::sync_directory(&parent)?,
                    Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                        return Err(replaced_after_choice_error(destination));
                    }
                    Err(err) => return Err(ExportError::Io(err)),
                }
                let created = HeldFolder::open(destination)?;
                if let Some(c) = consent.as_mut() {
                    c.folder = ExpectedFolder::Identity(created.folder_identity());
                }
            }
            Some(ExpectedFolder::Identity(expected_id)) => {
                recover_interrupted_swap_matching(&parent, &name, destination, Some(expected_id))?;
                let meta = match destination.symlink_metadata() {
                    Ok(meta) => meta,
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {
                        return Err(replaced_after_choice_error(destination));
                    }
                    Err(err) => return Err(ExportError::Io(err)),
                };
                if !meta.is_dir() {
                    return Err(ExportError::InvalidDestination(format!(
                        "Export destination '{}' exists and is not a directory",
                        destination.display()
                    )));
                }
                if FolderIdentity::from_metadata(&meta) != expected_id {
                    return Err(replaced_after_choice_error(destination));
                }
                check_replaceable(destination)?;
            }
            None => {
                recover_interrupted_swap(&parent, &name, destination)?;
                check_replaceable(destination)?;
                match destination.symlink_metadata() {
                    Ok(_) => {}
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {
                        fs::create_dir(destination)?;
                        storage::sync_directory(&parent)?;
                    }
                    Err(err) => return Err(ExportError::Io(err)),
                }
            }
        }

        ensure_marker(destination)?;

        let pid = std::process::id();
        for _ in 0..1024 {
            let seq = STAGING_COUNTER.fetch_add(1, Ordering::Relaxed);
            let candidate = destination.join(format!("{STAGING_PREFIX}{pid}-{seq}"));
            match fs::create_dir(&candidate) {
                Ok(()) => {
                    #[cfg(test)]
                    if let Some(hook) = test_hooks::take_after_staging_mkdir() {
                        hook(&candidate);
                    }
                    // Until ownership is proven via `HeldFolder::open` and
                    // `mark_as_exporter_folder`, never recursively delete
                    // `candidate`: another process may have replaced it.
                    let held = match HeldFolder::open(&candidate) {
                        Ok(held) => held,
                        Err(err) => return Err(ExportError::Io(err)),
                    };
                    // A folder we just created must be empty. If anything is
                    // already inside, another process replaced it between
                    // `create_dir` and `open`; abandon it untouched.
                    if fs::read_dir(held.path_or(&candidate))?.next().is_some() {
                        return Err(ExportError::Io(io::Error::other(format!(
                            "The Markdown export's staging folder '{}' was replaced before it was initialized",
                            candidate.display()
                        ))));
                    }
                    let marker_entry = match mark_as_exporter_folder(&held, &candidate) {
                        Ok(entry) => entry,
                        Err(err) => {
                            if held.is_at(&candidate).unwrap_or(false) {
                                let _ = fs::remove_dir(&candidate);
                            }
                            return Err(ExportError::Io(err));
                        }
                    };
                    return Ok(Self {
                        destination: destination.to_path_buf(),
                        path: candidate,
                        held,
                        created_entries: vec![marker_entry],
                        committed: false,
                        expected_latest: LatestBeforeExport::Unchecked,
                        consent,
                    });
                }
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(ExportError::Io(err)),
            }
        }
        Err(ExportError::Io(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Could not allocate a unique Markdown export staging directory",
        )))
    }

    /// Publish only if `LATEST.txt` still says `expected` when this export
    /// publishes, so an export another WrOS published meanwhile is kept.
    #[must_use]
    pub fn expecting(mut self, expected: LatestBeforeExport) -> Self {
        self.expected_latest = expected;
        self
    }

    /// Where to write the staged files: the staging folder itself, reached
    /// through its open handle where the system allows.
    pub fn path(&self) -> Cow<'_, Path> {
        self.held.path_or(&self.path)
    }

    /// Write a single staged file via `sink` and record its handle-derived
    /// identity so uncommitted cleanup removes only entries this export
    /// actually created.
    pub fn write_file<S: ExportSink>(
        &mut self,
        sink: &mut S,
        filename: &str,
        contents: &[u8],
    ) -> io::Result<()> {
        let dir = self.path().into_owned();
        #[cfg(test)]
        if let Some(hook) = test_hooks::take_before_sink_write() {
            hook(&dir.join(filename));
        }
        let (created, res) = sink.write_file(&dir, filename, contents);
        if let Some(id) = created {
            self.created_entries.push(CreatedEntry {
                name: filename.to_owned(),
                #[cfg(unix)]
                id: (id.dev, id.ino),
            });
        }
        res
    }

    /// Sync the staging directory, promote it to the next `export-NNNN` folder,
    /// atomically replace `LATEST.txt`, and clean up superseded exports.
    ///
    /// Returns the path of the newly published `export-NNNN` folder.
    #[cfg(test)]
    pub fn publish(self, cancel: &CancelHandle) -> Result<PathBuf, ExportError> {
        self.publish_tracking_commit(cancel, None)
    }

    /// Like [`Self::publish`], setting `committing` to `true` immediately before
    /// the atomic `LATEST.txt` rename (the commit point) after which `Esc` can
    /// no longer stop the export.
    pub fn publish_tracking_commit(
        self,
        cancel: &CancelHandle,
        committing: Option<&AtomicBool>,
    ) -> Result<PathBuf, ExportError> {
        #[cfg(test)]
        if let Some(before_commit) = test_hooks::take_before_commit() {
            return self.publish_with_hooks(
                cancel,
                committing,
                PublishHooks {
                    stop: PublishStop::None,
                    before_commit: Some(before_commit),
                },
            );
        }
        self.publish_with_hooks(cancel, committing, PublishHooks::default())
    }

    fn publish_with_hooks<F>(
        mut self,
        cancel: &CancelHandle,
        committing: Option<&AtomicBool>,
        hooks: PublishHooks<F>,
    ) -> Result<PathBuf, ExportError>
    where
        F: FnOnce(&Path),
    {
        if cancel.is_cancelled() {
            return Err(ExportError::Cancelled);
        }

        self.held.folder.sync_all()?;

        if cancel.is_cancelled() {
            return Err(ExportError::Cancelled);
        }

        // Steps 4 to 6 run under an exclusive lock on the marker file, so a
        // second export cannot remove this folder between its promotion and
        // the pointer update, or move LATEST.txt back to an older folder.
        let _publication = lock_publication(&self.destination, cancel)?;

        if cancel.is_cancelled() {
            return Err(ExportError::Cancelled);
        }

        // Under the lock, so no other export can change LATEST.txt between
        // this check and step 5. Verify any existing LATEST.txt is one WrOS
        // made (Invariant 1) and matches the writer's recorded consent
        // (Invariant 2) before promoting.
        let inspected_before_promote = inspect_owned_latest(&self.destination)?;
        self.check_consent_unchanged_with(inspected_before_promote.as_ref())?;
        self.check_latest_unchanged_with(inspected_before_promote.as_ref())?;

        // Step 4: rename staging directory to the next free export-NNNN folder.
        let (version_name, version_path) = self.promote_to_versioned_dir()?;
        storage::sync_directory(&self.destination)?;

        if let Some(before_commit) = hooks.before_commit {
            before_commit(&self.destination);
        }
        // Invariant 3: check cancellation after step 4's sync and immediately
        // before step 5. If cancelled, remove the just-promoted unreferenced
        // folder while holding the publication lock and leave LATEST.txt intact.
        if cancel.is_cancelled() {
            self.remove_created_entries_from(&version_path);
            let _ = storage::sync_directory(&self.destination);
            return Err(ExportError::Cancelled);
        }
        if hooks.stop == PublishStop::AfterStep4 {
            return Err(ExportError::Io(io::Error::other(
                "injected stop after step 4",
            )));
        }

        // Re-verify ownership (Invariant 1) and consent (Invariant 2)
        // immediately before updating LATEST.txt at the commit point.
        let inspected_latest = match inspect_owned_latest(&self.destination).and_then(|inspected| {
            self.check_consent_unchanged_with(inspected.as_ref())?;
            self.check_latest_unchanged_with(inspected.as_ref())?;
            Ok(inspected)
        }) {
            Ok(inspected) => inspected,
            Err(err) => {
                self.remove_created_entries_from(&version_path);
                let _ = storage::sync_directory(&self.destination);
                return Err(err);
            }
        };
        // Step 5: atomically update LATEST.txt to point at the new folder.
        if let Err(err) = commit_latest_pointer(
            &self.destination,
            &self.held,
            &version_path,
            &version_name,
            inspected_latest.as_ref(),
            cancel,
            committing,
        ) {
            if matches!(err, ExportError::Cancelled) || err.is_replaced_after_choice() {
                self.remove_created_entries_from(&version_path);
                let _ = storage::sync_directory(&self.destination);
            }
            return Err(err);
        }
        // The export is there now, whatever this says. If it may not outlast a power cut, the one
        // before it stays as well.
        let durable = storage::sync_directory(&self.destination).is_ok();

        if hooks.stop == PublishStop::AfterStep5 {
            return Err(ExportError::Io(io::Error::other(
                "injected stop after step 5",
            )));
        }

        // Step 6: best-effort cleanup of old exports and leftovers.
        if durable {
            cleanup_old_exports(&self.destination, &version_name);
        }

        Ok(version_path)
    }

    fn promote_to_versioned_dir(&mut self) -> Result<(String, PathBuf), ExportError> {
        let mut next = highest_export_number(&self.destination)?
            .checked_add(1)
            .ok_or_else(|| {
                ExportError::Io(io::Error::other("Markdown export counter overflowed"))
            })?;
        for _ in 0..1024 {
            let name = format!("{EXPORT_DIR_PREFIX}{next:04}");
            let candidate = self.destination.join(&name);
            match candidate.symlink_metadata() {
                Ok(_) => {
                    next = next.checked_add(1).ok_or_else(|| {
                        ExportError::Io(io::Error::other("Markdown export counter overflowed"))
                    })?;
                    continue;
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(ExportError::Io(err)),
            }
            if !self.held.is_at(&self.path)? {
                return Err(self.replaced());
            }
            match fs::rename(&self.path, &candidate) {
                Ok(()) => {
                    self.committed = true;
                    if !self.held.is_at(&candidate)? {
                        return Err(self.replaced());
                    }
                    return Ok((name, candidate));
                }
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::AlreadyExists | io::ErrorKind::DirectoryNotEmpty
                    ) =>
                {
                    next = next.checked_add(1).ok_or_else(|| {
                        ExportError::Io(io::Error::other("Markdown export counter overflowed"))
                    })?;
                    continue;
                }
                Err(err) => return Err(ExportError::Io(err)),
            }
        }
        Err(ExportError::Io(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Could not allocate a unique versioned Markdown export directory",
        )))
    }
}

impl StagingDir {
    /// Fail when `LATEST.txt` no longer says what this export was told to
    /// expect: another export was published since the writer chose the
    /// folder, and they did not agree to replace that one.
    /// Fail when the destination folder identity, `LATEST.txt` pointer, or the
    /// identity of the `export-NNNN` folder it names no longer matches the
    /// consent recorded when the writer chose the folder (Invariant 2).
    fn check_consent_unchanged_with(
        &self,
        current_latest: Option<&InspectedLatest>,
    ) -> Result<(), ExportError> {
        let Some(consent) = &self.consent else {
            return Ok(());
        };
        let meta = match self.destination.symlink_metadata() {
            Ok(meta) if meta.is_dir() => meta,
            Ok(_) => return Err(replaced_after_choice_error(&self.destination)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                return Err(replaced_after_choice_error(&self.destination));
            }
            Err(err) => return Err(ExportError::Io(err)),
        };
        let current_folder = FolderIdentity::from_metadata(&meta);
        match consent.folder {
            ExpectedFolder::Identity(expected_id) if current_folder == expected_id => {}
            _ => return Err(replaced_after_choice_error(&self.destination)),
        }
        let matches = match (&consent.latest, current_latest) {
            (ExpectedLatest::Missing, None) => true,
            (
                ExpectedLatest::Export {
                    name: expected_name,
                    identity: expected_id,
                },
                Some(current),
            ) => current.name == *expected_name && current.folder_identity == *expected_id,
            _ => false,
        };
        if matches {
            Ok(())
        } else {
            Err(replaced_after_choice_error(&self.destination))
        }
    }

    fn check_latest_unchanged_with(
        &self,
        current_latest: Option<&InspectedLatest>,
    ) -> Result<(), ExportError> {
        let expected = match &self.expected_latest {
            LatestBeforeExport::Unchecked => return Ok(()),
            LatestBeforeExport::Missing => None,
            LatestBeforeExport::Names(name) => Some(name.as_str()),
        };
        let current = current_latest.map(|latest| latest.name.as_str());
        if current == expected {
            return Ok(());
        }
        Err(replaced_after_choice_error(&self.destination))
    }

    fn replaced(&self) -> ExportError {
        ExportError::Io(io::Error::other(format!(
            "The Markdown export's staging folder '{}' was replaced while it was in use",
            self.path.display()
        )))
    }

    /// Best-effort cleanup of only the entries this [`StagingDir`] created,
    /// each checked against its recorded identity, followed by a non-recursive
    /// `fs::remove_dir`. If anything else is inside, the folder stays.
    fn remove_created_entries_from(&self, dir_name: &Path) {
        let Cow::Owned(inside) = self.held.path_or(dir_name) else {
            if self.held.is_at(dir_name).unwrap_or(false) {
                for entry in &self.created_entries {
                    let path = dir_name.join(&entry.name);
                    #[cfg(unix)]
                    let ours = path
                        .symlink_metadata()
                        .is_ok_and(|meta| meta.is_file() && identity(&meta) == entry.id);
                    #[cfg(not(unix))]
                    let ours = path.symlink_metadata().is_ok_and(|meta| meta.is_file());
                    if ours {
                        let _ = fs::remove_file(&path);
                    }
                }
                let _ = fs::remove_dir(dir_name);
            }
            return;
        };
        for entry in &self.created_entries {
            let path = inside.join(&entry.name);
            #[cfg(unix)]
            let ours = path
                .symlink_metadata()
                .is_ok_and(|meta| meta.is_file() && identity(&meta) == entry.id);
            #[cfg(not(unix))]
            let ours = path.symlink_metadata().is_ok_and(|meta| meta.is_file());
            if ours {
                let _ = fs::remove_file(&path);
            }
        }
        if self.held.is_at(dir_name).unwrap_or(false) {
            let _ = fs::remove_dir(dir_name);
        }
    }
}

impl Drop for StagingDir {
    fn drop(&mut self) {
        if !self.committed {
            self.remove_created_entries_from(&self.path);
        }
    }
}

impl HeldFolder {
    /// Best-effort removal of this folder from `name`. Its contents are
    /// removed only through the open handle, and the name is then removed
    /// only as an empty folder, so a folder someone else put under the name
    /// keeps its contents. Where the system offers no path through the handle,
    /// the contents stay for the writer to remove.
    fn remove_from(&self, name: &Path) {
        let Cow::Owned(inside) = self.path_or(name) else {
            if self.is_at(name).unwrap_or(false) {
                let _ = fs::remove_dir(name);
            }
            return;
        };
        if let Ok(entries) = fs::read_dir(&inside) {
            for entry in entries.flatten() {
                let path = inside.join(entry.file_name());
                let _ = match entry.file_type() {
                    Ok(kind) if kind.is_dir() => fs::remove_dir_all(&path),
                    _ => fs::remove_file(&path),
                };
            }
        }
        if self.is_at(name).unwrap_or(false) {
            let _ = fs::remove_dir(name);
        }
    }
}

/// A hook other modules' tests can set to act between promotion and the
/// pointer update of the next export published on this thread.
#[cfg(test)]
pub(crate) mod test_hooks {
    use std::cell::RefCell;
    use std::path::Path;

    type Hook = Box<dyn FnOnce(&Path)>;

    thread_local! {
        static BEFORE_COMMIT: RefCell<Option<Hook>> = const { RefCell::new(None) };
        static AFTER_STAGING_MKDIR: RefCell<Option<Hook>> = const { RefCell::new(None) };
        static BEFORE_SINK_WRITE: RefCell<Option<Hook>> = const { RefCell::new(None) };
        static BEFORE_LATEST_RENAME: RefCell<Option<Hook>> = const { RefCell::new(None) };
        static BEFORE_ROLLBACK: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    pub(super) fn set_before_sink_write(hook: impl FnOnce(&Path) + 'static) {
        BEFORE_SINK_WRITE.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    pub(super) fn take_before_sink_write() -> Option<Hook> {
        BEFORE_SINK_WRITE.with(|slot| slot.borrow_mut().take())
    }

    #[cfg(all(target_os = "linux", feature = "runtime"))]
    pub(super) fn set_before_rollback(hook: impl FnOnce(&Path) + 'static) {
        BEFORE_ROLLBACK.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    pub(super) fn take_before_rollback() -> Option<Hook> {
        BEFORE_ROLLBACK.with(|slot| slot.borrow_mut().take())
    }

    pub(super) fn set_before_latest_rename(hook: impl FnOnce(&Path) + 'static) {
        BEFORE_LATEST_RENAME.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    pub(super) fn take_before_latest_rename() -> Option<Hook> {
        BEFORE_LATEST_RENAME.with(|slot| slot.borrow_mut().take())
    }

    pub(super) fn set_after_staging_mkdir(hook: impl FnOnce(&Path) + 'static) {
        AFTER_STAGING_MKDIR.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    pub(super) fn take_after_staging_mkdir() -> Option<Hook> {
        AFTER_STAGING_MKDIR.with(|slot| slot.borrow_mut().take())
    }

    #[cfg(feature = "runtime")]
    pub(crate) fn set_before_commit(hook: impl FnOnce(&Path) + 'static) {
        BEFORE_COMMIT.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    pub(super) fn take_before_commit() -> Option<Hook> {
        BEFORE_COMMIT.with(|slot| slot.borrow_mut().take())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PublishStop {
    #[default]
    None,
    AfterStep4,
    AfterStep5,
}

struct PublishHooks<F = fn(&Path)> {
    stop: PublishStop,
    before_commit: Option<F>,
}

impl Default for PublishHooks<fn(&Path)> {
    fn default() -> Self {
        Self {
            stop: PublishStop::None,
            before_commit: None,
        }
    }
}

#[cfg(test)]
std::thread_local! {
    static LOCK_BLOCKED: std::cell::Cell<Option<std::sync::mpsc::Sender<()>>> =
        const { std::cell::Cell::new(None) };
}

/// Take the exclusive publication lock for `destination`: a lock on its
/// [`EXPORT_MARKER`] file, which every export writes before staging and
/// cleanup never removes. Dropping the returned file releases the lock.
fn lock_publication(destination: &Path, cancel: &CancelHandle) -> Result<File, ExportError> {
    let marker = open_regular_no_follow(&destination.join(EXPORT_MARKER))?;
    let mut backoff = std::time::Duration::from_millis(5);
    let max_backoff = std::time::Duration::from_millis(50);
    loop {
        if cancel.is_cancelled() {
            return Err(ExportError::Cancelled);
        }
        match marker.try_lock() {
            Ok(()) => {
                if cancel.is_cancelled() {
                    return Err(ExportError::Cancelled);
                }
                return Ok(marker);
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                #[cfg(test)]
                if let Some(sender) = LOCK_BLOCKED.take() {
                    sender.send(()).unwrap();
                }
                std::thread::sleep(backoff);
                backoff = (backoff * 2).min(max_backoff);
            }
            Err(std::fs::TryLockError::Error(err)) => return Err(err.into()),
        }
    }
}

fn strip_single_trailing_newline(raw: &str) -> &str {
    let trimmed = raw.strip_suffix('\n').unwrap_or(raw);
    trimmed.strip_suffix('\r').unwrap_or(trimmed)
}

fn parse_export_dir_number(name: &str) -> Option<u64> {
    let suffix = name.strip_prefix(EXPORT_DIR_PREFIX)?;
    if suffix.len() < 4 || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    suffix.parse::<u64>().ok()
}

fn is_valid_export_dir_name(name: &str) -> bool {
    parse_export_dir_number(name).is_some()
}

fn highest_export_number(dir: &Path) -> io::Result<u64> {
    let mut highest = 0u64;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if let Some(name) = entry.file_name().to_str()
            && let Some(num) = parse_export_dir_number(name)
            && num > highest
        {
            highest = num;
        }
    }
    Ok(highest)
}

fn validate_destination(destination: &Path) -> Result<(PathBuf, String), ExportError> {
    if destination.as_os_str().is_empty() {
        return Err(ExportError::InvalidDestination(
            "Export destination path is empty".into(),
        ));
    }
    match destination.symlink_metadata() {
        Ok(meta) if !meta.is_dir() => {
            return Err(ExportError::InvalidDestination(format!(
                "Export destination '{}' exists and is not a directory",
                destination.display()
            )));
        }
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(ExportError::Io(err)),
    }
    let name = destination
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && *n != "." && *n != "..")
        .ok_or_else(|| {
            ExportError::InvalidDestination(format!(
                "Export destination '{}' needs a valid folder name",
                destination.display()
            ))
        })?
        .to_owned();
    let parent = match destination.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    Ok((parent, name))
}

fn ensure_marker(dir: &Path) -> io::Result<()> {
    let marker_path = dir.join(EXPORT_MARKER);
    match marker_path.symlink_metadata() {
        Ok(meta) if meta.is_file() => return Ok(()),
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "Export marker '{}' exists and is not a regular file",
                    marker_path.display()
                ),
            ));
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    let mut file = match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker_path)
    {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            let meta = marker_path.symlink_metadata()?;
            if meta.is_file() {
                return Ok(());
            }
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "Export marker '{}' exists and is not a regular file",
                    marker_path.display()
                ),
            ));
        }
        Err(err) => return Err(err),
    };
    file.write_all(EXPORT_MARKER_TEXT)?;
    file.sync_all()?;
    storage::sync_directory(dir)?;
    Ok(())
}

fn commit_latest_pointer(
    destination: &Path,
    version_held: &HeldFolder,
    version_path: &Path,
    version_name: &str,
    inspected_latest: Option<&InspectedLatest>,
    cancel: &CancelHandle,
    committing: Option<&AtomicBool>,
) -> Result<(), ExportError> {
    let held_dir = version_held.path_or(version_path);
    let pid = std::process::id();
    let mut tmp_name = None;
    let mut tmp_in_held = None;
    let mut file = None;
    for _ in 0..1024 {
        let seq = STAGING_COUNTER.fetch_add(1, Ordering::Relaxed);
        let name = format!("{LATEST_TMP_PREFIX}{pid}-{seq}");
        let candidate = held_dir.join(&name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(opened) => {
                tmp_name = Some(name);
                tmp_in_held = Some(candidate);
                file = Some(opened);
                break;
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(ExportError::Io(err)),
        }
    }
    let (Some(tmp_name), Some(tmp_in_held), Some(mut file)) = (tmp_name, tmp_in_held, file) else {
        return Err(ExportError::Io(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Could not allocate a unique temporary pointer file for LATEST.txt",
        )));
    };
    #[cfg(unix)]
    let tmp_id = identity(&file.metadata()?);
    let contents = format!("{version_name}\n");
    let remove_if_ours = |path: &Path| {
        #[cfg(unix)]
        let ours = path
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_file() && identity(&meta) == tmp_id);
        #[cfg(not(unix))]
        let ours = path.symlink_metadata().is_ok_and(|meta| meta.is_file());
        // While it was `LATEST.txt`, another program can have written into it. A write of WrOS's own
        // that was cut short is the beginning of what it should say.
        if ours && pointer_text(path).is_some_and(|text| contents.as_bytes().starts_with(&text)) {
            let _ = fs::remove_file(path);
        }
    };
    if let Err(err) = file
        .write_all(contents.as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| version_held.folder.sync_all())
    {
        drop(file);
        remove_if_ours(&tmp_in_held);
        return Err(ExportError::Io(err));
    }
    drop(file);
    if !version_held.is_at(version_path)? {
        remove_if_ours(&tmp_in_held);
        return Err(ExportError::Io(io::Error::other(format!(
            "Export folder '{}' was replaced before commit",
            version_path.display()
        ))));
    }
    let rename_src = version_path.join(&tmp_name);
    #[cfg(unix)]
    if !rename_src
        .symlink_metadata()
        .is_ok_and(|meta| meta.is_file() && identity(&meta) == tmp_id)
    {
        remove_if_ours(&tmp_in_held);
        return Err(ExportError::Io(io::Error::other(format!(
            "Temporary pointer file '{}' was replaced before commit",
            rename_src.display()
        ))));
    }
    // Invariant 3: check cancellation immediately before the commit rename.
    // Once `committing` is published as true (and cancel is still false), the
    // rename starts and Esc can no longer stop the export.
    if cancel.is_cancelled() {
        remove_if_ours(&tmp_in_held);
        return Err(ExportError::Cancelled);
    }
    if let Some(flag) = committing {
        flag.store(true, Ordering::SeqCst);
        if cancel.is_cancelled() {
            flag.store(false, Ordering::SeqCst);
            remove_if_ours(&tmp_in_held);
            return Err(ExportError::Cancelled);
        }
    }
    #[cfg(test)]
    if let Some(hook) = test_hooks::take_before_latest_rename() {
        hook(destination);
    }
    #[cfg(all(target_os = "linux", feature = "runtime"))]
    let rename_result = commit_latest_renameat2(
        destination,
        version_held,
        version_path,
        &tmp_name,
        &tmp_in_held,
        inspected_latest,
    );
    #[cfg(not(all(target_os = "linux", feature = "runtime")))]
    let rename_result = {
        let _ = inspected_latest;
        fs::rename(&rename_src, destination.join(LATEST_FILENAME)).map_err(ExportError::Io)
    };
    if let Err(err) = rename_result {
        if let Some(flag) = committing {
            flag.store(false, Ordering::SeqCst);
        }
        remove_if_ours(&tmp_in_held);
        return Err(err);
    }
    Ok(())
}

#[cfg(all(target_os = "linux", feature = "runtime"))]
fn renameat2(
    old_dir_fd: std::os::fd::RawFd,
    old_name: &std::ffi::CStr,
    new_dir_fd: std::os::fd::RawFd,
    new_name: &std::ffi::CStr,
    flags: libc::c_uint,
) -> io::Result<()> {
    // SAFETY: `old_name` and `new_name` are valid NUL-terminated C strings and
    // both directory file descriptors are open for the duration of the syscall.
    if unsafe {
        libc::renameat2(
            old_dir_fd,
            old_name.as_ptr(),
            new_dir_fd,
            new_name.as_ptr(),
            flags,
        )
    } == -1
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(all(target_os = "linux", feature = "runtime"))]
fn is_renameat2_unsupported(err: &io::Error) -> bool {
    matches!(err.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS))
}

#[cfg(all(target_os = "linux", feature = "runtime"))]
fn renameat2_unsupported_error(destination: &Path, err: &io::Error) -> ExportError {
    ExportError::Io(io::Error::new(
        io::ErrorKind::Unsupported,
        format!(
            "Cannot safely update '{}' because this filesystem does not support atomic renameat2: {err}",
            destination.join(LATEST_FILENAME).display()
        ),
    ))
}

#[cfg(all(target_os = "linux", feature = "runtime"))]
fn exchanged_file_matches(path: &Path, expected: &InspectedLatest) -> bool {
    let Ok(file) = open_regular_no_follow(path) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    if identity(&meta) != expected.file_identity {
        return false;
    }
    let mut bytes = Vec::new();
    if file
        .take(MAX_LATEST_POINTER_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return false;
    }
    bytes == expected.raw_bytes
}

/// Commit `tmp_name` (inside `version_held`) to `LATEST.txt` (inside
/// `destination`) without ever overwriting a newcomer created or substituted
/// after `inspect_owned_latest`.
#[cfg(all(target_os = "linux", feature = "runtime"))]
fn commit_latest_renameat2(
    destination: &Path,
    version_held: &HeldFolder,
    version_path: &Path,
    tmp_name: &str,
    tmp_in_held: &Path,
    inspected_latest: Option<&InspectedLatest>,
) -> Result<(), ExportError> {
    use std::ffi::CString;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;

    let dest_dir = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(destination)?;
    let c_tmp = CString::new(tmp_name.as_bytes())
        .map_err(|err| ExportError::Io(io::Error::new(io::ErrorKind::InvalidInput, err)))?;
    let c_latest = CString::new(LATEST_FILENAME.as_bytes())
        .map_err(|err| ExportError::Io(io::Error::new(io::ErrorKind::InvalidInput, err)))?;
    let src_fd = version_held.folder.as_raw_fd();
    let dst_fd = dest_dir.as_raw_fd();
    // The renames go by the open folder, so they work even if another program moved it just now.
    // `LATEST.txt` would name a folder that isn't there, and the last good export would be cleaned up.
    let moved = || !version_held.is_at(version_path).unwrap_or(false);
    let moved_error = || {
        ExportError::Io(io::Error::other(format!(
            "Export folder '{}' was moved before the export finished",
            version_path.display()
        )))
    };

    let pointer = || {
        let meta = tmp_in_held.symlink_metadata().ok()?;
        Some((identity(&meta), pointer_text(tmp_in_held)?))
    };
    // Whether what came out of `LATEST.txt` again is the pointer that went in. If not, another program
    // saved there in that instant, and what it saved belongs there.
    let Some(went_in) = pointer() else {
        return Err(ExportError::Io(io::Error::other(format!(
            "Temporary pointer file '{}' was changed before commit",
            version_path.join(tmp_name).display()
        ))));
    };
    let got_ours_back = || pointer().as_ref() == Some(&went_in);

    match inspected_latest {
        None => match renameat2(src_fd, &c_tmp, dst_fd, &c_latest, libc::RENAME_NOREPLACE) {
            Ok(()) if moved() => {
                #[cfg(test)]
                if let Some(hook) = test_hooks::take_before_rollback() {
                    hook(destination);
                }
                let out = renameat2(dst_fd, &c_latest, src_fd, &c_tmp, libc::RENAME_NOREPLACE);
                if out.is_ok() && !got_ours_back() {
                    let _ = renameat2(src_fd, &c_tmp, dst_fd, &c_latest, libc::RENAME_NOREPLACE);
                }
                Err(moved_error())
            }
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                Err(replaced_after_choice_error(destination))
            }
            Err(err) if is_renameat2_unsupported(&err) => {
                Err(renameat2_unsupported_error(destination, &err))
            }
            Err(err) => Err(ExportError::Io(err)),
        },
        Some(expected) => {
            match renameat2(src_fd, &c_tmp, dst_fd, &c_latest, libc::RENAME_EXCHANGE) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    return Err(replaced_after_choice_error(destination));
                }
                Err(err) if is_renameat2_unsupported(&err) => {
                    return Err(renameat2_unsupported_error(destination, &err));
                }
                Err(err) => return Err(ExportError::Io(err)),
            }

            let back = || {
                #[cfg(test)]
                if let Some(hook) = test_hooks::take_before_rollback() {
                    hook(destination);
                }
                match renameat2(src_fd, &c_tmp, dst_fd, &c_latest, libc::RENAME_EXCHANGE) {
                    // Someone saved there again meanwhile. That goes back, but who else is at it can't
                    // be known now: this counts as not put back, so that nothing is cleaned up.
                    Ok(()) if !got_ours_back() => {
                        renameat2(src_fd, &c_tmp, dst_fd, &c_latest, libc::RENAME_EXCHANGE)?;
                        Err(io::Error::other("another program keeps saving it"))
                    }
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {
                        renameat2(src_fd, &c_tmp, dst_fd, &c_latest, libc::RENAME_NOREPLACE)
                    }
                    done => done,
                }
            };
            // What came out of `LATEST.txt` stays in the new export then. Cleaning up leaves it be.
            let stuck = |err: io::Error| {
                let kept = if moved() {
                    format!(
                        "'{tmp_name}' in the export folder that was at '{}'",
                        version_path.display()
                    )
                } else {
                    format!("'{}'", version_path.join(tmp_name).display())
                };
                ExportError::Io(io::Error::other(format!(
                    "Could not put back the file that was at LATEST.txt ({err}). It is kept as {kept}"
                )))
            };

            if exchanged_file_matches(tmp_in_held, expected) {
                if moved() {
                    return Err(back().map_or_else(stuck, |()| moved_error()));
                }
                // Confirmed: the exchanged file now at `tmp_in_held` is the
                // exact old `LATEST.txt` pointer consent expected, inside our
                // owned `export-NNNN` folder.
                if tmp_in_held
                    .symlink_metadata()
                    .is_ok_and(|meta| meta.is_file() && identity(&meta) == expected.file_identity)
                {
                    let _ = fs::remove_file(tmp_in_held);
                }
                return Ok(());
            }

            // Another program replaced or modified `LATEST.txt` after
            // validation: exchange back at once so the newcomer returns to
            // `LATEST.txt` untouched.
            Err(back().map_or_else(stuck, |()| replaced_after_choice_error(destination)))
        }
    }
}

/// Best-effort cleanup after `LATEST.txt` points to `keep_version`.
///
/// Removes older `export-NNNN` folders that carry [`EXPORT_FOLDER_MARKER`]
/// and stale `.staging-<pid>-<seq>` folders that carry it. Leaves every other
/// entry (including any loose `LATEST.txt.tmp-*` files), because the marker
/// says the owned folders are ours, not the rest of the folder.
/// Never removes anything from a folder without [`EXPORT_MARKER`], and never
/// fails the export.
///
/// Older `export-NNNN` folders are removed only while cleanup holds the
/// exclusive lock on [`EXPORT_READERS_LOCK`]. If a reader holds it shared,
/// they are left for a later export.
///
/// An export that runs at the same time may already have published a higher
/// `export-NNNN` and pointed `LATEST.txt` at it, so higher numbers are kept.
/// Staging and pointer leftovers that belong to a process that is still
/// running are kept too, so a concurrent export is never cut short.
fn cleanup_old_exports(destination: &Path, keep_version: &str) {
    let Some(keep_number) = parse_export_dir_number(keep_version) else {
        return;
    };
    let Ok(marker_meta) = destination.join(EXPORT_MARKER).symlink_metadata() else {
        return;
    };
    if !marker_meta.is_file() {
        return;
    }
    // Held until cleanup returns, so a reader that opens the latest export
    // meanwhile waits and then reads the pointer this export already wrote.
    let readers = open_readers_lock(destination)
        .ok()
        .filter(|file| file.try_lock().is_ok());
    let Ok(entries) = fs::read_dir(destination) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name == EXPORT_MARKER
            || name == EXPORT_READERS_LOCK
            || name == LATEST_FILENAME
            || name == keep_version
        {
            continue;
        }
        let Some(name) = name.to_str() else {
            continue;
        };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if let Some(number) = parse_export_dir_number(name) {
            if number < keep_number
                && readers.is_some()
                && file_type.is_dir()
                && !holds_displaced_file(&path)
            {
                remove_owned_folder(&path);
            }
        } else if let Some(pid) = leftover_pid(name, STAGING_PREFIX)
            && file_type.is_dir()
            && !pid_may_be_in_use(pid)
        {
            remove_owned_folder(&path);
        }
    }
    let _ = storage::sync_directory(destination);
}

/// Whether an export that stopped halfway left someone else's file in this folder. For an instant,
/// what was `LATEST.txt` has the name of the temporary pointer, before WrOS knows whose it is.
fn holds_displaced_file(folder: &Path) -> bool {
    let Ok(entries) = fs::read_dir(folder) else {
        return true;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        name.to_str()
            .is_some_and(|name| name.starts_with(LATEST_TMP_PREFIX))
            && !is_own_pointer(&entry.path())
    })
}

/// Whether this says what a pointer of WrOS's says: the name of an export, and nothing else.
fn is_own_pointer(path: &Path) -> bool {
    pointer_text(path)
        .and_then(|text| String::from_utf8(text).ok())
        .is_some_and(|text| is_valid_export_dir_name(strip_single_trailing_newline(&text)))
}

/// What a file says, up to a little more than any pointer does.
fn pointer_text(path: &Path) -> Option<Vec<u8>> {
    let mut text = Vec::new();
    let file = open_regular_no_follow(path).ok()?;
    file.take(MAX_LATEST_POINTER_BYTES + 1)
        .read_to_end(&mut text)
        .ok()?;
    Some(text)
}

/// Write [`EXPORT_FOLDER_MARKER`] into a staging folder just made, through
/// its open handle, so the numbered folder it becomes is known to be ours.
fn mark_as_exporter_folder(held: &HeldFolder, name: &Path) -> io::Result<CreatedEntry> {
    let marker_path = held.path_or(name).join(EXPORT_FOLDER_MARKER);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker_path)?;
    #[cfg(unix)]
    let marker_id = identity(&file.metadata()?);
    if let Err(err) = file
        .write_all(EXPORT_MARKER_TEXT)
        .and_then(|()| file.sync_all())
        .and_then(|()| held.folder.sync_all())
    {
        drop(file);
        #[cfg(unix)]
        let ours = marker_path
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_file() && identity(&meta) == marker_id);
        #[cfg(not(unix))]
        let ours = marker_path
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_file());
        if ours {
            let _ = fs::remove_file(&marker_path);
        }
        return Err(err);
    }
    Ok(CreatedEntry {
        name: EXPORT_FOLDER_MARKER.to_owned(),
        #[cfg(unix)]
        id: marker_id,
    })
}

/// Best-effort removal of an `export-NNNN` or `.staging-<pid>-<seq>` folder
/// only after opening it without following symlinks and confirming it carries
/// [`EXPORT_FOLDER_MARKER`] inside the open handle.
fn remove_owned_folder(path: &Path) {
    let Ok(held) = HeldFolder::open(path) else {
        return;
    };
    if is_exporter_folder(&held.path_or(path)) {
        held.remove_from(path);
    }
}

/// Whether the numbered folder at `path` was made by this exporter.
fn is_exporter_folder(path: &Path) -> bool {
    path.join(EXPORT_FOLDER_MARKER)
        .symlink_metadata()
        .is_ok_and(|meta| meta.is_file())
}

/// The process id in a leftover named exactly `<prefix><pid>-<seq>`, both
/// plain decimal numbers, as this exporter names its staging folders and
/// pointer files. Any other name is not a leftover of ours.
fn leftover_pid(name: &str, prefix: &str) -> Option<u32> {
    let (pid, seq) = name.strip_prefix(prefix)?.split_once('-')?;
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    if !digits(pid) || !digits(seq) {
        return None;
    }
    seq.parse::<u64>().ok()?;
    pid.parse::<u32>().ok()
}

/// Whether a leftover made by process `pid` may still belong to an export
/// that is running: one started by this process, or by another process that
/// still exists.
fn pid_may_be_in_use(pid: u32) -> bool {
    pid == std::process::id() || process_is_running(pid)
}

/// Read `LATEST.txt` in `chosen` and prove it is an exporter-owned pointer:
/// - Missing (`NotFound`) -> `Ok(None)` (first export or flat-layout migration).
/// - Regular file (never a symlink) containing a valid `export-NNNN` name whose
///   target in `chosen` is a real directory carrying [`EXPORT_FOLDER_MARKER`] ->
///   `Ok(Some((name, FolderIdentity)))`.
/// - Anything else -> `Err(ExportError::InvalidDestination(...))`, leaving the
///   file intact.
#[derive(Clone, Debug, PartialEq, Eq)]
struct InspectedLatest {
    name: String,
    folder_identity: FolderIdentity,
    #[cfg(all(target_os = "linux", feature = "runtime"))]
    file_identity: (u64, u64),
    #[cfg(all(target_os = "linux", feature = "runtime"))]
    raw_bytes: Vec<u8>,
}

fn inspect_owned_latest(chosen: &Path) -> Result<Option<InspectedLatest>, ExportError> {
    let latest_path = chosen.join(LATEST_FILENAME);
    let file = match open_regular_no_follow(&latest_path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) if err.kind() == io::ErrorKind::InvalidInput => {
            return Err(foreign_latest_error(chosen));
        }
        Err(err) => return Err(ExportError::Io(err)),
    };
    #[cfg(all(target_os = "linux", feature = "runtime"))]
    let file_identity = identity(&file.metadata()?);
    let mut bytes = Vec::new();
    file.take(MAX_LATEST_POINTER_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_LATEST_POINTER_BYTES {
        return Err(foreign_latest_error(chosen));
    }
    let Ok(raw) = std::str::from_utf8(&bytes) else {
        return Err(foreign_latest_error(chosen));
    };
    let name = strip_single_trailing_newline(raw);
    if !is_valid_export_dir_name(name) {
        return Err(foreign_latest_error(chosen));
    }
    let name = name.to_owned();
    let target = chosen.join(&name);
    let target_meta = match target.symlink_metadata() {
        Ok(meta) if meta.is_dir() => meta,
        Ok(_) => return Err(foreign_latest_error(chosen)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(foreign_latest_error(chosen));
        }
        Err(err) => return Err(ExportError::Io(err)),
    };
    if !is_exporter_folder(&target) {
        return Err(ExportError::InvalidDestination(format!(
            "The folder '{}' may contain an older export. WrOS cannot verify its contents. Choose a new folder.",
            target.display()
        )));
    }
    Ok(Some(InspectedLatest {
        name,
        folder_identity: FolderIdentity::from_metadata(&target_meta),
        #[cfg(all(target_os = "linux", feature = "runtime"))]
        file_identity,
        #[cfg(all(target_os = "linux", feature = "runtime"))]
        raw_bytes: bytes,
    }))
}

fn foreign_latest_error(destination: &Path) -> ExportError {
    ExportError::InvalidDestination(format!(
        "Export destination '{}' has a LATEST.txt file that was not made by WrOS; choose an empty or new folder",
        destination.display()
    ))
}

#[cfg(target_os = "linux")]
fn process_is_running(pid: u32) -> bool {
    Path::new("/proc").join(pid.to_string()).exists()
}

#[cfg(not(target_os = "linux"))]
fn process_is_running(_pid: u32) -> bool {
    false
}

/// An existing destination may be used only when it is empty or carries
/// [`EXPORT_MARKER`]. Anything else holds the writer's own files.
fn check_replaceable(destination: &Path) -> Result<(), ExportError> {
    let meta = match destination.symlink_metadata() {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(ExportError::Io(error)),
    };
    if !meta.is_dir() {
        return Err(ExportError::InvalidDestination(format!(
            "Export destination '{}' exists and is not a directory",
            destination.display()
        )));
    }
    if fs::read_dir(destination)?.next().is_none() {
        return Ok(());
    }
    match destination.join(EXPORT_MARKER).symlink_metadata() {
        Ok(marker) if marker.is_file() => {
            inspect_owned_latest(destination)?;
            Ok(())
        }
        Ok(_) => Err(not_an_export(destination)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err(not_an_export(destination)),
        Err(error) => Err(ExportError::Io(error)),
    }
}

fn not_an_export(destination: &Path) -> ExportError {
    ExportError::InvalidDestination(format!(
        "Export destination '{}' already holds files that are not a Markdown export; \
         choose an empty or new folder",
        destination.display()
    ))
}

/// Whether an export to `destination` would first put back an earlier export
/// that an interrupted older WrOS left beside it as `.<name>.previous-*`:
/// the destination is missing and such a folder carrying the export marker
/// exists. Callers that ask before replacing an earlier export should ask in
/// this case too, since the export replaces what it puts back.
pub fn holds_interrupted_export_backup(destination: &Path) -> bool {
    if destination.symlink_metadata().is_ok() {
        return false;
    }
    let (Some(parent), Some(name)) = (
        destination.parent(),
        destination.file_name().and_then(|name| name.to_str()),
    ) else {
        return false;
    };
    newest_marked_backup(parent, name).is_ok_and(|backup| backup.is_some())
}

/// The newest `.<name>.previous-*` folder in `parent` that carries
/// [`EXPORT_MARKER`]: an earlier export an interrupted older WrOS moved
/// aside. A folder with such a name but no marker is the writer's own.
fn newest_marked_backup(parent: &Path, name: &str) -> io::Result<Option<PathBuf>> {
    let prefix = format!(".{name}.previous-");
    let entries = match fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in entries {
        let entry = entry?;
        let Some(file_name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !file_name.starts_with(&prefix) || !entry.file_type()?.is_dir() {
            continue;
        }
        let path = entry.path();
        let marked = path
            .join(EXPORT_MARKER)
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_file());
        if !marked {
            continue;
        }
        let modified = entry.metadata()?.modified()?;
        if newest.as_ref().is_none_or(|(time, _)| modified > *time) {
            newest = Some((modified, path));
        }
    }
    Ok(newest.map(|(_, path)| path))
}

/// What `LATEST.txt` says for the earlier export an export to `destination`
/// would replace: the destination's own, or, when the destination is missing,
/// that of the earlier export an interrupted older WrOS left beside it, which
/// the export puts back first. Pass the result to
/// [`StagingDir::expecting`] once the writer agrees to replace it.
pub fn earlier_export_latest(destination: &Path) -> io::Result<LatestBeforeExport> {
    let source = match destination.symlink_metadata() {
        Ok(_) => Some(destination.to_path_buf()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            match (
                destination.parent(),
                destination.file_name().and_then(|name| name.to_str()),
            ) {
                (Some(parent), Some(name)) => newest_marked_backup(parent, name)?,
                _ => None,
            }
        }
        Err(error) => return Err(error),
    };
    let latest = match source {
        Some(folder) => match inspect_owned_latest(&folder) {
            Ok(found) => found.map(|latest| latest.name),
            Err(ExportError::Io(err)) => return Err(err),
            Err(ExportError::InvalidDestination(msg)) => {
                return Err(io::Error::new(io::ErrorKind::InvalidData, msg));
            }
            Err(err) => return Err(io::Error::other(err.to_string())),
        },
        None => None,
    };
    Ok(match latest {
        Some(name) => LatestBeforeExport::Names(name),
        None => LatestBeforeExport::Missing,
    })
}

/// Migration guard: if a legacy export was moved aside and the process stopped
/// before the new one moved in, put the newest previous export that carries
/// [`EXPORT_MARKER`] back before publishing in the new layout.
/// Inspect `destination` once before starting an export or asking the writer
/// to confirm replacing an earlier export.
///
/// Records the chosen folder's identity (`dev`, `ino`), what `LATEST.txt`
/// names (or that there is none), and the identity of that `export-NNNN`
/// folder in one pass, including the no-question case for a missing or empty
/// folder. Refuses non-directories, symlinks, non-empty folders without
/// [`EXPORT_MARKER`], and any foreign `LATEST.txt`.
pub fn inspect_export_destination(destination: &Path) -> Result<DestinationCheck, ExportError> {
    let (parent, name) = validate_destination(destination)?;
    match destination.symlink_metadata() {
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            if let Some(backup) = newest_marked_backup(&parent, &name)? {
                let held = HeldFolder::open(&backup)?;
                let view = held.path_or(&backup);
                let latest = match inspect_owned_latest(&view)? {
                    None => ExpectedLatest::Missing,
                    Some(inspected) => ExpectedLatest::Export {
                        name: inspected.name,
                        identity: inspected.folder_identity,
                    },
                };
                return Ok(DestinationCheck::NeedsConfirm(ExportConsent {
                    folder: ExpectedFolder::Identity(held.folder_identity()),
                    latest,
                }));
            }
            Ok(DestinationCheck::Ready(ExportConsent {
                folder: ExpectedFolder::Missing,
                latest: ExpectedLatest::Missing,
            }))
        }
        Err(err) => Err(ExportError::Io(err)),
        Ok(meta) if !meta.is_dir() => Err(ExportError::InvalidDestination(format!(
            "Export destination '{}' exists and is not a directory",
            destination.display()
        ))),
        Ok(_) => {
            let held = HeldFolder::open(destination)?;
            let folder_id = held.folder_identity();
            let view = held.path_or(destination);
            if fs::read_dir(&view)?.next().is_none() {
                return Ok(DestinationCheck::Ready(ExportConsent {
                    folder: ExpectedFolder::Identity(folder_id),
                    latest: ExpectedLatest::Missing,
                }));
            }
            match view.join(EXPORT_MARKER).symlink_metadata() {
                Ok(marker) if marker.is_file() => {}
                Ok(_) => return Err(not_an_export(destination)),
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    return Err(not_an_export(destination));
                }
                Err(err) => return Err(ExportError::Io(err)),
            }
            let latest = match inspect_owned_latest(&view)? {
                None => ExpectedLatest::Missing,
                Some(inspected) => ExpectedLatest::Export {
                    name: inspected.name,
                    identity: inspected.folder_identity,
                },
            };
            Ok(DestinationCheck::NeedsConfirm(ExportConsent {
                folder: ExpectedFolder::Identity(folder_id),
                latest,
            }))
        }
    }
}

pub(crate) fn recover_interrupted_swap(
    parent: &Path,
    name: &str,
    destination: &Path,
) -> Result<(), ExportError> {
    recover_interrupted_swap_matching(parent, name, destination, None)
}

pub(crate) fn recover_interrupted_swap_matching(
    parent: &Path,
    name: &str,
    destination: &Path,
    expected_identity: Option<FolderIdentity>,
) -> Result<(), ExportError> {
    match destination.symlink_metadata() {
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(ExportError::Io(error)),
    }
    // Only a backup carrying the marker is an earlier export; a folder of
    // the writer's own with a backup-like name stays where it is.
    let newest = newest_marked_backup(parent, name)?;
    if let Some(previous) = newest {
        let held = HeldFolder::open(&previous)?;
        if let Some(expected_id) = expected_identity
            && held.folder_identity() != expected_id
        {
            return Ok(());
        }
        let marked = held
            .path_or(&previous)
            .join(EXPORT_MARKER)
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_file());
        if !marked || !held.is_at(&previous)? {
            return Ok(());
        }
        if destination.symlink_metadata().is_ok() {
            return Ok(());
        }
        fs::rename(&previous, destination)?;
        storage::sync_directory(parent)?;
    }
    Ok(())
}

#[cfg(feature = "runtime")]
pub(crate) fn has_marked_backup(parent: &Path, name: &str) -> io::Result<bool> {
    Ok(newest_marked_backup(parent, name)?.is_some())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use tempfile::TempDir;

    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn stage_file(staging: &mut StagingDir, name: &str, body: &[u8]) -> io::Result<()> {
        let mut sink = FsExportSink;
        staging.write_file(&mut sink, name, body)
    }

    #[cfg(unix)]
    #[test]
    fn a_staging_folder_swapped_for_a_link_is_not_written_through() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let elsewhere = tmp.path().join("elsewhere");
        fs::create_dir(&elsewhere)?;
        fs::write(elsewhere.join("INDEX.md"), b"keep")?;
        let cancel = CancelHandle::default();

        // After the staging folder is made, another process moves it away
        // and puts a link to a folder of its own in its place.
        let mut staging = StagingDir::create_for(&out)?;
        fs::rename(&staging.path, tmp.path().join("staging-moved"))?;
        std::os::unix::fs::symlink(&elsewhere, &staging.path)?;

        let moved = tmp.path().join("staging-moved");
        stage_file(&mut staging, "SENTINEL.md", b"new")?;
        assert_eq!(fs::read(moved.join("SENTINEL.md"))?, b"new");
        let published = staging.publish(&cancel);

        assert_eq!(fs::read(elsewhere.join("INDEX.md"))?, b"keep");
        assert_eq!(fs::read_dir(&elsewhere)?.count(), 1);
        assert!(
            published.is_err(),
            "a swapped staging folder is not published"
        );
        assert_eq!(latest_markdown_export(&out)?, None);
        Ok(())
    }

    #[test]
    fn rc36_cr253_032() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        fs::create_dir(&out)?;
        let marker = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(out.join(EXPORT_MARKER))?;
        marker.lock()?;

        let cancel = CancelHandle::default();
        let cancel_clone = cancel.clone();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(25));
            cancel_clone.cancel();
        });

        let result = lock_publication(&out, &cancel);
        canceller.join().expect("canceller thread");
        drop(marker);
        assert!(
            matches!(result, Err(ExportError::Cancelled)),
            "expected Cancelled while marker lock is held, got {result:?}"
        );
        Ok(())
    }

    /// Move a new staging folder away and put a folder of someone else's,
    /// holding `keep.txt`, under its name.
    fn swap_in_a_full_folder(staging: &StagingDir, moved: &Path) -> io::Result<()> {
        fs::rename(&staging.path, moved)?;
        fs::create_dir(&staging.path)?;
        fs::write(staging.path.join("keep.txt"), b"keep")
    }

    #[test]
    fn a_failed_promotion_leaves_a_swapped_in_folder_alone() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let mut staging = StagingDir::create_for(&out)?;
        stage_file(&mut staging, "INDEX.md", b"new")?;
        let name = staging.path.clone();
        swap_in_a_full_folder(&staging, &tmp.path().join("staging-moved"))?;

        assert!(staging.publish(&CancelHandle::default()).is_err());
        assert_eq!(fs::read(name.join("keep.txt"))?, b"keep");
        assert_eq!(latest_markdown_export(&out)?, None);
        Ok(())
    }

    #[test]
    fn a_cancelled_export_leaves_a_swapped_in_folder_alone() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let moved = tmp.path().join("staging-moved");
        let mut staging = StagingDir::create_for(&out)?;
        stage_file(&mut staging, "INDEX.md", b"new")?;
        let name = staging.path.clone();
        swap_in_a_full_folder(&staging, &moved)?;

        drop(staging);
        assert_eq!(fs::read(name.join("keep.txt"))?, b"keep");
        Ok(())
    }

    /// 4940-architecture: a file or folder the writer saved beside an
    /// earlier export is not the export's, so a later export leaves it.
    #[test]
    fn a_later_export_leaves_files_saved_beside_the_earlier_one() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let cancel = CancelHandle::default();

        let mut s1 = StagingDir::create_for(&out)?;
        stage_file(&mut s1, "INDEX.md", b"v1")?;
        s1.publish(&cancel)?;

        fs::write(out.join("notes.txt"), b"my notes")?;
        fs::write(out.join("reading-list.md"), b"my list")?;
        fs::create_dir(out.join("drafts"))?;
        fs::write(out.join("drafts").join("chapter.md"), b"my chapter")?;

        let mut s2 = StagingDir::create_for(&out)?;
        stage_file(&mut s2, "INDEX.md", b"v2")?;
        let dir2 = s2.publish(&cancel)?;

        assert_eq!(dir2, out.join("export-0002"));
        assert!(!out.join("export-0001").exists());
        assert_eq!(fs::read(out.join("notes.txt"))?, b"my notes");
        assert_eq!(fs::read(out.join("reading-list.md"))?, b"my list");
        assert_eq!(
            fs::read(out.join("drafts").join("chapter.md"))?,
            b"my chapter"
        );
        Ok(())
    }

    /// 4941105835: a folder holding the marker and Markdown pages but no
    /// `LATEST.txt` may be an old flat export or the writer's own pages saved
    /// after a cancelled first export, so moving to numbered folders keeps
    /// every page there.
    #[test]
    fn moving_an_old_flat_export_keeps_what_it_did_not_write() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("legacy-export");
        fs::create_dir(&out)?;
        fs::write(out.join(EXPORT_MARKER), EXPORT_MARKER_TEXT)?;
        fs::write(out.join("INDEX.md"), b"legacy index")?;
        fs::write(out.join("old-page.md"), b"legacy page")?;
        fs::write(out.join("photo.jpg"), b"my photo")?;
        fs::create_dir(out.join("drafts"))?;
        fs::write(out.join("drafts").join("chapter.md"), b"my chapter")?;

        let cancel = CancelHandle::default();
        let mut staging = StagingDir::create_for(&out)?;
        stage_file(&mut staging, "INDEX.md", b"new index")?;
        staging.publish(&cancel)?;

        assert_eq!(fs::read(out.join("INDEX.md"))?, b"legacy index");
        assert_eq!(fs::read(out.join("old-page.md"))?, b"legacy page");
        assert_eq!(fs::read(out.join("photo.jpg"))?, b"my photo");
        assert_eq!(
            fs::read(out.join("drafts").join("chapter.md"))?,
            b"my chapter"
        );
        Ok(())
    }

    /// Once an export has used numbered folders, a Markdown file at the top
    /// of the folder is never taken for an old flat page, even when the
    /// first numbered export stopped before writing LATEST.txt.
    #[test]
    fn markdown_saved_after_a_stopped_first_export_is_kept() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let cancel = CancelHandle::default();

        let mut s1 = StagingDir::create_for(&out)?;
        stage_file(&mut s1, "INDEX.md", b"v1")?;
        let stopped = s1.publish_with_hooks(
            &cancel,
            None,
            PublishHooks {
                stop: PublishStop::AfterStep4,
                before_commit: None::<fn(&Path)>,
            },
        );
        assert!(stopped.is_err());
        fs::write(out.join("reading-list.md"), b"my list")?;

        let mut s2 = StagingDir::create_for(&out)?;
        stage_file(&mut s2, "INDEX.md", b"v2")?;
        s2.publish(&cancel)?;

        assert_eq!(fs::read(out.join("reading-list.md"))?, b"my list");
        Ok(())
    }

    /// 4941105835: a first export cancelled before it published leaves only
    /// the marker, so pages the writer saves there afterwards are theirs and
    /// a retry keeps them.
    #[test]
    fn markdown_saved_after_a_cancelled_first_export_is_kept() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let cancel = CancelHandle::default();

        let mut s1 = StagingDir::create_for(&out)?;
        stage_file(&mut s1, "INDEX.md", b"v1")?;
        drop(s1);
        fs::write(out.join("notes.md"), b"my notes")?;

        let mut s2 = StagingDir::create_for(&out)?;
        stage_file(&mut s2, "INDEX.md", b"v2")?;
        s2.publish(&cancel)?;

        assert_eq!(fs::read(out.join("notes.md"))?, b"my notes");
        Ok(())
    }

    /// 4941105826: cleanup removes only what this exporter made. A folder or
    /// file of the writer's own whose name merely starts like a leftover, or a
    /// folder of theirs named like a numbered export, stays.
    #[test]
    fn cleanup_leaves_folders_and_files_the_exporter_did_not_make() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let cancel = CancelHandle::default();

        let mut s1 = StagingDir::create_for(&out)?;
        stage_file(&mut s1, "INDEX.md", b"v1")?;
        let dir1 = s1.publish(&cancel)?;

        let notes = out.join(".staging-notes");
        fs::create_dir(&notes)?;
        fs::write(notes.join("idea.txt"), b"my idea")?;
        let named_like_staging = out.join(format!("{STAGING_PREFIX}4294967294-1-mine"));
        fs::create_dir(&named_like_staging)?;
        let draft = out.join("LATEST.txt.tmp-draft");
        fs::write(&draft, b"my draft")?;
        let numbered = out.join("export-0000");
        fs::create_dir(&numbered)?;
        fs::write(numbered.join("chapter.md"), b"my chapter")?;

        let mut s2 = StagingDir::create_for(&out)?;
        stage_file(&mut s2, "INDEX.md", b"v2")?;
        s2.publish(&cancel)?;

        assert!(!dir1.exists(), "the exporter's own earlier export goes");
        assert_eq!(fs::read(notes.join("idea.txt"))?, b"my idea");
        assert!(named_like_staging.is_dir());
        assert_eq!(fs::read(&draft)?, b"my draft");
        assert_eq!(fs::read(numbered.join("chapter.md"))?, b"my chapter");
        Ok(())
    }

    /// 4941105817: an export the writer agreed would replace export-0001 does
    /// not replace an export another WrOS published there meanwhile.
    #[test]
    fn an_export_published_after_the_writer_agreed_is_not_replaced() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let cancel = CancelHandle::default();

        let mut s1 = StagingDir::create_for(&out)?;
        stage_file(&mut s1, "INDEX.md", b"v1")?;
        s1.publish(&cancel)?;
        let agreed = earlier_export_latest(&out)?;
        assert_eq!(agreed, LatestBeforeExport::Names("export-0001".into()));

        let mut mine = StagingDir::create_for(&out)?.expecting(agreed);
        stage_file(&mut mine, "INDEX.md", b"mine")?;
        let mut other = StagingDir::create_for(&out)?;
        stage_file(&mut other, "INDEX.md", b"other")?;
        let theirs = other.publish(&cancel)?;

        let result = mine.publish(&cancel);
        assert!(
            matches!(result, Err(ExportError::InvalidDestination(_))),
            "got {result:?}"
        );
        assert_eq!(latest_markdown_export(&out)?, Some(theirs.clone()));
        assert_eq!(fs::read(theirs.join("INDEX.md"))?, b"other");
        assert_eq!(
            highest_export_number(&out)?,
            2,
            "nothing else was published"
        );
        Ok(())
    }

    /// 4941105817: an export to a folder with no earlier export does not
    /// replace one that another WrOS published there meanwhile.
    #[test]
    fn an_export_to_a_new_folder_does_not_replace_one_published_meanwhile() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let cancel = CancelHandle::default();

        let agreed = earlier_export_latest(&out)?;
        assert_eq!(agreed, LatestBeforeExport::Missing);
        let mut mine = StagingDir::create_for(&out)?.expecting(agreed);
        stage_file(&mut mine, "INDEX.md", b"mine")?;
        let mut other = StagingDir::create_for(&out)?;
        stage_file(&mut other, "INDEX.md", b"other")?;
        let theirs = other.publish(&cancel)?;

        assert!(mine.publish(&cancel).is_err());
        assert_eq!(latest_markdown_export(&out)?, Some(theirs));
        Ok(())
    }

    /// Outside-diff Major on recover_interrupted_swap: only a backup that
    /// carries the export marker is put back, even when a folder of the
    /// writer's own with a backup-like name is newer.
    #[test]
    fn only_a_marked_backup_is_put_back() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let marked = tmp.path().join(".export.previous-1");
        fs::create_dir(&marked)?;
        fs::write(marked.join(EXPORT_MARKER), EXPORT_MARKER_TEXT)?;
        fs::write(marked.join("INDEX.md"), b"earlier export")?;
        std::thread::sleep(std::time::Duration::from_millis(20));
        let unmarked = tmp.path().join(".export.previous-2");
        fs::create_dir(&unmarked)?;
        fs::write(unmarked.join("notes.txt"), b"my notes")?;

        assert!(holds_interrupted_export_backup(&out));
        recover_interrupted_swap(tmp.path(), "export", &out)?;

        assert_eq!(fs::read(out.join("INDEX.md"))?, b"earlier export");
        assert_eq!(fs::read(unmarked.join("notes.txt"))?, b"my notes");
        Ok(())
    }

    #[test]
    fn an_unmarked_backup_is_left_where_it_is() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let unmarked = tmp.path().join(".export.previous-1");
        fs::create_dir(&unmarked)?;
        fs::write(unmarked.join("notes.txt"), b"my notes")?;

        assert!(!holds_interrupted_export_backup(&out));
        recover_interrupted_swap(tmp.path(), "export", &out)?;

        assert!(!out.exists());
        assert_eq!(fs::read(unmarked.join("notes.txt"))?, b"my notes");
        Ok(())
    }

    #[test]
    fn stop_after_step_4_keeps_old_latest_and_next_export_cleans_orphan() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let cancel = CancelHandle::default();

        // First complete export -> export-0001.
        let mut s1 = StagingDir::create_for(&out)?;
        stage_file(&mut s1, "INDEX.md", b"v1")?;
        let dir1 = s1.publish(&cancel)?;
        assert_eq!(dir1, out.join("export-0001"));
        assert_eq!(latest_markdown_export(&out)?, Some(dir1.clone()));

        // Second export stops right after step 4 (export-0002 exists, LATEST.txt untouched).
        let mut s2 = StagingDir::create_for(&out)?;
        stage_file(&mut s2, "INDEX.md", b"v2")?;
        let err = s2.publish_with_hooks(
            &cancel,
            None,
            PublishHooks {
                stop: PublishStop::AfterStep4,
                before_commit: None::<fn(&Path)>,
            },
        );
        assert!(matches!(err, Err(ExportError::Io(_))));
        assert_eq!(latest_markdown_export(&out)?, Some(dir1.clone()));
        assert_eq!(fs::read(dir1.join("INDEX.md"))?, b"v1");
        assert!(out.join("export-0002").is_dir());

        // Third export advances past the orphan to export-0003 and removes both old folders.
        let mut s3 = StagingDir::create_for(&out)?;
        stage_file(&mut s3, "INDEX.md", b"v3")?;
        let dir3 = s3.publish(&cancel)?;
        assert_eq!(dir3, out.join("export-0003"));
        assert_eq!(latest_markdown_export(&out)?, Some(dir3.clone()));
        assert_eq!(fs::read(dir3.join("INDEX.md"))?, b"v3");
        assert!(!out.join("export-0001").exists());
        assert!(!out.join("export-0002").exists());
        Ok(())
    }

    /// 4906668790: a reader that has read LATEST.txt keeps the folder it
    /// named while a second export publishes and cleans up; the folder goes
    /// at the first export after the reader is done.
    #[test]
    fn a_reader_keeps_its_export_until_it_is_done() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let cancel = CancelHandle::default();

        let mut s1 = StagingDir::create_for(&out)?;
        stage_file(&mut s1, "INDEX.md", b"v1")?;
        s1.publish(&cancel)?;

        let reader = open_latest_markdown_export(&out)?.ok_or("LATEST.txt is missing")?;
        assert_eq!(reader.path(), out.join("export-0001"));

        // A second export publishes and cleans up before the reader opens
        // the folder it was given.
        let mut s2 = StagingDir::create_for(&out)?;
        stage_file(&mut s2, "INDEX.md", b"v2")?;
        let dir2 = s2.publish(&cancel)?;
        assert_eq!(latest_markdown_export(&out)?, Some(dir2.clone()));
        assert_eq!(
            fs::read(reader.path().join("INDEX.md"))?,
            b"v1",
            "the export a reader still holds was removed"
        );

        drop(reader);
        let mut s3 = StagingDir::create_for(&out)?;
        stage_file(&mut s3, "INDEX.md", b"v3")?;
        let dir3 = s3.publish(&cancel)?;
        assert_eq!(latest_markdown_export(&out)?, Some(dir3));
        assert!(!out.join("export-0001").exists());
        assert!(!dir2.exists());
        Ok(())
    }

    #[test]
    fn concurrent_publishers_never_leave_latest_naming_a_removed_export() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let cancel = CancelHandle::default();

        let mut s1 = StagingDir::create_for(&out)?;
        stage_file(&mut s1, "INDEX.md", b"v1")?;
        s1.publish(&cancel)?;

        // Export B publishes while export A sits between promoting its folder
        // (step 4) and pointing LATEST.txt at it (step 5).
        let mut b = StagingDir::create_for(&out)?;
        stage_file(&mut b, "INDEX.md", b"b")?;
        let mut a = StagingDir::create_for(&out)?;
        stage_file(&mut a, "INDEX.md", b"a")?;

        let (blocked_tx, blocked_rx) = std::sync::mpsc::channel();
        let b_thread = std::cell::RefCell::new(None);
        let dir_a = a.publish_with_hooks(
            &cancel,
            None,
            PublishHooks {
                stop: PublishStop::None,
                before_commit: Some(|_: &Path| {
                    let handle = std::thread::spawn(move || {
                        LOCK_BLOCKED.set(Some(blocked_tx));
                        b.publish(&CancelHandle::default())
                    });
                    blocked_rx
                        .recv_timeout(std::time::Duration::from_secs(60))
                        .expect("B never waited for A");
                    *b_thread.borrow_mut() = Some(handle);
                }),
            },
        )?;
        let handle = b_thread
            .borrow_mut()
            .take()
            .ok_or("export B never started")?;
        let dir_b = handle.join().map_err(|_| "export B panicked")??;

        assert_eq!(dir_a, out.join("export-0002"));
        assert_eq!(dir_b, out.join("export-0003"));
        let latest = latest_markdown_export(&out)?.ok_or("LATEST.txt is missing")?;
        assert!(
            latest.is_dir(),
            "LATEST.txt names {latest:?}, which does not exist"
        );
        assert_eq!(latest, dir_b);
        assert_eq!(fs::read(latest.join("INDEX.md"))?, b"b");
        Ok(())
    }

    #[test]
    fn stop_after_step_5_keeps_new_latest_and_next_export_cleans_old() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let cancel = CancelHandle::default();

        // First complete export -> export-0001.
        let mut s1 = StagingDir::create_for(&out)?;
        stage_file(&mut s1, "INDEX.md", b"v1")?;
        let dir1 = s1.publish(&cancel)?;
        assert_eq!(dir1, out.join("export-0001"));

        // Second export stops after step 5 (LATEST.txt points to export-0002, export-0001 still present).
        let mut s2 = StagingDir::create_for(&out)?;
        stage_file(&mut s2, "INDEX.md", b"v2")?;
        let err = s2.publish_with_hooks(
            &cancel,
            None,
            PublishHooks {
                stop: PublishStop::AfterStep5,
                before_commit: None::<fn(&Path)>,
            },
        );
        assert!(matches!(err, Err(ExportError::Io(_))));
        assert_eq!(latest_markdown_export(&out)?, Some(out.join("export-0002")));
        assert_eq!(fs::read(out.join("export-0002").join("INDEX.md"))?, b"v2");
        assert!(out.join("export-0001").is_dir());

        // Third export moves to export-0003 and cleans up both older folders.
        let mut s3 = StagingDir::create_for(&out)?;
        stage_file(&mut s3, "INDEX.md", b"v3")?;
        let dir3 = s3.publish(&cancel)?;
        assert_eq!(dir3, out.join("export-0003"));
        assert_eq!(latest_markdown_export(&out)?, Some(dir3));
        assert!(!out.join("export-0001").exists());
        assert!(!out.join("export-0002").exists());
        Ok(())
    }

    #[test]
    fn flat_migration_preserves_old_files_until_latest_txt_is_written() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("legacy-export");
        fs::create_dir(&out)?;
        fs::write(out.join(EXPORT_MARKER), EXPORT_MARKER_TEXT)?;
        fs::write(out.join("INDEX.md"), b"legacy index")?;
        fs::write(out.join("old-page.md"), b"legacy page")?;

        let cancel = CancelHandle::default();
        let mut staging = StagingDir::create_for(&out)?;
        stage_file(&mut staging, "INDEX.md", b"new index")?;
        stage_file(&mut staging, "new-page.md", b"new page")?;

        let checked_before_commit = Cell::new(false);
        let dir = staging.publish_with_hooks(
            &cancel,
            None,
            PublishHooks {
                stop: PublishStop::None,
                before_commit: Some(|dest: &Path| {
                    assert!(!dest.join(LATEST_FILENAME).exists());
                    assert_eq!(
                        fs::read(dest.join("INDEX.md")).ok().as_deref(),
                        Some(&b"legacy index"[..])
                    );
                    assert_eq!(
                        fs::read(dest.join("old-page.md")).ok().as_deref(),
                        Some(&b"legacy page"[..])
                    );
                    checked_before_commit.set(true);
                }),
            },
        )?;

        assert!(checked_before_commit.get());
        assert_eq!(dir, out.join("export-0001"));
        assert_eq!(latest_markdown_export(&out)?, Some(dir.clone()));
        assert_eq!(fs::read(dir.join("INDEX.md"))?, b"new index");
        assert_eq!(fs::read(dir.join("new-page.md"))?, b"new page");
        assert_eq!(fs::read(out.join("INDEX.md"))?, b"legacy index");
        assert_eq!(fs::read(out.join("old-page.md"))?, b"legacy page");
        assert!(out.join(EXPORT_MARKER).is_file());
        Ok(())
    }

    #[test]
    fn cleanup_keeps_a_newer_export_and_leftovers_of_running_exports() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let cancel = CancelHandle::default();

        let mut s1 = StagingDir::create_for(&out)?;
        stage_file(&mut s1, "INDEX.md", b"v1")?;
        let dir1 = s1.publish(&cancel)?;
        assert_eq!(dir1, out.join("export-0001"));

        // A concurrent export published export-0003 and pointed LATEST.txt at it
        // while this one was still cleaning up after export-0002.
        fs::create_dir(out.join("export-0003"))?;
        fs::write(out.join("export-0003").join("INDEX.md"), b"v3")?;
        let own = std::process::id();
        let own_staging = out.join(format!("{STAGING_PREFIX}{own}-999999"));
        let own_tmp = out.join(format!("LATEST.txt.tmp-{own}-999998"));
        fs::create_dir(&own_staging)?;
        fs::write(&own_tmp, b"export-0003\n")?;
        let dead_staging = out.join(format!("{STAGING_PREFIX}4294967294-1"));
        let dead_tmp = out.join("LATEST.txt.tmp-4294967294-2");
        fs::create_dir(&dead_staging)?;
        fs::write(dead_staging.join(EXPORT_FOLDER_MARKER), EXPORT_MARKER_TEXT)?;
        fs::write(
            dead_staging.join(format!("{LATEST_TMP_PREFIX}4294967294-2")),
            b"export-0001\n",
        )?;
        fs::write(&dead_tmp, b"export-0001\n")?;

        cleanup_old_exports(&out, "export-0002");

        assert!(!out.join("export-0001").exists());
        assert_eq!(fs::read(out.join("export-0003").join("INDEX.md"))?, b"v3");
        assert!(own_staging.is_dir());
        assert!(own_tmp.is_file());
        assert!(!dead_staging.exists());
        assert!(
            dead_tmp.is_file(),
            "loose LATEST.txt.tmp-* is never deleted"
        );
        assert!(out.join(EXPORT_MARKER).is_file());
        assert!(out.join(LATEST_FILENAME).is_file());
        Ok(())
    }

    /// Finding 2 (4941728245): if another process replaces the staging entry
    /// before ownership is established and staging setup fails, the replacement
    /// must not be recursively deleted.
    #[test]
    fn r129_f2_failed_staging_setup_leaves_replaced_entry_alone() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let moved = tmp.path().join("moved-staging");
        let captured_path = std::rc::Rc::new(std::cell::RefCell::new(None));
        let cap = captured_path.clone();
        test_hooks::set_after_staging_mkdir(move |candidate: &Path| {
            *cap.borrow_mut() = Some(candidate.to_path_buf());
            fs::rename(candidate, &moved).unwrap();
            fs::create_dir(candidate).unwrap();
            fs::write(candidate.join("keep.txt"), b"writer file").unwrap();
            fs::write(candidate.join(EXPORT_FOLDER_MARKER), b"not yours").unwrap();
        });
        let res = StagingDir::create_for(&out);
        assert!(res.is_err());
        let candidate = captured_path.borrow().clone().unwrap();
        assert_eq!(
            fs::read(candidate.join("keep.txt"))?,
            b"writer file",
            "failed staging setup deleted a replaced directory"
        );
        Ok(())
    }

    /// Finding 3 (4941728254): a writer's own LATEST.txt saved after a cancelled
    /// first export (arbitrary text, missing target, unmarked target, or symlink)
    /// must cause the folder to be refused and leave LATEST.txt intact.
    #[test]
    fn rc36_cr253_034_old_export_without_inner_marker_is_preserved() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("old");
        drop(StagingDir::create_for(&out)?);
        fs::create_dir(out.join("export-0001"))?;
        let file = out.join("export-0001/notes.md");
        fs::write(&file, b"keep")?;
        fs::write(out.join(LATEST_FILENAME), b"export-0001\n")?;
        assert!(matches!(StagingDir::create_for(&out),
            Err(ExportError::InvalidDestination(message)) if message.contains("older export")));
        assert_eq!(fs::read(file)?, b"keep");
        Ok(())
    }

    #[test]
    fn r129_f3_foreign_latest_txt_is_refused_and_kept() -> TestResult {
        let tmp = TempDir::new()?;
        let cancel = CancelHandle::default();

        // Case 1: arbitrary text in LATEST.txt after cancelled first export.
        let out1 = tmp.path().join("export-text");
        drop(StagingDir::create_for(&out1)?);
        fs::write(out1.join(LATEST_FILENAME), b"my release notes\n")?;
        let res = StagingDir::create_for(&out1);
        assert!(matches!(res, Err(ExportError::InvalidDestination(_))));
        assert_eq!(fs::read(out1.join(LATEST_FILENAME))?, b"my release notes\n");

        // Case 2: pointer text naming a non-existent export-0001.
        let out2 = tmp.path().join("export-missing-target");
        drop(StagingDir::create_for(&out2)?);
        fs::write(out2.join(LATEST_FILENAME), b"export-0001\n")?;
        let res = StagingDir::create_for(&out2);
        assert!(matches!(res, Err(ExportError::InvalidDestination(_))));
        assert_eq!(fs::read(out2.join(LATEST_FILENAME))?, b"export-0001\n");

        // Case 3: pointer text naming an unmarked writer folder export-0001.
        let out3 = tmp.path().join("export-unmarked-target");
        drop(StagingDir::create_for(&out3)?);
        fs::create_dir(out3.join("export-0001"))?;
        fs::write(out3.join("export-0001").join("draft.md"), b"mine")?;
        fs::write(out3.join(LATEST_FILENAME), b"export-0001\n")?;
        let res = StagingDir::create_for(&out3);
        assert!(matches!(res, Err(ExportError::InvalidDestination(_))));
        assert_eq!(fs::read(out3.join(LATEST_FILENAME))?, b"export-0001\n");
        assert_eq!(
            fs::read(out3.join("export-0001").join("draft.md"))?,
            b"mine"
        );

        // Case 4: foreign LATEST.txt planted after create_for before publish.
        let out4 = tmp.path().join("export-race-latest");
        let mut s = StagingDir::create_for(&out4)?;
        stage_file(&mut s, "INDEX.md", b"v1")?;
        fs::write(out4.join(LATEST_FILENAME), b"my notes\n")?;
        let res = s.publish(&cancel);
        assert!(matches!(res, Err(ExportError::InvalidDestination(_))));
        assert_eq!(fs::read(out4.join(LATEST_FILENAME))?, b"my notes\n");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn r129_f3_symlinked_latest_and_readers_lock_are_refused_or_ignored() -> TestResult {
        use std::os::unix::fs::symlink;
        let tmp = TempDir::new()?;
        let cancel = CancelHandle::default();

        // Symlinked LATEST.txt is refused and target is untouched.
        let out = tmp.path().join("export-link-latest");
        let target_file = tmp.path().join("outside.txt");
        fs::write(&target_file, b"export-0001\n")?;
        let mut s1 = StagingDir::create_for(&out)?;
        stage_file(&mut s1, "INDEX.md", b"v1")?;
        s1.publish(&cancel)?;
        fs::remove_file(out.join(LATEST_FILENAME))?;
        symlink(&target_file, out.join(LATEST_FILENAME))?;
        let res = StagingDir::create_for(&out);
        assert!(matches!(res, Err(ExportError::InvalidDestination(_))));
        assert_eq!(fs::read(&target_file)?, b"export-0001\n");

        // Symlinked .wros-markdown-export.readers is not followed by cleanup.
        let out2 = tmp.path().join("export-link-readers");
        let mut s2 = StagingDir::create_for(&out2)?;
        stage_file(&mut s2, "INDEX.md", b"v1")?;
        let dir1 = s2.publish(&cancel)?;
        let outside_lock = tmp.path().join("outside-lock");
        fs::write(&outside_lock, b"keep")?;
        let _ = fs::remove_file(out2.join(EXPORT_READERS_LOCK));
        symlink(&outside_lock, out2.join(EXPORT_READERS_LOCK))?;
        let mut s3 = StagingDir::create_for(&out2)?;
        stage_file(&mut s3, "INDEX.md", b"v2")?;
        s3.publish(&cancel)?;
        assert!(
            dir1.is_dir(),
            "cleanup skips old export when readers lock is a symlink"
        );
        assert_eq!(fs::read(&outside_lock)?, b"keep");
        Ok(())
    }

    /// Finding 6 (4941105826): cleanup must leave unmarked .staging-<pid>-<seq>
    /// folders and non-pointer LATEST.txt.tmp-<pid>-<seq> files even for dead PIDs,
    /// while still removing genuine marked staging dirs and exact pointer temp files.
    #[test]
    fn r129_f6_cleanup_requires_ownership_proof_for_staging_and_tmp_leftovers() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let cancel = CancelHandle::default();

        let mut s1 = StagingDir::create_for(&out)?;
        stage_file(&mut s1, "INDEX.md", b"v1")?;
        s1.publish(&cancel)?;

        // Writer's own entries with exact leftover names and dead PID: must stay.
        let user_staging = out.join(format!("{STAGING_PREFIX}4294967294-1"));
        fs::create_dir(&user_staging)?;
        fs::write(user_staging.join("keep.txt"), b"my staging")?;
        let user_tmp = out.join("LATEST.txt.tmp-4294967294-2");
        fs::write(&user_tmp, b"my notes, not a pointer\n")?;
        let user_tmp_no_nl = out.join("LATEST.txt.tmp-4294967294-3");
        fs::write(&user_tmp_no_nl, b"export-0001")?;
        let loose_pointer_tmp = out.join("LATEST.txt.tmp-4294967294-5");
        fs::write(&loose_pointer_tmp, b"export-0001\n")?;

        // Genuine exporter leftovers with dead PID: marked staging dir (and any
        // temp pointer inside it) is cleaned.
        let ours_staging = out.join(format!("{STAGING_PREFIX}4294967294-4"));
        fs::create_dir(&ours_staging)?;
        fs::write(ours_staging.join(EXPORT_FOLDER_MARKER), EXPORT_MARKER_TEXT)?;
        fs::write(
            ours_staging.join(format!("{LATEST_TMP_PREFIX}4294967294-5")),
            b"export-0001\n",
        )?;

        let mut s2 = StagingDir::create_for(&out)?;
        stage_file(&mut s2, "INDEX.md", b"v2")?;
        s2.publish(&cancel)?;

        assert_eq!(fs::read(user_staging.join("keep.txt"))?, b"my staging");
        assert_eq!(fs::read(&user_tmp)?, b"my notes, not a pointer\n");
        assert_eq!(fs::read(&user_tmp_no_nl)?, b"export-0001");
        assert_eq!(
            fs::read(&loose_pointer_tmp)?,
            b"export-0001\n",
            "loose LATEST.txt.tmp-* file is kept"
        );
        assert!(!ours_staging.exists(), "marked dead staging dir is cleaned");
        Ok(())
    }

    /// Finding 1 (4941728249): cancelling after step 4's directory sync and
    /// before LATEST.txt rename must abort with Cancelled, leave the earlier
    /// export named and intact, and clean up the unreferenced export folder.
    #[test]
    fn r129_f1_cancel_before_latest_rename_keeps_earlier_export() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let cancel = CancelHandle::default();

        let mut s1 = StagingDir::create_for(&out)?;
        stage_file(&mut s1, "INDEX.md", b"v1")?;
        let dir1 = s1.publish(&cancel)?;

        let mut s2 = StagingDir::create_for(&out)?;
        stage_file(&mut s2, "INDEX.md", b"v2")?;
        let cancel_clone = cancel.clone();
        let committing = AtomicBool::new(false);
        let res = s2.publish_with_hooks(
            &cancel,
            Some(&committing),
            PublishHooks {
                stop: PublishStop::None,
                before_commit: Some(move |_: &Path| {
                    cancel_clone.cancel();
                }),
            },
        );
        assert!(matches!(res, Err(ExportError::Cancelled)), "got {res:?}");
        assert!(
            !committing.load(Ordering::SeqCst),
            "commit flag stays false when cancelled before rename"
        );
        assert_eq!(latest_markdown_export(&out)?, Some(dir1.clone()));
        assert_eq!(fs::read(dir1.join("INDEX.md"))?, b"v1");
        assert!(
            !out.join("export-0002").exists(),
            "unreferenced promoted folder is removed on cancel"
        );
        Ok(())
    }

    /// Invariant 3: committing flag flips true when the LATEST.txt rename starts.
    #[test]
    fn r129_f1_commit_flag_flips_true_at_latest_rename() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let cancel = CancelHandle::default();
        let committing = AtomicBool::new(false);

        let mut s1 = StagingDir::create_for(&out)?;
        stage_file(&mut s1, "INDEX.md", b"v1")?;
        let dir1 = s1.publish_tracking_commit(&cancel, Some(&committing))?;
        assert!(committing.load(Ordering::SeqCst));
        assert_eq!(latest_markdown_export(&out)?, Some(dir1));
        Ok(())
    }

    #[test]
    fn r129_f4_swapped_folder_with_same_latest_text_is_refused() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("out");
        let other = tmp.path().join("other");
        let cancel = CancelHandle::default();

        // Publish export-0001 into `out` and export-0001 into `other`.
        let mut s1 = StagingDir::create_for(&out)?;
        stage_file(&mut s1, "INDEX.md", b"out v1")?;
        s1.publish(&cancel)?;

        let mut s2 = StagingDir::create_for(&other)?;
        stage_file(&mut s2, "INDEX.md", b"other v1")?;
        s2.publish(&cancel)?;

        // Writer inspects `out` and agrees to replace it.
        let DestinationCheck::NeedsConfirm(consent) = inspect_export_destination(&out)? else {
            panic!("expected NeedsConfirm for existing export");
        };

        // Another process swaps `other` into `out`'s path. Both have
        // `LATEST.txt = export-0001\n`, but their folder identities differ.
        let aside = tmp.path().join("out-aside");
        fs::rename(&out, &aside)?;
        fs::rename(&other, &out)?;

        let err = StagingDir::create_for_with_consent(&out, Some(consent))
            .err()
            .expect("swapped folder with same LATEST.txt must be refused");
        assert!(err.is_replaced_after_choice(), "got {err}");
        assert_eq!(fs::read(out.join("export-0001/INDEX.md"))?, b"other v1");
        assert_eq!(latest_markdown_export(&out)?, Some(out.join("export-0001")));
        Ok(())
    }

    #[test]
    fn r129_f4_replaced_export_dir_same_name_is_refused() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("out");
        let cancel = CancelHandle::default();

        let mut s1 = StagingDir::create_for(&out)?;
        stage_file(&mut s1, "INDEX.md", b"original")?;
        s1.publish(&cancel)?;

        let DestinationCheck::NeedsConfirm(consent) = inspect_export_destination(&out)? else {
            panic!("expected NeedsConfirm for existing export");
        };

        // Inside the SAME destination folder, replace `export-0001` with a
        // different directory of the same name carrying the folder marker.
        let replacement = out.join(".replacement-0001");
        fs::create_dir(&replacement)?;
        fs::write(replacement.join(EXPORT_FOLDER_MARKER), EXPORT_MARKER_TEXT)?;
        fs::write(replacement.join("INDEX.md"), b"different inode")?;
        fs::remove_dir_all(out.join("export-0001"))?;
        fs::rename(&replacement, out.join("export-0001"))?;

        let mut s2 = StagingDir::create_for_with_consent(&out, Some(consent))?;
        stage_file(&mut s2, "INDEX.md", b"should not publish")?;
        let err = s2
            .publish(&cancel)
            .expect_err("export-0001 inode swap must be refused");
        assert!(err.is_replaced_after_choice(), "got {err}");
        assert_eq!(
            fs::read(out.join("export-0001/INDEX.md"))?,
            b"different inode"
        );
        assert_eq!(latest_markdown_export(&out)?, Some(out.join("export-0001")));
        Ok(())
    }

    #[test]
    fn r129_f5_missing_folder_filled_meanwhile_is_refused() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("brand-new");
        let cancel = CancelHandle::default();

        // Decision time: folder is missing -> Ready(ExpectedFolder::Missing).
        let DestinationCheck::Ready(consent) = inspect_export_destination(&out)? else {
            panic!("expected Ready for missing folder");
        };
        assert_eq!(consent.folder, ExpectedFolder::Missing);
        assert_eq!(consent.latest, ExpectedLatest::Missing);

        // Another WrOS publishes to `out` before this export starts.
        let mut other = StagingDir::create_for(&out)?;
        stage_file(&mut other, "INDEX.md", b"newcomer")?;
        let newcomer = other.publish(&cancel)?;

        let err = StagingDir::create_for_with_consent(&out, Some(consent))
            .err()
            .expect("newcomer published to missing folder must be refused");
        assert!(err.is_replaced_after_choice(), "got {err}");
        assert_eq!(latest_markdown_export(&out)?, Some(newcomer.clone()));
        assert_eq!(fs::read(newcomer.join("INDEX.md"))?, b"newcomer");
        Ok(())
    }

    #[test]
    fn r129_f4_empty_folder_filled_meanwhile_is_refused() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("empty-dir");
        fs::create_dir(&out)?;
        let cancel = CancelHandle::default();

        // Decision time: folder is empty -> Ready(Identity(id), Missing).
        let DestinationCheck::Ready(consent) = inspect_export_destination(&out)? else {
            panic!("expected Ready for empty folder");
        };
        assert_eq!(consent.latest, ExpectedLatest::Missing);

        // Another WrOS publishes to `out` before this export publishes.
        let mut other = StagingDir::create_for(&out)?;
        stage_file(&mut other, "INDEX.md", b"newcomer")?;
        let newcomer = other.publish(&cancel)?;

        let mut s2 = StagingDir::create_for_with_consent(&out, Some(consent))?;
        stage_file(&mut s2, "INDEX.md", b"mine")?;
        let err = s2
            .publish(&cancel)
            .expect_err("newcomer published to empty folder must be refused");
        assert!(err.is_replaced_after_choice(), "got {err}");
        assert_eq!(latest_markdown_export(&out)?, Some(newcomer.clone()));
        assert_eq!(fs::read(newcomer.join("INDEX.md"))?, b"newcomer");
        Ok(())
    }

    /// Round 135 A (thread 4941105826): a writer's own file named like a dead-PID
    /// temporary pointer (`LATEST.txt.tmp-4294967294-5`) holding exact pointer
    /// content (`export-0001\n`) must be kept because WrOS cannot prove it made it.
    #[test]
    fn r135_a_writer_file_named_like_a_tmp_pointer_is_kept() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let cancel = CancelHandle::default();

        let mut s1 = StagingDir::create_for(&out)?;
        stage_file(&mut s1, "INDEX.md", b"v1")?;
        s1.publish(&cancel)?;

        let writer_file = out.join("LATEST.txt.tmp-4294967294-5");
        fs::write(&writer_file, b"export-0001\n")?;

        let mut s2 = StagingDir::create_for(&out)?;
        stage_file(&mut s2, "INDEX.md", b"v2")?;
        s2.publish(&cancel)?;

        assert_eq!(
            fs::read(&writer_file)?,
            b"export-0001\n",
            "loose file named like a dead-PID tmp pointer must not be deleted"
        );
        Ok(())
    }

    /// Round 135 B (thread 4941728245): if another process replaces the staging
    /// folder between `create_dir` and `HeldFolder::open` with an unmarked folder
    /// holding a file, neither the file nor the folder is touched or deleted.
    #[test]
    fn r135_b_unmarked_replacement_between_create_and_open_is_left_alone() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let moved = tmp.path().join("moved-staging");
        let captured_path = std::rc::Rc::new(std::cell::RefCell::new(None));
        let cap = captured_path.clone();
        test_hooks::set_after_staging_mkdir(move |candidate: &Path| {
            *cap.borrow_mut() = Some(candidate.to_path_buf());
            fs::rename(candidate, &moved).unwrap();
            fs::create_dir(candidate).unwrap();
            fs::write(candidate.join("keep.txt"), b"writer file").unwrap();
        });

        let res = StagingDir::create_for(&out);
        // Whether setup errors or returns a fresh staging dir, dropping it must
        // leave the unmarked replacement folder and its file intact.
        drop(res);

        let candidate = captured_path.borrow().clone().unwrap();
        assert!(candidate.is_dir(), "replaced folder must survive");
        assert_eq!(
            fs::read(candidate.join("keep.txt"))?,
            b"writer file",
            "file inside unmarked replacement folder must survive"
        );
        assert!(
            !candidate.join(EXPORT_FOLDER_MARKER).exists(),
            "exporter must not write its marker into a non-empty replacement folder"
        );
        Ok(())
    }

    /// Round 135 B (thread 4941728245): a foreign file dropped into our staging
    /// folder by someone else must survive a cancelled or failed export.
    #[test]
    fn r135_b_foreign_file_added_to_staging_survives_cleanup() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let mut staging = StagingDir::create_for(&out)?;
        stage_file(&mut staging, "INDEX.md", b"staged")?;
        let staging_path = staging.path.clone();

        let foreign = staging_path.join("foreign.txt");
        fs::write(&foreign, b"dropped by someone else")?;

        // Cancel / drop without committing.
        drop(staging);

        assert!(
            staging_path.is_dir(),
            "staging folder must remain when a foreign file is inside"
        );
        assert_eq!(
            fs::read(&foreign)?,
            b"dropped by someone else",
            "foreign file added to staging must survive cleanup"
        );
        assert!(
            !staging_path.join("INDEX.md").exists(),
            "exporter's own staged file is removed"
        );
        assert!(
            !staging_path.join(EXPORT_FOLDER_MARKER).exists(),
            "exporter's own folder marker is removed"
        );
        Ok(())
    }

    /// Round 136 A (threads 4943793326 & 4941728245): if another process
    /// creates `INDEX.md` inside the staging folder right before `create_new`,
    /// the sink fails with `AlreadyExists` without returning a created handle,
    /// so `StagingDir::drop` leaves the foreign file untouched.
    #[test]
    fn r136_a_foreign_file_created_between_check_and_create_new_survives() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let mut staging = StagingDir::create_for(&out)?;
        let staging_path = staging.path.clone();

        test_hooks::set_before_sink_write(|entry_path: &Path| {
            fs::write(entry_path, b"foreign file").unwrap();
        });

        let mut sink = FsExportSink;
        let err = staging
            .write_file(&mut sink, "INDEX.md", b"wros export")
            .expect_err("create_new must fail when foreign file already exists");
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);

        drop(staging);

        let foreign = staging_path.join("INDEX.md");
        assert!(
            foreign.is_file(),
            "foreign file must survive StagingDir::drop"
        );
        assert_eq!(fs::read(&foreign)?, b"foreign file");
        assert!(
            !staging_path.join(EXPORT_FOLDER_MARKER).exists(),
            "exporter's own marker is still cleaned up"
        );
        Ok(())
    }

    /// Round 136 A (threads 4943793326 & 4941728245): when the sink creates a
    /// file with `create_new` and a later write/sync on that handle fails, its
    /// handle-derived identity is still recorded so `StagingDir::drop` removes
    /// the partial file and the staging folder.
    #[test]
    fn r136_a_file_created_then_failed_write_is_cleaned_up() -> TestResult {
        struct CreateThenFailSink;
        impl ExportSink for CreateThenFailSink {
            fn write_file(
                &mut self,
                dir: &Path,
                filename: &str,
                _contents: &[u8],
            ) -> (Option<CreatedFileIdentity>, io::Result<()>) {
                let path = dir.join(filename);
                let mut file = match File::options().write(true).create_new(true).open(&path) {
                    Ok(file) => file,
                    Err(err) => return (None, Err(err)),
                };
                let created = match CreatedFileIdentity::from_file(&file) {
                    Ok(id) => Some(id),
                    Err(err) => return (None, Err(err)),
                };
                let _ = file.write_all(b"partial");
                (
                    created,
                    Err(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "injected write failure after create_new",
                    )),
                )
            }
        }

        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let mut staging = StagingDir::create_for(&out)?;
        let staging_path = staging.path.clone();

        let mut sink = CreateThenFailSink;
        let err = staging
            .write_file(&mut sink, "INDEX.md", b"full content")
            .expect_err("injected write failure must propagate");
        assert_eq!(err.kind(), io::ErrorKind::WriteZero);
        assert!(
            staging_path.join("INDEX.md").is_file(),
            "partial file exists before StagingDir drops"
        );

        drop(staging);

        assert!(
            !staging_path.exists(),
            "partial file WrOS created and its staging folder must be cleaned up on drop"
        );
        Ok(())
    }

    /// Round 136 B (thread 4943793356): when `LATEST.txt` was absent at
    /// validation time and another program creates it right before commit,
    /// `RENAME_NOREPLACE` refuses the export and leaves the newcomer untouched.
    #[cfg(all(target_os = "linux", feature = "runtime"))]
    #[test]
    fn r136_b_latest_created_after_validation_is_kept() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let cancel = CancelHandle::default();
        let mut staging = StagingDir::create_for(&out)?;
        stage_file(&mut staging, "INDEX.md", b"v1")?;

        let newcomer_id = std::rc::Rc::new(std::cell::RefCell::new(None));
        let cap = newcomer_id.clone();
        test_hooks::set_before_latest_rename(move |dest: &Path| {
            let latest = dest.join(LATEST_FILENAME);
            fs::write(&latest, b"writer's own notes\n").unwrap();
            *cap.borrow_mut() = Some(identity(&latest.symlink_metadata().unwrap()));
        });

        let err = staging
            .publish(&cancel)
            .expect_err("newcomer LATEST.txt created before rename must be refused");
        assert!(err.is_replaced_after_choice(), "got {err}");
        let latest = out.join(LATEST_FILENAME);
        assert_eq!(fs::read(&latest)?, b"writer's own notes\n");
        assert_eq!(
            Some(identity(&latest.symlink_metadata()?)),
            *newcomer_id.borrow(),
            "newcomer LATEST.txt inode must be completely untouched"
        );
        assert!(
            !out.join("export-0001").exists(),
            "unreferenced promoted folder is cleaned up on refusal"
        );
        Ok(())
    }

    /// Someone saves over LATEST.txt just before the export, and again while it is put back.
    #[cfg(all(target_os = "linux", feature = "runtime"))]
    #[test]
    fn nothing_is_cleaned_up_while_another_program_keeps_saving() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let cancel = CancelHandle::default();
        let mut staging = StagingDir::create_for(&out)?;
        stage_file(&mut staging, "INDEX.md", b"v1")?;
        staging.publish(&cancel)?;
        let mut staging = StagingDir::create_for(&out)?;
        stage_file(&mut staging, "INDEX.md", b"v2")?;
        let save = |dest: &Path, text: &str| {
            fs::write(dest.join("theirs"), text).unwrap();
            fs::rename(dest.join("theirs"), dest.join(LATEST_FILENAME)).unwrap();
        };
        test_hooks::set_before_latest_rename(move |dest: &Path| save(dest, "first"));
        test_hooks::set_before_rollback(move |dest: &Path| save(dest, "second"));
        let err = staging.publish(&cancel).expect_err("the file isn't WrOS's");
        assert!(!err.is_replaced_after_choice(), "got {err}");
        assert_eq!(fs::read(out.join(LATEST_FILENAME))?, b"second");
        let kept: Vec<_> = fs::read_dir(out.join("export-0002"))?
            .filter_map(|entry| fs::read(entry.ok()?.path()).ok())
            .collect();
        assert!(kept.contains(&b"first".to_vec()) && kept.contains(&b"v2".to_vec()));
        Ok(())
    }

    /// Round 136 B (thread 4943793356): when `LATEST.txt` existed at
    /// validation time and another program replaces it right before commit,
    /// `RENAME_EXCHANGE` detects the identity/content mismatch, exchanges it
    /// back untouched, and refuses the export.
    #[cfg(all(target_os = "linux", feature = "runtime"))]
    #[test]
    fn r136_b_latest_replaced_after_validation_is_restored() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let cancel = CancelHandle::default();

        let mut s1 = StagingDir::create_for(&out)?;
        stage_file(&mut s1, "INDEX.md", b"v1")?;
        s1.publish(&cancel)?;

        let mut s2 = StagingDir::create_for(&out)?;
        stage_file(&mut s2, "INDEX.md", b"v2")?;

        let newcomer_id = std::rc::Rc::new(std::cell::RefCell::new(None));
        let cap = newcomer_id.clone();
        test_hooks::set_before_latest_rename(move |dest: &Path| {
            let newcomer = dest.join(".writer-newcomer");
            fs::write(&newcomer, b"writer replaced LATEST.txt\n").unwrap();
            let latest = dest.join(LATEST_FILENAME);
            fs::rename(&newcomer, &latest).unwrap();
            *cap.borrow_mut() = Some(identity(&latest.symlink_metadata().unwrap()));
        });

        let err = s2
            .publish(&cancel)
            .expect_err("replaced LATEST.txt before rename must be refused");
        assert!(err.is_replaced_after_choice(), "got {err}");
        let latest = out.join(LATEST_FILENAME);
        assert_eq!(fs::read(&latest)?, b"writer replaced LATEST.txt\n");
        assert_eq!(
            Some(identity(&latest.symlink_metadata()?)),
            *newcomer_id.borrow(),
            "newcomer LATEST.txt must be restored with its exact inode"
        );
        assert!(
            !out.join("export-0002").exists(),
            "unreferenced promoted folder is cleaned up on refusal"
        );
        Ok(())
    }

    #[cfg(all(target_os = "linux", feature = "runtime"))]
    #[test]
    fn rc36_maj_b_014_a_file_left_by_a_stopped_export_is_never_cleaned_up() -> TestResult {
        let tmp = TempDir::new()?;
        let out = tmp.path().join("export");
        let cancel = CancelHandle::default();
        let publish = |text: &[u8]| -> TestResult {
            let mut staging = StagingDir::create_for(&out)?;
            stage_file(&mut staging, "INDEX.md", text)?;
            staging.publish(&cancel)?;
            Ok(())
        };
        publish(b"v1")?;
        // The power went just after the writer's file came out of LATEST.txt.
        let left = out
            .join("export-0001")
            .join(format!("{LATEST_TMP_PREFIX}1-1"));
        fs::write(&left, b"writer's own notes\n")?;
        publish(b"v2")?;
        assert_eq!(fs::read(&left)?, b"writer's own notes\n");
        // One with a pointer of WrOS's own goes like any other.
        fs::write(&left, b"export-0001\n")?;
        publish(b"v3")?;
        assert!(!out.join("export-0001").exists() && !out.join("export-0002").exists());
        assert!(out.join("export-0003").exists());
        Ok(())
    }

    #[cfg(all(target_os = "linux", feature = "runtime"))]
    #[test]
    fn a_file_saved_while_the_pointer_goes_back_stays_latest() -> TestResult {
        for (earlier, in_place) in [(true, false), (false, false), (true, true), (false, true)] {
            let tmp = TempDir::new()?;
            let out = tmp.path().join("export");
            let cancel = CancelHandle::default();
            if earlier {
                let mut staging = StagingDir::create_for(&out)?;
                stage_file(&mut staging, "INDEX.md", b"v1")?;
                staging.publish(&cancel)?;
            }
            let mut staging = StagingDir::create_for(&out)?;
            stage_file(&mut staging, "INDEX.md", b"v2")?;
            let name = if earlier {
                "export-0002"
            } else {
                "export-0001"
            };
            test_hooks::set_before_latest_rename(move |dest: &Path| {
                fs::rename(dest.join(name), dest.join("moved-away")).unwrap();
            });
            test_hooks::set_before_rollback(move |dest: &Path| {
                let latest = dest.join(LATEST_FILENAME);
                if in_place {
                    fs::write(&latest, b"writer's own notes\n").unwrap();
                } else {
                    fs::write(dest.join("theirs"), b"writer's own notes\n").unwrap();
                    fs::rename(dest.join("theirs"), &latest).unwrap();
                }
            });
            let error = staging.publish(&cancel).unwrap_err().to_string();
            if earlier {
                // The folder isn't there any more, so it isn't named as the place to look.
                assert!(
                    error.contains("in the export folder that was at"),
                    "{error}"
                );
            }
            assert_eq!(
                fs::read(out.join(LATEST_FILENAME))?,
                b"writer's own notes
"
            );
        }
        Ok(())
    }

    #[cfg(all(target_os = "linux", feature = "runtime"))]
    #[test]
    fn rc36_maj_b_015_a_moved_export_leaves_the_last_good_one() -> TestResult {
        for earlier in [true, false] {
            let tmp = TempDir::new()?;
            let out = tmp.path().join("export");
            let cancel = CancelHandle::default();
            if earlier {
                let mut staging = StagingDir::create_for(&out)?;
                stage_file(&mut staging, "INDEX.md", b"v1")?;
                staging.publish(&cancel)?;
            }
            let mut staging = StagingDir::create_for(&out)?;
            stage_file(&mut staging, "INDEX.md", b"v2")?;
            let name = if earlier {
                "export-0002"
            } else {
                "export-0001"
            };
            test_hooks::set_before_latest_rename(move |dest: &Path| {
                fs::rename(dest.join(name), dest.join("moved-away")).unwrap();
            });
            assert!(staging.publish(&cancel).is_err());
            assert_eq!(out.join(LATEST_FILENAME).exists(), earlier);
            if earlier {
                assert_eq!(fs::read(out.join(LATEST_FILENAME))?, b"export-0001\n");
                assert_eq!(fs::read(out.join("export-0001/INDEX.md"))?, b"v1");
            }
            assert_eq!(fs::read(out.join("moved-away/INDEX.md"))?, b"v2");
        }
        Ok(())
    }
}
