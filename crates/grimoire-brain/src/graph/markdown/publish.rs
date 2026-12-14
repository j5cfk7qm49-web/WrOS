//! Staged output directory publishing for Markdown exports.
//!
//! Writes every file into a fresh sibling staging directory, syncs each file
//! and the staging directory, and swaps the completed directory into place only
//! after every write succeeds and cancellation has not been requested.
//!
//! Every export carries an [`EXPORT_MARKER`] file. An existing destination is
//! replaced only when it is empty or carries that marker, so a folder of the
//! writer's own files is never deleted. On Linux the swap is one atomic
//! exchange, so a reader always sees a complete export. Elsewhere the old
//! export is moved aside first; if the process stops between the two moves,
//! the next export puts the previous one back before it starts.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::graph::query::CancelHandle;
use crate::storage;

use super::ExportError;

static STAGING_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Hidden file that marks a folder as a Markdown export this exporter owns
/// and may replace.
pub const EXPORT_MARKER: &str = ".wros-markdown-export";

const EXPORT_MARKER_TEXT: &[u8] = b"This folder is a WrOS Brain Markdown export.\n\
Exporting to it again replaces everything in it.\n";

/// Abstraction over writing files into the staging directory so tests can
/// inject deterministic write failures without modifying filesystem permissions.
pub trait ExportSink {
    fn write_file(&mut self, dir: &Path, filename: &str, contents: &[u8]) -> io::Result<()>;
}

/// Default durable filesystem sink: writes each file and calls `sync_all`.
#[derive(Debug, Default)]
pub struct FsExportSink;

impl ExportSink for FsExportSink {
    fn write_file(&mut self, dir: &Path, filename: &str, contents: &[u8]) -> io::Result<()> {
        let path = dir.join(filename);
        let mut file = File::create(&path)?;
        file.write_all(contents)?;
        file.sync_all()?;
        Ok(())
    }
}

/// A fresh staging directory that removes itself automatically if dropped
/// before [`StagingDir::publish`] succeeds.
pub struct StagingDir {
    parent: PathBuf,
    path: PathBuf,
    committed: bool,
}

