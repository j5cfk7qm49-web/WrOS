//! Atomic, versioned WrOS bundle export.
//!
//! Exports write into a sibling staging directory, hash and sync every file,
//! write a `COMPLETE` marker last, and atomically rename the completed staging
//! directory to the target path. The live library is read-only throughout and
//! never modified.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::graph::LibraryId;
use crate::graph::bundle::BundleError;
use crate::graph::bundle::authority::{
    BlobAvailability, PinnedGeneration, pin_loaded_store, pin_replica, resolve_media_inventory,
};
use crate::graph::bundle::format::{
    AUTHORITY_DIR, AttachmentEntry, AttachmentInventory, AttachmentStatus, AuthorityInventory,
    BLOBS_DIR, BUNDLE_FORMAT_VERSION, BundleManifest, BundleRecord, CHECKPOINT_PENDING_REL,
    CHECKPOINT_SNAPSHOT_REL, COMPLETE_MARKER, EXCLUDED_CATEGORIES, FileDigest, MANIFEST_FILE,
    MANIFEST_HASH_FILE, MAX_MANIFEST_BYTES, MissingBlob, RECORD_STREAM_VERSION, RECORDS_FILE,
    load_store_readonly, read_optional_device_id, sha256_hex, staging_dir_for,
};
use crate::graph::publication::{ENVELOPE_VERSION, History};
use crate::loro_store::PagedLoroStore;
use crate::storage::sync_directory;

#[derive(Clone, Debug, Default)]
pub struct ExportOptions {
    /// Directory holding content-addressed SHA-256 media blobs (e.g.
    /// `<library>/files`). When `None`, referenced blobs are recorded as
    /// missing in the attachment inventory.
    pub media_root: Option<PathBuf>,
    /// Exporting device identity recorded as provenance only. Restores must
    /// allocate a fresh device ID distinct from this value.
    pub source_device: Option<u64>,
    /// Optional explicit library ID. It is used only for an empty library;
    /// any other library already has one, and a different ID is refused.
    pub explicit_library_id: Option<LibraryId>,
}

#[derive(Clone, Debug)]
pub struct ExportReport {
    pub bundle_dir: PathBuf,
    pub manifest: BundleManifest,
    pub included_blobs: Vec<String>,
    pub missing_blobs: Vec<MissingBlob>,
}

/// Export a complete, versioned WrOS bundle from an in-memory `PagedLoroStore`.
pub fn export_replica(
    replica: &PagedLoroStore,
    destination: &Path,
    options: &ExportOptions,
) -> Result<ExportReport, BundleError> {
    let pinned = pin_replica(replica)?;
    let history = replica.graph_history()?;
    export_pinned(&pinned, &history, destination, options)
}

/// Export a complete, versioned WrOS bundle from a Brain `store/` directory on
/// disk without modifying or locking the live library for writing.
pub fn export_store_dir(
    store_root: &Path,
    destination: &Path,
    options: &ExportOptions,
) -> Result<ExportReport, BundleError> {
    // One read of the store feeds both the pinned checkpoint and the record
    // stream, so a save during export cannot split them.
    let loaded = load_store_readonly(store_root)?;
    let pinned = pin_loaded_store(&loaded)?;
    let history = loaded.replica.graph_history()?;
    export_pinned(&pinned, &history, destination, options)
}

/// Export a complete, versioned WrOS bundle from a WrOS Brain library root
/// (`<library>/store` + `<library>/files`). Derived SQLite caches, readable
/// copies, UI settings, credentials, keys, and `device-id` are excluded.
pub fn export_library_dir(
    library_root: &Path,
    destination: &Path,
    options: &ExportOptions,
) -> Result<ExportReport, BundleError> {
    let store_root = library_root.join("store");
    let mut effective = options.clone();
    if effective.media_root.is_none() {
        let files = library_root.join("files");
        if files.is_dir() {
            effective.media_root = Some(files);
        }
    }
    if effective.source_device.is_none() {
        effective.source_device = read_optional_device_id(library_root)?;
    }
    export_store_dir(&store_root, destination, &effective)
}

fn export_pinned(
    pinned: &PinnedGeneration,
    history: &History,
    destination: &Path,
    options: &ExportOptions,
) -> Result<ExportReport, BundleError> {
    export_with_sync(pinned, history, destination, options, sync_directory)
}

