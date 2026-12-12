//! Staged output directory publishing for Markdown exports.
//!
//! Writes every file into a fresh sibling staging directory, syncs each file
//! and the staging directory, and swaps the completed directory into place only
//! after every write succeeds and cancellation has not been requested.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::graph::query::CancelHandle;
use crate::storage;

use super::ExportError;

static STAGING_COUNTER: AtomicU64 = AtomicU64::new(1);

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