impl StagingDir {
    /// Create a fresh sibling staging directory next to `destination`.
    pub fn create_for(destination: &Path) -> Result<Self, ExportError> {
        let (parent, name) = validate_destination(destination)?;
        fs::create_dir_all(&parent)?;
        recover_interrupted_swap(&parent, &name, destination)?;
        check_replaceable(destination)?;

        let pid = std::process::id();
        for _ in 0..1024 {
            let seq = STAGING_COUNTER.fetch_add(1, Ordering::Relaxed);
            let candidate = parent.join(format!(".{name}.staging-{pid}-{seq}"));
            match fs::create_dir(&candidate) {
                Ok(()) => {
                    return Ok(Self {
                        parent,
                        path: candidate,
                        committed: false,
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

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Sync the staging directory and atomically replace `destination`.
    ///
    /// If `destination` already exists, it is moved aside to a sibling backup
    /// directory first. If moving the new directory into place fails, the
    /// previous directory is restored before returning the error.
    pub fn publish(mut self, destination: &Path, cancel: &CancelHandle) -> Result<(), ExportError> {
        if cancel.is_cancelled() {
            return Err(ExportError::Cancelled);
        }

        write_marker(&self.path)?;
        storage::sync_directory(&self.path)?;

        if cancel.is_cancelled() {
            return Err(ExportError::Cancelled);
        }

        if destination.exists() {
            if !destination.is_dir() {
                return Err(ExportError::InvalidDestination(format!(
                    "Export destination '{}' exists and is not a directory",
                    destination.display()
                )));
            }
            check_replaceable(destination)?;
            if exchange_directories(&self.path, destination)? {
                // `self.path` now holds the previous export.
                self.committed = true;
                storage::sync_directory(&self.parent)?;
                let _ = fs::remove_dir_all(&self.path);
                let _ = storage::sync_directory(&self.parent);
                return Ok(());
            }
            let backup = allocate_backup_path(&self.parent, destination)?;
            fs::rename(destination, &backup)?;
            match fs::rename(&self.path, destination) {
                Ok(()) => {
                    self.committed = true;
                    storage::sync_directory(&self.parent)?;
                    // Best-effort cleanup of superseded export.
                    let _ = fs::remove_dir_all(&backup);
                    let _ = storage::sync_directory(&self.parent);
                    Ok(())
                }
                Err(err) => {
                    // Roll back so the prior complete export remains intact.
                    let _ = fs::rename(&backup, destination);
                    let _ = storage::sync_directory(&self.parent);
                    Err(ExportError::Io(err))
                }
            }
        } else {
            fs::rename(&self.path, destination)?;
            self.committed = true;
            storage::sync_directory(&self.parent)?;
            Ok(())
        }
    }
}

impl Drop for StagingDir {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn validate_destination(destination: &Path) -> Result<(PathBuf, String), ExportError> {
    if destination.as_os_str().is_empty() {
        return Err(ExportError::InvalidDestination(
            "Export destination path is empty".into(),
        ));
    }
    if destination.exists() && !destination.is_dir() {
        return Err(ExportError::InvalidDestination(format!(
            "Export destination '{}' exists and is not a directory",
            destination.display()
        )));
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

fn allocate_backup_path(parent: &Path, destination: &Path) -> Result<PathBuf, ExportError> {
    let name = destination
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("export");
    let pid = std::process::id();
    for _ in 0..1024 {
        let seq = STAGING_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{name}.previous-{pid}-{seq}"));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err(ExportError::Io(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "Could not allocate a unique backup directory for swap",
    )))
}

fn write_marker(dir: &Path) -> io::Result<()> {
    let mut file = File::create(dir.join(EXPORT_MARKER))?;
    file.write_all(EXPORT_MARKER_TEXT)?;
    file.sync_all()
}

/// An existing destination may be replaced only when it is empty or is an
/// export this exporter made. Anything else holds the writer's own files.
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
        Ok(marker) if marker.is_file() => Ok(()),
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

/// If a previous export was moved aside and the process stopped before the
/// new one moved in, put the newest previous export back.
fn recover_interrupted_swap(
    parent: &Path,
    name: &str,
    destination: &Path,
) -> Result<(), ExportError> {
    match destination.symlink_metadata() {
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(ExportError::Io(error)),
    }
    let prefix = format!(".{name}.previous-");
    let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;
    let entries = match fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(ExportError::Io(error)),
    };
    for entry in entries {
        let entry = entry?;
        let Some(file_name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !file_name.starts_with(&prefix) || !entry.file_type()?.is_dir() {
            continue;
        }
        let path = entry.path();
        let modified = entry.metadata()?.modified()?;
        if newest.as_ref().is_none_or(|(time, _)| modified > *time) {
            newest = Some((modified, path));
        }
    }
    if let Some((_, previous)) = newest {
        fs::rename(&previous, destination)?;
        storage::sync_directory(parent)?;
    }
    Ok(())
}

/// Atomically swap two directories. Returns `false` when the platform or
/// filesystem cannot, so the caller falls back to moving the old one aside.
#[cfg(all(target_os = "linux", feature = "runtime"))]
fn exchange_directories(a: &Path, b: &Path) -> io::Result<bool> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let a = CString::new(a.as_os_str().as_bytes())?;
    let b = CString::new(b.as_os_str().as_bytes())?;
    // SAFETY: both paths are valid NUL-terminated C strings that outlive the
    // call, and renameat2 reads them only for the duration of the call.
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    };
    if result == 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::EINVAL | libc::ENOSYS | libc::EOPNOTSUPP) => Ok(false),
        _ => Err(error),
    }
}

#[cfg(not(all(target_os = "linux", feature = "runtime")))]
fn exchange_directories(_a: &Path, _b: &Path) -> io::Result<bool> {
    Ok(false)
}