fn export_with_sync(
    pinned: &PinnedGeneration,
    history: &History,
    destination: &Path,
    options: &ExportOptions,
    sync: impl Fn(&Path) -> io::Result<()>,
) -> Result<ExportReport, BundleError> {
    if destination.exists() {
        return Err(BundleError::DestinationExists(destination.to_owned()));
    }
    let parent = destination.parent().ok_or_else(|| {
        BundleError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Export destination has no parent directory",
        ))
    })?;
    if !parent.as_os_str().is_empty() {
        fs::create_dir_all(parent)?;
    }

    // A v1-only library has no published identity yet, but its first graph
    // command will take the one derived from its oldest edit. Record that
    // one, so a restored copy and the original name the same library.
    let own = pinned.library_id.or_else(|| history.library_or_derived());
    let library_id = match (own, options.explicit_library_id) {
        (Some(existing), Some(explicit)) if existing != explicit => {
            return Err(BundleError::LibraryIdMismatch {
                expected: Some(explicit),
                found: Some(existing),
            });
        }
        (Some(existing), _) => Some(existing),
        // An empty library has no identity yet and its first graph command
        // will generate one, so a restored copy could not keep an ID chosen
        // here. Refuse it rather than record a promise restore cannot keep.
        (None, Some(explicit)) => {
            return Err(BundleError::LibraryIdMismatch {
                expected: Some(explicit),
                found: None,
            });
        }
        (None, None) => None,
    };

    let staging = staging_dir_for(destination, "export-staging")?;
    fs::create_dir(&staging)?;
    let guard = Staging(staging);
    let (manifest, included_blobs, missing_blobs) = write_staged_bundle(
        &guard.0,
        pinned,
        history,
        library_id,
        options.source_device,
        options.media_root.as_deref(),
    )?;
    sync(&guard.0)?;
    publish_new(&guard.0, destination).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            BundleError::DestinationExists(destination.to_owned())
        } else {
            BundleError::Io(error)
        }
    })?;
    guard.disarm();
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    sync(parent).map_err(|source| {
        io::Error::other(PublishedBundle {
            destination: destination.to_owned(),
            source,
        })
    })?;
    Ok(ExportReport {
        bundle_dir: destination.to_owned(),
        manifest,
        included_blobs,
        missing_blobs,
    })
}

/// The bundle is visible. The parent directory sync failed after publication.
#[derive(Debug, thiserror::Error)]
#[error(
    "Bundle published at {destination}, but its folder could not be synced. Inspect the bundle before trying again. {source}"
)]
pub struct PublishedBundle {
    pub destination: PathBuf,
    #[source]
    pub source: io::Error,
}

struct Staging(PathBuf);

impl Staging {
    fn disarm(mut self) {
        self.0.clear();
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(target_os = "linux")]
fn publish_new(staged: &Path, destination: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let old = CString::new(staged.as_os_str().as_bytes())?;
    let new = CString::new(destination.as_os_str().as_bytes())?;
    // Both paths are live NUL-terminated strings. No overwrite fallback.
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            old.as_ptr(),
            libc::AT_FDCWD,
            new.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "linux"))]
fn publish_new(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Cannot publish a bundle without atomic no-replace support",
    ))
}

fn write_staged_bundle(
    staging: &Path,
    pinned: &PinnedGeneration,
    history: &History,
    library_id: Option<LibraryId>,
    source_device: Option<u64>,
    media_root: Option<&Path>,
) -> Result<(BundleManifest, Vec<String>, Vec<MissingBlob>), BundleError> {
    // 1. Write authoritative Loro checkpoint files.
    let authority_dir = staging.join(AUTHORITY_DIR);
    fs::create_dir_all(&authority_dir)?;

    let snapshot_path = staging.join(CHECKPOINT_SNAPSHOT_REL);
    write_synced(&snapshot_path, &pinned.checkpoint.snapshot)?;
    let snapshot_digest = FileDigest {
        relative_path: CHECKPOINT_SNAPSHOT_REL.into(),
        sha256: pinned.checkpoint_sha256.clone(),
        bytes: pinned.checkpoint.snapshot.len() as u64,
        record_count: None,
    };

    let pending_digest = if let Some(pending_bytes) = &pinned.checkpoint.pending {
        let pending_path = staging.join(CHECKPOINT_PENDING_REL);
        write_synced(&pending_path, pending_bytes)?;
        Some(FileDigest {
            relative_path: CHECKPOINT_PENDING_REL.into(),
            sha256: pinned
                .pending_sha256
                .clone()
                .unwrap_or_else(|| sha256_hex(pending_bytes)),
            bytes: pending_bytes.len() as u64,
            record_count: None,
        })
    } else {
        None
    };
    sync_directory(&authority_dir)?;

    // 2. Stream versioned WrOS interchange records to `records.ndjson`.
    let records_path = staging.join(RECORDS_FILE);
    let records_digest = write_record_stream(&records_path, history)?;

    // 3. Resolve and copy available content-addressed attachment blobs.
    let media_resolutions = resolve_media_inventory(history, media_root)?;
    let blobs_dir = staging.join(BLOBS_DIR);
    fs::create_dir_all(&blobs_dir)?;

    let mut entries = Vec::with_capacity(media_resolutions.len());
    let mut included_blobs = Vec::new();
    let mut missing_blobs = Vec::new();

    for resolution in media_resolutions {
        let req = resolution.requirement;
        match resolution.availability {
            BlobAvailability::Available { path, size } => {
                let relative_path = format!("{BLOBS_DIR}/{}", req.sha256);
                let target = staging.join(&relative_path);
                copy_and_verify_blob(
                    &path,
                    &target,
                    &req.sha256,
                    req.expected_size.or(Some(size)),
                )?;
                included_blobs.push(req.sha256.clone());
                entries.push(AttachmentEntry {
                    sha256: req.sha256,
                    expected_size: Some(size),
                    name: req.name,
                    kind: req.kind,
                    references: req.references,
                    availability: AttachmentStatus::Included { relative_path },
                });
            }
            BlobAvailability::Missing => {
                missing_blobs.push(MissingBlob {
                    sha256: req.sha256.clone(),
                    expected_size: req.expected_size,
                    name: req.name.clone(),
                    references: req.references.clone(),
                });
                entries.push(AttachmentEntry {
                    sha256: req.sha256,
                    expected_size: req.expected_size,
                    name: req.name,
                    kind: req.kind,
                    references: req.references,
                    availability: AttachmentStatus::Missing,
                });
            }
            BlobAvailability::Corrupt {
                path,
                expected_sha256,
                actual_sha256,
            } => {
                if expected_sha256 == actual_sha256
                    && let Some(expected) = req.expected_size
                {
                    let actual = path.symlink_metadata()?.len();
                    return Err(BundleError::BadInventory(format!(
                        "Blob {} size mismatch: expected {expected}, actual {actual}",
                        path.display()
                    )));
                }
                return Err(BundleError::ChecksumMismatch {
                    path: path.display().to_string(),
                    expected: expected_sha256,
                    actual: actual_sha256,
                });
            }
        }
    }
    sync_directory(&blobs_dir)?;

    // 4. Write manifest, manifest checksum, and final COMPLETE marker.
    let manifest = BundleManifest {
        format_version: BUNDLE_FORMAT_VERSION,
        record_stream_version: RECORD_STREAM_VERSION,
        envelope_version: ENVELOPE_VERSION,
        complete: true,
        library_id,
        exported_from_device: source_device,
        frontier: pinned.frontier.clone(),
        authority: AuthorityInventory {
            engine: pinned.engine,
            snapshot: snapshot_digest,
            pending: pending_digest,
            coverage: pinned.coverage.clone(),
        },
        records: records_digest,
        attachments: AttachmentInventory { entries },
        excluded_categories: EXCLUDED_CATEGORIES
            .iter()
            .map(|item| (*item).to_owned())
            .collect(),
    };

    let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
    check_manifest_size(manifest_bytes.len())?;
    let manifest_hash = sha256_hex(&manifest_bytes);
    write_synced(&staging.join(MANIFEST_FILE), &manifest_bytes)?;
    write_synced(
        &staging.join(MANIFEST_HASH_FILE),
        format!("{manifest_hash}\n").as_bytes(),
    )?;
    write_synced(
        &staging.join(COMPLETE_MARKER),
        format!("wros-bundle-v{BUNDLE_FORMAT_VERSION}\n").as_bytes(),
    )?;

    Ok((manifest, included_blobs, missing_blobs))
}

fn check_manifest_size(bytes: usize) -> Result<(), BundleError> {
    if bytes as u64 > MAX_MANIFEST_BYTES {
        return Err(BundleError::BadInventory(
            "This library names more source files than one bundle can list (64 MiB of names)"
                .into(),
        ));
    }
    Ok(())
}

fn write_record_stream(path: &Path, history: &History) -> Result<FileDigest, BundleError> {
    let file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let mut writer = BufWriter::new(file);
    let mut hasher = Sha256::new();
    let mut total_bytes = 0u64;
    let mut record_count = 0usize;

    for edit in history.legacy.values() {
        let record = BundleRecord::LegacyEdit(Box::new(edit.clone()));
        let line = serde_json::to_vec(&record.to_stream_line()?)?;
        writer.write_all(&line)?;
        writer.write_all(b"\n")?;
        hasher.update(&line);
        hasher.update(b"\n");
        total_bytes += line.len() as u64 + 1;
        record_count += 1;
    }

    for command in history.commands.values() {
        let record = BundleRecord::GraphCommand(Box::new(command.clone()));
        let line = serde_json::to_vec(&record.to_stream_line()?)?;
        writer.write_all(&line)?;
        writer.write_all(b"\n")?;
        hasher.update(&line);
        hasher.update(b"\n");
        total_bytes += line.len() as u64 + 1;
        record_count += 1;
    }

    writer.flush()?;
    writer.get_ref().sync_all()?;

    Ok(FileDigest {
        relative_path: RECORDS_FILE.into(),
        sha256: format!("{:x}", hasher.finalize()),
        bytes: total_bytes,
        record_count: Some(record_count),
    })
}

fn copy_and_verify_blob(
    source_path: &Path,
    target_path: &Path,
    expected_sha256: &str,
    expected_size: Option<u64>,
) -> Result<(), BundleError> {
    let mut source = File::open(source_path)?;
    let mut target = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target_path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut copied = 0u64;

    loop {
        let count = source.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        target.write_all(&buffer[..count])?;
        hasher.update(&buffer[..count]);
        copied += count as u64;
    }
    target.sync_all()?;

    let actual_sha256 = format!("{:x}", hasher.finalize());
    if actual_sha256 != expected_sha256 {
        return Err(BundleError::ChecksumMismatch {
            path: source_path.display().to_string(),
            expected: expected_sha256.to_owned(),
            actual: actual_sha256,
        });
    }
    if let Some(size) = expected_size
        && copied != size
    {
        return Err(BundleError::BadInventory(format!(
            "Blob {expected_sha256} changed size during export: expected {size}, copied {copied}"
        )));
    }
    Ok(())
}

fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    use super::*;
    use crate::replica::Replica;
    use std::os::unix::fs::MetadataExt;

    fn publish(
        dest: &Path,
        sync: impl Fn(&Path) -> io::Result<()>,
    ) -> Result<ExportReport, BundleError> {
        let store = PagedLoroStore::new(11).unwrap();
        export_with_sync(
            &pin_replica(&store).unwrap(),
            &store.graph_history().unwrap(),
            dest,
            &ExportOptions::default(),
            sync,
        )
    }

    #[test]
    fn rc36_cr250_087_failed_final_sync_removes_staging() {
        let dir = tempfile::tempdir().unwrap();
        let result = publish(&dir.path().join("bundle"), |path| {
            assert!(path.join(COMPLETE_MARKER).is_file());
            Err(io::Error::other("sync failed"))
        });
        assert!(result.is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn rc36_cr250_088_cr254_a02_new_empty_directory_survives() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("bundle");
        let inode = std::cell::Cell::new(0);
        let result = publish(&dest, |path| {
            if path != dir.path() {
                fs::create_dir(&dest)?;
                inode.set(dest.metadata()?.ino());
            }
            Ok(())
        });
        assert_eq!(dest.metadata().unwrap().ino(), inode.get());
        assert!(matches!(result, Err(BundleError::DestinationExists(_))));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn rc36_cr250_089_published_bundle_survives_parent_sync_failure() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("bundle");
        let error = publish(&dest, |path| {
            if path == dir.path() {
                Err(io::Error::other("sync failed"))
            } else {
                Ok(())
            }
        })
        .unwrap_err()
        .to_string();
        assert!(dest.join(COMPLETE_MARKER).is_file());
        assert!(
            error.contains("published") && error.contains(&dest.display().to_string()),
            "{error}"
        );
    }

    #[test]
    fn rc36_cr250_090_wrong_media_size_names_both_lengths() {
        use crate::library::{Edition, Media, MediaKind, bibliography_for_work};
        use crate::model::{Builtin, Change, Edit, OpId, Place};
        let dir = tempfile::tempdir().unwrap();
        let hash = sha256_hex(b"test");
        fs::write(dir.path().join(&hash), b"test").unwrap();
        let mut store = PagedLoroStore::new(11).unwrap();
        let mut edition = Edition::new(
            bibliography_for_work(Builtin::Book, "Water", &[]),
            1700000000,
        );
        edition.files.push(Media {
            sha256: hash,
            size: 999,
            name: "water.pdf".into(),
            kind: MediaKind::Pdf,
        });
        store
            .append(Edit {
                id: OpId {
                    clock: 1,
                    device: 11,
                },
                dependencies: Default::default(),
                change: Change::CreateWork {
                    place: Place::default(),
                    edition,
                },
            })
            .unwrap();
        let error = export_replica(
            &store,
            &dir.path().join("bundle"),
            &ExportOptions {
                media_root: Some(dir.path().to_owned()),
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("size") && error.contains("expected 999") && error.contains("actual 4"),
            "{error}"
        );
    }
}

#[cfg(test)]
mod size_tests {
    use super::*;

    #[test]
    fn a_bundle_too_long_to_read_back_is_not_written() {
        let most = usize::try_from(MAX_MANIFEST_BYTES).unwrap();
        assert!(check_manifest_size(most).is_ok());
        assert!(check_manifest_size(most + 1).is_err());
    }
}
