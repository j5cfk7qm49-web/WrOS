//! Bundle validation, pre-activation inspection, and isolated restore.
//!
//! Validation is strictly read-only and never touches any live library.
//! Isolated restore refuses non-empty destinations, preserves `LibraryId`,
//! allocates a fresh `device-id`, verifies every checksum, and stages into a
//! sibling temporary directory before atomic activation.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::graph::bundle::BundleError;
use crate::graph::bundle::authority::{CausalFrontier, enumerate_required_blobs};
use crate::graph::bundle::format::{
    AttachmentStatus, BUNDLE_FORMAT_VERSION, BundleManifest, BundleRecord, COMPLETE_MARKER,
    FileDigest, MANIFEST_FILE, MANIFEST_HASH_FILE, MAX_MANIFEST_BYTES, ManifestHeader, MissingBlob,
    RECORD_STREAM_VERSION, StreamLine, UnknownRecordSummary, extract_records_by_id,
    generate_fresh_device_id, is_valid_sha256_hex, sha256_hex, staging_dir_for,
    verify_relative_bundle_path,
};
use crate::graph::projection::rebuild::supported_payload_version;
use crate::graph::publication::{Domain, ENVELOPE_VERSION, GraphError, History};
use crate::graph::{LibraryId, Lifecycle};
use crate::loro_store::PagedLoroStore;
use crate::replica::{Checkpoint, Engine, Replica, StoreError};
use crate::storage::{Journal, sync_directory};

/// Someone else may have made this bundle. Checking it holds these files and what they decode to
/// in memory, so refuse one that would leave too little for the writing app.
fn check_memory(bytes: u64, available: Option<u64>) -> Result<(), BundleError> {
    const MIB: u64 = 1024 * 1024;
    match available {
        Some(available) if bytes.saturating_mul(3) > available => {
            Err(BundleError::BadInventory(format!(
                "Checking this bundle needs about {} MiB of free memory, and {} MiB is free",
                bytes.saturating_mul(3).div_ceil(MIB),
                available / MIB
            )))
        }
        _ => Ok(()),
    }
}

/// Memory that can be used without pushing anything out, where the system says.
fn available_memory() -> Option<u64> {
    let info = fs::read_to_string("/proc/meminfo").ok()?;
    let line = info.lines().find_map(|l| l.strip_prefix("MemAvailable:"))?;
    let kib: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    Some(kib * 1024)
}

/// Read a small member whole, or refuse it by its length before reading any of it.
fn read_small(file: File, name: &str, limit: u64) -> Result<Vec<u8>, BundleError> {
    let mut bytes = Vec::new();
    let known = file.metadata()?.len();
    // It can grow while it is read.
    if known <= limit {
        file.take(limit + 1).read_to_end(&mut bytes)?;
    }
    if known > limit || bytes.len() as u64 > limit {
        return Err(BundleError::BadInventory(format!(
            "Bundle file '{name}' is too large"
        )));
    }
    Ok(bytes)
}

/// Open a member the manifest gives a size for, and refuse any other size before reading it.
fn open_sized(bundle_dir: &Path, relative: &str, bytes: u64) -> Result<File, BundleError> {
    let file = open_member(bundle_dir, relative)?;
    let actual = file.metadata()?.len();
    if actual != bytes {
        return Err(BundleError::BadInventory(format!(
            "Bundle file '{relative}' size mismatch: expected {bytes}, got {actual}"
        )));
    }
    Ok(file)
}

#[derive(Clone, Debug)]
pub struct RestoreOptions {
    /// Explicit fresh device ID for the restored library. When `None`, a fresh
    /// random non-zero ID distinct from `exported_from_device` is generated.
    pub device_id: Option<u64>,
    /// When `true` (default), missing attachment blobs are reported in the
    /// restore report while graph records remain readable and restorable.
    /// When `false`, restore fails with [`BundleError::MissingBlobs`].
    pub allow_missing_blobs: bool,
}

impl Default for RestoreOptions {
    fn default() -> Self {
        Self {
            device_id: None,
            allow_missing_blobs: true,
        }
    }
}

impl RestoreOptions {
    pub(crate) fn resolve_device_id(
        &self,
        exported_from: Option<u64>,
        writers: &BTreeSet<u64>,
    ) -> Result<u64, BundleError> {
        match self.device_id {
            Some(0) => Err(BundleError::InvalidDeviceId),
            Some(id) if Some(id) == exported_from || writers.contains(&id) => {
                Err(BundleError::ReusedDeviceId(id))
            }
            Some(id) => Ok(id),
            None => loop {
                let id = generate_fresh_device_id(exported_from);
                if !writers.contains(&id) {
                    break Ok(id);
                }
            },
        }
    }
}

/// Summary of unresolved causal alternatives and pending operations discovered
/// during pre-activation inspection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConflictSummary {
    pub conflicted_text_tokens: usize,
    pub conflicted_edges: usize,
    pub conflicted_fields: usize,
    pub conflicted_queries: usize,
    pub legacy_pending: usize,
    pub graph_pending: usize,
}

/// Summary of unresolved references discovered during pre-activation inspection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnresolvedSummary {
    pub dangling_edges: usize,
    pub missing_blob_hashes: Vec<String>,
}

/// Read-only inspection report produced before activating a restored library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectionReport {
    pub manifest: BundleManifest,
    pub library_id: Option<LibraryId>,
    pub frontier: CausalFrontier,
    pub unknown_records: Vec<UnknownRecordSummary>,
    pub missing_blobs: Vec<MissingBlob>,
    pub present_blobs: Vec<String>,
    pub conflicts: ConflictSummary,
    pub unresolved_references: UnresolvedSummary,
    /// Graph domain payload versions in the history that this build cannot
    /// replay, as `(domain, version)`. Inspection still succeeds; restore
    /// refuses to activate such a library.
    pub unsupported_payloads: Vec<(Domain, u32)>,
}

/// Result of restoring a WrOS bundle into an isolated new directory.
#[derive(Clone, Debug)]
pub struct RestoreReport {
    pub destination: PathBuf,
    pub store_root: PathBuf,
    pub media_root: PathBuf,
    pub library_id: Option<LibraryId>,
    pub device_id: u64,
    pub exported_from_device: Option<u64>,
    pub inspection: InspectionReport,
}

/// Validate a WrOS bundle completely in read-only mode without touching any
/// live library or writing to disk.
pub fn validate_bundle(bundle_dir: &Path) -> Result<InspectionReport, BundleError> {
    let (inspection, _, _) = validate_bundle_with_checkpoint(bundle_dir)?;
    Ok(inspection)
}

/// Restore a validated WrOS bundle into an isolated new library directory.
///
/// Preserves the library's [`LibraryId`], assigns a fresh device identity,
/// writes `<destination>/store/`, `<destination>/files/`, and
/// `<destination>/device-id`, and never touches any live library.
pub fn restore_bundle_isolated(
    bundle_dir: &Path,
    destination: &Path,
    options: &RestoreOptions,
) -> Result<RestoreReport, BundleError> {
    restore_with_io(
        bundle_dir,
        destination,
        options,
        sync_directory,
        |before, after| fs::rename(before, after),
    )
}

fn restore_with_io(
    bundle_dir: &Path,
    destination: &Path,
    options: &RestoreOptions,
    sync: impl Fn(&Path) -> io::Result<()>,
    rename: impl Fn(&Path, &Path) -> io::Result<()>,
) -> Result<RestoreReport, BundleError> {
    // 1. Validate the bundle completely before creating or modifying anything.
    let (inspection, checkpoint, writers) = validate_bundle_with_checkpoint(bundle_dir)?;

    if let Some(unknown) = inspection.unknown_records.first() {
        return Err(BundleError::UnsupportedRecordVersion {
            kind: unknown.kind.clone(),
            version: unknown.record_version,
        });
    }

    // A library whose journal holds a payload this build cannot replay would
    // fail later when the graph projection is rebuilt. Refuse it before
    // anything is written.
    if let Some(&(domain, version)) = inspection.unsupported_payloads.first() {
        return Err(BundleError::Graph(GraphError::UnsupportedPayload(
            domain, version,
        )));
    }

    if !options.allow_missing_blobs && !inspection.missing_blobs.is_empty() {
        return Err(BundleError::MissingBlobs {
            count: inspection.missing_blobs.len(),
            hashes: inspection
                .missing_blobs
                .iter()
                .map(|blob| blob.sha256.clone())
                .collect(),
        });
    }

    // 2. Refuse any non-isolated or non-empty destination so a live library
    //    can never be overwritten or touched.
    let pre_existing_empty_dir = check_isolated_destination(destination)?;
    if pre_existing_empty_dir && !cfg!(unix) {
        return Err(BundleError::DestinationNotIsolated(destination.to_owned()));
    }

    let device_id =
        options.resolve_device_id(inspection.manifest.exported_from_device, &writers)?;

    let parent = destination.parent().ok_or_else(|| {
        BundleError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Restore destination has no parent directory",
        ))
    })?;
    if !parent.as_os_str().is_empty() {
        fs::create_dir_all(parent)?;
    }

    // 3. Stage the restored library into a sibling temporary directory.
    let staging = staging_dir_for(destination, "restore-staging")?;
    fs::create_dir(&staging)?;
    let staged = stage_restored_library(bundle_dir, &staging, &inspection, &checkpoint, device_id)
        .and_then(|()| {
            sync(&staging)?;
            // On Unix a single rename can replace an empty directory. Never
            // remove the writer's directory before activation succeeds.
            rename(&staging, destination)?;
            Ok(())
        });
    if let Err(error) = staged {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    sync(parent).map_err(|source| {
        io::Error::other(ActivatedLibrary {
            destination: destination.to_owned(),
            source,
        })
    })?;
    Ok(RestoreReport {
        destination: destination.to_owned(),
        store_root: destination.join("store"),
        media_root: destination.join("files"),
        library_id: inspection.library_id,
        device_id,
        exported_from_device: inspection.manifest.exported_from_device,
        inspection,
    })
}

#[derive(Debug, thiserror::Error)]
#[error(
    "Library activated at {destination}, but its folder could not be synced. Inspect this copy before retrying. {source}"
)]
pub struct ActivatedLibrary {
    pub destination: PathBuf,
    #[source]
    pub source: io::Error,
}

fn check_isolated_destination(destination: &Path) -> Result<bool, BundleError> {
    match destination.symlink_metadata() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(BundleError::Io(error)),
        Ok(meta) => {
            if !meta.is_dir() {
                return Err(BundleError::DestinationNotIsolated(destination.to_owned()));
            }
            let mut entries = fs::read_dir(destination)?;
            if entries.next().is_some() {
                return Err(BundleError::DestinationNotIsolated(destination.to_owned()));
            }
            Ok(true)
        }
    }
}

fn stage_restored_library(
    bundle_dir: &Path,
    staging: &Path,
    inspection: &InspectionReport,
    checkpoint: &Checkpoint,
    device_id: u64,
) -> Result<(), BundleError> {
    let store_dir = staging.join("store");
    let files_dir = staging.join("files");
    fs::create_dir_all(&store_dir)?;
    fs::create_dir_all(&files_dir)?;

    // Restore the Loro authority into a fresh Journal opened with the fresh
    // device ID, then checkpoint so the restored store is immediately durable.
    {
        let mut journal = Journal::<PagedLoroStore>::open(&store_dir, device_id)?;
        journal.import(&checkpoint.snapshot)?;
        if let Some(pending) = &checkpoint.pending {
            journal.import(pending)?;
        }
        journal.checkpoint()?;
    }

    // Reopen independently before activation to prove the restored store
    // survives reload and keeps the exact library ID and frontier.
    {
        let reopened = Journal::<PagedLoroStore>::open(&store_dir, device_id)?;
        let history = reopened.graph_history()?;
        // Check the identity the placement and export readers will use, not
        // only a published one, so a v1-only library is checked too.
        if history.library_or_derived() != inspection.library_id {
            return Err(BundleError::LibraryIdMismatch {
                expected: inspection.library_id,
                found: history.library_or_derived(),
            });
        }
        let reopened_frontier = CausalFrontier::from_history(&history, reopened.has_pending()?);
        if reopened_frontier != inspection.frontier {
            return Err(BundleError::BadInventory(
                "Reopened restored store frontier does not match validated bundle".into(),
            ));
        }
    }

    // Write fresh device-id matching `bounded_store.rs`'s `DEVICE_FILE`.
    let mut device_file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(staging.join("device-id"))?;
    writeln!(device_file, "{device_id}")?;
    device_file.sync_all()?;

    // Copy and re-verify every included attachment blob into `<staging>/files/`.
    for entry in &inspection.manifest.attachments.entries {
        if let AttachmentStatus::Included { relative_path } = &entry.availability {
            let source = open_member(bundle_dir, relative_path)?;
            let target = files_dir.join(&entry.sha256);
            copy_verified_blob(source, &target, &entry.sha256, entry.expected_size)?;
        }
    }
    sync_directory(&files_dir)?;
    Ok(())
}

fn copy_verified_blob(
    mut source: File,
    target_path: &Path,
    expected_sha256: &str,
    expected_size: Option<u64>,
) -> Result<(), BundleError> {
    let mut target = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target_path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;

    loop {
        let count = source.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        target.write_all(&buffer[..count])?;
        hasher.update(&buffer[..count]);
        total += count as u64;
    }
    target.sync_all()?;

    let actual_sha256 = format!("{:x}", hasher.finalize());
    if actual_sha256 != expected_sha256 {
        return Err(BundleError::ChecksumMismatch {
            path: expected_sha256.to_owned(),
            expected: expected_sha256.to_owned(),
            actual: actual_sha256,
        });
    }
    if let Some(size) = expected_size
        && total != size
    {
        return Err(BundleError::BadInventory(format!(
            "Blob {expected_sha256} size mismatch during restore: expected {size}, got {total}"
        )));
    }
    Ok(())
}

pub(super) fn validate_bundle_with_checkpoint(
    bundle_dir: &Path,
) -> Result<(InspectionReport, Checkpoint, BTreeSet<u64>), BundleError> {
    if !bundle_dir.is_dir() {
        return Err(BundleError::InterruptedExport(bundle_dir.to_owned()));
    }

    let required = |name| {
        open_member(bundle_dir, name)
            .map_err(|_| BundleError::InterruptedExport(bundle_dir.to_owned()))
    };
    required(COMPLETE_MARKER)?;
    let hash = read_small(required(MANIFEST_HASH_FILE)?, MANIFEST_HASH_FILE, 1024)?;
    let expected_manifest_hash = String::from_utf8_lossy(&hash).trim().to_owned();
    if !is_valid_sha256_hex(&expected_manifest_hash) {
        return Err(BundleError::BadInventory(
            "Invalid SHA-256 digest in manifest.sha256".into(),
        ));
    }

    let manifest_bytes = read_small(required(MANIFEST_FILE)?, MANIFEST_FILE, MAX_MANIFEST_BYTES)?;
    let actual_manifest_hash = sha256_hex(&manifest_bytes);
    if actual_manifest_hash != expected_manifest_hash {
        return Err(BundleError::ChecksumMismatch {
            path: MANIFEST_FILE.into(),
            expected: expected_manifest_hash,
            actual: actual_manifest_hash,
        });
    }

    // Check format/stream/envelope versions before strict manifest decoding so
    // future versions are reported with their exact version error.
    let header: ManifestHeader = serde_json::from_slice(&manifest_bytes)
        .map_err(|error| BundleError::BadInventory(format!("Invalid manifest JSON: {error}")))?;
    if header.format_version != BUNDLE_FORMAT_VERSION {
        return Err(BundleError::UnsupportedFormatVersion(header.format_version));
    }
    if let Some(stream_version) = header.record_stream_version
        && stream_version != RECORD_STREAM_VERSION
    {
        return Err(BundleError::UnsupportedRecordStreamVersion(stream_version));
    }
    if let Some(envelope_version) = header.envelope_version
        && envelope_version != ENVELOPE_VERSION
    {
        return Err(BundleError::UnsupportedEnvelopeVersion(envelope_version));
    }

    let manifest: BundleManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|error| BundleError::BadInventory(format!("Invalid manifest fields: {error}")))?;
    if !manifest.complete {
        return Err(BundleError::InterruptedExport(bundle_dir.to_owned()));
    }
    if manifest.authority.engine != Engine::LoroPaged {
        return Err(BundleError::UnsupportedEngine(
            manifest.authority.engine.as_str().to_owned(),
        ));
    }

    let held = [
        Some(&manifest.authority.snapshot),
        manifest.authority.pending.as_ref(),
        Some(&manifest.records),
    ]
    .into_iter()
    .flatten()
    .fold(0u64, |total, digest| total.saturating_add(digest.bytes));
    check_memory(held, available_memory())?;

    // Verify authoritative checkpoint files.
    let snapshot_bytes = read_and_verify_digest(bundle_dir, &manifest.authority.snapshot)?;
    let pending_bytes = manifest
        .authority
        .pending
        .as_ref()
        .map(|digest| read_and_verify_digest(bundle_dir, digest))
        .transpose()?;
    let checkpoint = Checkpoint {
        snapshot: snapshot_bytes,
        pending: pending_bytes,
    };

    // Verify and stream `records.ndjson`.
    let (records, unknown_records) = read_and_verify_records(bundle_dir, &manifest.records)?;

    // Verify attachment inventory and blobs.
    let mut missing_blobs = Vec::new();
    let mut present_blobs = Vec::new();
    for entry in &manifest.attachments.entries {
        if !is_valid_sha256_hex(&entry.sha256) {
            return Err(BundleError::BadInventory(format!(
                "Invalid blob SHA-256 '{}' in attachment inventory",
                entry.sha256
            )));
        }
        match &entry.availability {
            AttachmentStatus::Included { relative_path } => {
                let mut file = match entry.expected_size {
                    Some(size) => open_sized(bundle_dir, relative_path, size)?,
                    None => open_member(bundle_dir, relative_path)?,
                };
                let mut hasher = Sha256::new();
                let actual_size = io::copy(&mut file, &mut hasher)?;
                let actual_hash = format!("{:x}", hasher.finalize());
                if actual_hash != entry.sha256 {
                    return Err(BundleError::ChecksumMismatch {
                        path: relative_path.clone(),
                        expected: entry.sha256.clone(),
                        actual: actual_hash,
                    });
                }
                if let Some(expected_size) = entry.expected_size
                    && actual_size != expected_size
                {
                    return Err(BundleError::BadInventory(format!(
                        "Attachment blob '{}' size mismatch: expected {expected_size}, got {actual_size}",
                        relative_path
                    )));
                }
                present_blobs.push(entry.sha256.clone());
            }
            AttachmentStatus::Missing => {
                missing_blobs.push(MissingBlob {
                    sha256: entry.sha256.clone(),
                    expected_size: entry.expected_size,
                    name: entry.name.clone(),
                    references: entry.references.clone(),
                });
            }
        }
    }

    // Open the checkpoint in an isolated in-memory replica to verify it
    // decodes cleanly and matches the streamed interchange records.
    let ephemeral = loro::LoroDoc::new().peer_id();
    let replica = PagedLoroStore::restore(ephemeral, &checkpoint)?;
    let history = match replica.graph_history() {
        Ok(history) => history,
        Err(StoreError::Graph(GraphError::UnsupportedEnvelope(version))) => {
            return Err(BundleError::UnsupportedEnvelopeVersion(version));
        }
        Err(error) => return Err(BundleError::Store(error)),
    };

    // The identity the restored library will use is the published one, or for
    // a v1-only library the one its first graph command derives from its
    // oldest edit. A manifest that names any other identity cannot be kept by
    // the restored store, so refuse it. A manifest with no identity is an
    // older export of a v1-only library, which still derives the same one.
    let own = history.library_or_derived();
    let manifest_disagrees = match manifest.library_id {
        Some(named) => Some(named) != own,
        None => history.library.is_some(),
    };
    if manifest_disagrees {
        return Err(BundleError::LibraryIdMismatch {
            expected: manifest.library_id,
            found: own,
        });
    }

    let (stream_legacy, stream_commands) = extract_records_by_id(&records)?;
    if stream_legacy != history.legacy || stream_commands != history.commands {
        return Err(BundleError::BadInventory(
            "Interchange record stream does not match authoritative checkpoint history".into(),
        ));
    }

    let frontier = CausalFrontier::from_history(&history, checkpoint.pending.is_some());
    if frontier != manifest.frontier {
        return Err(BundleError::BadInventory(
            "Manifest causal frontier does not match authoritative checkpoint".into(),
        ));
    }

    // Every attachment the history requires must appear in the inventory. A
    // required hash the inventory leaves out is treated as missing, so strict
    // restore refuses it instead of activating a library with no record of
    // the blob.
    let listed: BTreeSet<&str> = manifest
        .attachments
        .entries
        .iter()
        .map(|entry| entry.sha256.as_str())
        .collect();
    let omitted: Vec<MissingBlob> = enumerate_required_blobs(&history)?
        .into_iter()
        .filter(|requirement| !listed.contains(requirement.sha256.as_str()))
        .map(|requirement| MissingBlob {
            sha256: requirement.sha256,
            expected_size: requirement.expected_size,
            name: requirement.name,
            references: requirement.references,
        })
        .collect();
    missing_blobs.extend(omitted);

    let mut unsupported_payloads: Vec<(Domain, u32)> = Vec::new();
    for change in history
        .commands
        .values()
        .flat_map(|command| &command.changes)
    {
        let pair = (change.domain, change.version);
        if change.version != supported_payload_version(change.domain)
            && !unsupported_payloads.contains(&pair)
        {
            unsupported_payloads.push(pair);
        }
    }

    let (conflicts, unresolved_references) =
        inspect_history(&history, &missing_blobs, &unsupported_payloads)?;

    Ok((
        InspectionReport {
            library_id: own,
            manifest,
            frontier,
            unknown_records,
            missing_blobs,
            present_blobs,
            conflicts,
            unresolved_references,
            unsupported_payloads,
        },
        checkpoint,
        history
            .legacy
            .keys()
            .map(|id| id.device)
            .chain(history.commands.keys().map(|id| id.device))
            .collect(),
    ))
}

/// Open each member relative to the directory already held. A replaced
/// intermediate folder must never redirect inspection or restore.
fn open_member(bundle_dir: &Path, relative: &str) -> Result<File, BundleError> {
    verify_relative_bundle_path(bundle_dir, relative)?;
    let mut parts = Path::new(relative).components().peekable();
    #[cfg(target_os = "linux")]
    let mut dir = {
        use std::os::unix::fs::OpenOptionsExt;
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_PATH | libc::O_NOFOLLOW)
            .open(bundle_dir)?
    };
    #[cfg(not(target_os = "linux"))]
    let mut path = bundle_dir.to_path_buf();
    while let Some(part) = parts.next() {
        let std::path::Component::Normal(name) = part else {
            return Err(BundleError::BadInventory(format!(
                "Invalid bundle member {relative}"
            )));
        };
        let last = parts.peek().is_none();
        #[cfg(target_os = "linux")]
        let file = {
            use std::os::fd::AsRawFd;
            use std::os::unix::fs::OpenOptionsExt;
            let path = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd())).join(name);
            let flags = if last {
                libc::O_NONBLOCK
            } else {
                libc::O_DIRECTORY | libc::O_PATH
            };
            OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | flags)
                .open(path)
                .map_err(|e| {
                    BundleError::BadInventory(format!("Cannot open bundle member {relative}: {e}"))
                })?
        };
        #[cfg(not(target_os = "linux"))]
        let file = {
            path.push(name);
            if path.symlink_metadata()?.is_symlink() {
                return Err(BundleError::BadInventory(format!(
                    "Linked bundle member {relative}"
                )));
            }
            if !last {
                continue;
            }
            File::open(&path)?
        };
        if last {
            if file.metadata()?.is_file() {
                return Ok(file);
            }
            break;
        }
        #[cfg(target_os = "linux")]
        {
            dir = file;
        }
    }
    Err(BundleError::BadInventory(format!(
        "Expected a regular file at {relative}"
    )))
}

fn read_and_verify_digest(bundle_dir: &Path, digest: &FileDigest) -> Result<Vec<u8>, BundleError> {
    if !is_valid_sha256_hex(&digest.sha256) {
        return Err(BundleError::BadInventory(format!(
            "Invalid SHA-256 digest for '{}'",
            digest.relative_path
        )));
    }
    let mut bytes = Vec::new();
    open_sized(bundle_dir, &digest.relative_path, digest.bytes)?
        .take(digest.bytes.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != digest.bytes {
        return Err(BundleError::BadInventory(format!(
            "Bundle file '{}' size mismatch: expected {}, got {}",
            digest.relative_path,
            digest.bytes,
            bytes.len()
        )));
    }
    let actual = sha256_hex(&bytes);
    if actual != digest.sha256 {
        return Err(BundleError::ChecksumMismatch {
            path: digest.relative_path.clone(),
            expected: digest.sha256.clone(),
            actual,
        });
    }
    Ok(bytes)
}

fn read_and_verify_records(
    bundle_dir: &Path,
    digest: &FileDigest,
) -> Result<(Vec<BundleRecord>, Vec<UnknownRecordSummary>), BundleError> {
    if !is_valid_sha256_hex(&digest.sha256) {
        return Err(BundleError::BadInventory(
            "Invalid SHA-256 digest for record stream".into(),
        ));
    }
    let file = open_sized(bundle_dir, &digest.relative_path, digest.bytes)?;
    let mut reader = BufReader::new(file.take(digest.bytes.saturating_add(1)));
    let mut hasher = Sha256::new();
    let mut actual_bytes = 0u64;
    let mut records = Vec::new();
    let mut unknown = Vec::new();

    let mut line = String::new();
    for index in 0usize.. {
        line.clear();
        let read = reader.read_line(&mut line)?;
        if read == 0 {
            break;
        }
        actual_bytes += read as u64;
        hasher.update(line.as_bytes());
        if line.trim().is_empty() {
            continue;
        }
        let parsed: StreamLine = serde_json::from_str(&line).map_err(|error| {
            BundleError::BadInventory(format!(
                "Invalid JSON at record stream line {}: {error}",
                index + 1
            ))
        })?;
        let record = BundleRecord::from_stream_line(parsed).map_err(|error| {
            BundleError::BadInventory(format!(
                "Invalid record at record stream line {}: {error}",
                index + 1
            ))
        })?;
        if let BundleRecord::Unknown {
            record_version,
            ref kind,
            ..
        } = record
        {
            unknown.push(UnknownRecordSummary {
                line_number: index + 1,
                record_version,
                kind: kind.clone(),
            });
        }
        records.push(record);
    }

    #[cfg(test)]
    REPLACE_RECORDS.with(|swap| {
        if swap.replace(false) {
            fs::write(bundle_dir.join(&digest.relative_path), b"changed").unwrap();
        }
    });
    let actual_hash = format!("{:x}", hasher.finalize());
    if actual_bytes != digest.bytes {
        return Err(BundleError::BadInventory(format!(
            "Record stream '{}' size mismatch: expected {}, got {}",
            digest.relative_path, digest.bytes, actual_bytes
        )));
    }
    if actual_hash != digest.sha256 {
        return Err(BundleError::ChecksumMismatch {
            path: digest.relative_path.clone(),
            expected: digest.sha256.clone(),
            actual: actual_hash,
        });
    }

    if let Some(expected_count) = digest.record_count
        && records.len() != expected_count
    {
        return Err(BundleError::BadInventory(format!(
            "Record stream count mismatch: expected {expected_count}, got {}",
            records.len()
        )));
    }

    Ok((records, unknown))
}

fn inspect_history(
    history: &History,
    missing_blobs: &[MissingBlob],
    unsupported: &[(Domain, u32)],
) -> Result<(ConflictSummary, UnresolvedSummary), BundleError> {
    let snapshot = history.v1_snapshot()?;
    let lift = snapshot.lift_legacy();

    let conflicted_text_tokens = lift
        .items
        .values()
        .flat_map(|item| &item.tokens)
        .filter(|token| token.alternatives.len() > 1)
        .count();

    let conflicted_edges = lift
        .edges
        .values()
        .filter(|record| record.has_conflicts())
        .count();

    let conflicted_fields = lift
        .entries
        .values()
        .filter(|entry| entry.versions.len() > 1)
        .count();

    let conflicted_queries = lift
        .queries
        .values()
        .filter(|versions| versions.len() > 1)
        .count();

    let dangling_edges = lift
        .edges
        .values()
        .filter(|record| record.is_live())
        .filter(|record| {
            let target = record.edge.to;
            !lift
                .items
                .get(&target)
                .is_some_and(|item| item.lifecycle == Lifecycle::Live)
        })
        .count();

    let mut conflicts = ConflictSummary {
        conflicted_text_tokens,
        conflicted_edges,
        conflicted_fields,
        conflicted_queries,
        legacy_pending: history.legacy_pending.len(),
        graph_pending: history.graph_pending.len(),
    };

    let mut unresolved_references = UnresolvedSummary {
        dangling_edges,
        missing_blob_hashes: missing_blobs
            .iter()
            .map(|blob| blob.sha256.clone())
            .collect(),
    };

    // Unknown versions remain inspectable, but supported payloads must
    // actually replay before the bundle can be offered for activation.
    let supported = |domain| !unsupported.iter().any(|(d, _)| *d == domain);
    if supported(Domain::Items) {
        use crate::graph::items::{ItemGraph, ItemStatus};
        let items = ItemGraph::replay(history)
            .map_err(|err| BundleError::BadInventory(format!("Invalid Outline history: {err}")))?;
        conflicts.conflicted_text_tokens = items
            .items()
            .values()
            .flat_map(|item| &item.tokens)
            .filter(|token| token.alternatives.len() > 1)
            .count();
        if supported(Domain::Edges) {
            let edges = crate::graph::edges::EdgeState::replay_history(history)
                .map_err(|err| BundleError::BadInventory(format!("Invalid link history: {err}")))?;
            conflicts.conflicted_edges = edges.conflicted_edges().len();
            unresolved_references.dangling_edges = edges
                .edges()
                .values()
                .filter(|record| record.is_live())
                .filter(|record| {
                    [record.edge.from, record.edge.to].iter().any(|&id| {
                        // A joined note lives on under the note it was joined to.
                        let id = items.resolve_alias(id);
                        !matches!(items.status(id), ItemStatus::Live | ItemStatus::Unfiled)
                    })
                })
                .count();
        }
    }
    if supported(Domain::Fields) {
        use crate::graph::fields::{FieldCommand, FieldStore};
        let mut fields = FieldStore::from_legacy_lift(&lift);
        let mut ids: BTreeSet<_> = lift.entries.keys().copied().collect();
        for (&id, command) in &history.commands {
            if history.graph_pending.contains(&id) {
                continue;
            }
            for subchange in command
                .changes
                .iter()
                .filter(|change| change.domain == Domain::Fields)
            {
                let change = FieldCommand::decode(subchange).map_err(|err| {
                    BundleError::BadInventory(format!("Invalid field history: {err}"))
                })?;
                if let FieldCommand::SetEntry { id, .. } = &change {
                    ids.insert(*id);
                }
                fields.apply_command(crate::graph::OperationId::Graph(id), &change);
            }
        }
        conflicts.conflicted_fields = ids
            .into_iter()
            .filter_map(|id| fields.entry(id))
            .filter(|entry| entry.versions.len() > 1)
            .count();
    }
    Ok((conflicts, unresolved_references))
}

#[cfg(test)]
thread_local! {static REPLACE_RECORDS: std::cell::Cell<bool> = const {std::cell::Cell::new(false)};}

#[cfg(test)]
#[cfg(all(target_os = "linux", feature = "runtime"))]
mod tests {
    use super::*;
    use crate::bounded_store::PagedBrain;
    use crate::graph::bundle::{
        ExportOptions, export_library_dir, export_replica, plan_isolated_restore,
    };
    use crate::graph::publication::{Command, Subchange};
    use crate::model::Place;
    use std::os::unix::fs::{MetadataExt, symlink};

    fn bundle(dir: &Path) -> PathBuf {
        let bundle = dir.join("bundle");
        let replica = PagedLoroStore::new(11).unwrap();
        export_replica(&replica, &bundle, &ExportOptions::default()).unwrap();
        bundle
    }

    #[test]
    fn a_bundle_made_to_fill_memory_is_refused_before_it_is_read() {
        const GIB: u64 = 1024 * 1024 * 1024;
        assert!(check_memory(GIB, Some(4 * GIB)).is_ok());
        assert!(check_memory(2 * GIB, Some(4 * GIB)).is_err());
        assert!(check_memory(u64::MAX, Some(4 * GIB)).is_err());
        assert!(check_memory(GIB, None).is_ok());
        assert!(available_memory().unwrap() > 0);

        // One that says truthfully that it is enormous.
        let dir = tempfile::tempdir().unwrap();
        let huge = bundle(dir.path());
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(huge.join(MANIFEST_FILE)).unwrap()).unwrap();
        manifest["authority"]["snapshot"]["bytes"] = available_memory().unwrap().into();
        let manifest = serde_json::to_vec_pretty(&manifest).unwrap();
        fs::write(huge.join(MANIFEST_FILE), &manifest).unwrap();
        fs::write(
            huge.join(MANIFEST_HASH_FILE),
            format!("{}\n", sha256_hex(&manifest)),
        )
        .unwrap();
        let error = validate_bundle(&huge).err().unwrap().to_string();
        assert!(error.contains("free memory"), "{error}");

        // Sparse files a thousand times the size of any laptop's memory.
        for relative in [
            MANIFEST_FILE.to_owned(),
            MANIFEST_HASH_FILE.to_owned(),
            crate::graph::bundle::format::RECORDS_FILE.to_owned(),
            "snapshot".into(),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let bundle = bundle(dir.path());
            let relative = if relative == "snapshot" {
                validate_bundle(&bundle)
                    .unwrap()
                    .manifest
                    .authority
                    .snapshot
                    .relative_path
            } else {
                relative
            };
            let file = OpenOptions::new()
                .append(true)
                .open(bundle.join(&relative))
                .unwrap();
            file.set_len(4096 * GIB).unwrap();
            let start = std::time::Instant::now();
            assert!(validate_bundle(&bundle).is_err(), "{relative}");
            assert!(start.elapsed().as_secs() < 5, "{relative} was read");
        }
    }

    #[test]
    fn rc36_cr250_091_bundle_components_must_not_be_links() {
        for relative in [
            COMPLETE_MARKER,
            MANIFEST_FILE,
            MANIFEST_HASH_FILE,
            crate::graph::bundle::format::AUTHORITY_DIR,
            crate::graph::bundle::format::RECORDS_FILE,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let bundle = bundle(dir.path());
            let path = bundle.join(relative);
            let outside = dir.path().join("outside");
            fs::rename(&path, &outside).unwrap();
            symlink(outside, path).unwrap();
            assert!(validate_bundle(&bundle).is_err(), "{relative}");
        }
    }

    #[test]
    fn rc36_cr250_064_and_092_failed_activation_preserves_empty_directory() {
        for fail_sync in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let source = bundle(dir.path());
            let target = dir.path().join("dest");
            fs::create_dir(&target).unwrap();
            let inode = target.metadata().unwrap().ino();
            let result = restore_with_io(
                &source,
                &target,
                &RestoreOptions::default(),
                |_| {
                    if fail_sync {
                        Err(io::Error::other("staging sync failed"))
                    } else {
                        Ok(())
                    }
                },
                |_, _| Err(io::Error::other("rename failed")),
            );
            assert!(result.is_err());
            assert_eq!(target.metadata().unwrap().ino(), inode);
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        }
    }

    #[test]
    fn rc36_cr250_093_durability_failure_identifies_activated_copy() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("dest");
        let source = bundle(dir.path());
        let err = restore_with_io(
            &source,
            &target,
            &RestoreOptions::default(),
            |path| {
                if path == dir.path() {
                    Err(io::Error::other("parent sync failed"))
                } else {
                    Ok(())
                }
            },
            |a, b| fs::rename(a, b),
        )
        .unwrap_err()
        .to_string();
        assert!(target.join("device-id").is_file());
        assert!(
            err.contains("activated") && err.contains(&target.display().to_string()),
            "{err}"
        );
    }

    #[test]
    fn rc36_cr250_094_digest_and_parse_share_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let source = bundle(dir.path());
        REPLACE_RECORDS.with(|swap| swap.set(true));
        validate_bundle(&source).unwrap();
        assert!(!REPLACE_RECORDS.with(|swap| swap.get()));
        assert!(validate_bundle(&source).is_err());
    }

    #[test]
    fn rc36_cr250_095_graph_edge_to_deleted_note_is_dangling() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path().join("library");
        let mut brain = PagedBrain::open_library(&library, &dir.path().join("cache")).unwrap();
        let first = brain.create_note_with_text(Place::default(), "A").unwrap();
        let second = brain.create_note_with_text(Place::default(), "B").unwrap();
        brain.add_link(first, second).unwrap();
        brain.delete_everywhere(second).unwrap();
        let dest = dir.path().join("bundle");
        export_library_dir(&library, &dest, &ExportOptions::default()).unwrap();
        assert_eq!(
            validate_bundle(&dest)
                .unwrap()
                .unresolved_references
                .dangling_edges,
            1
        );
    }

    #[test]
    fn rc36_maj_b_013_opaque_items_prevents_activation() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path().join("library");
        fs::create_dir(&library).unwrap();
        let mut disk = Journal::<PagedLoroStore>::open(&library.join("store"), 11).unwrap();
        let (id, dependencies) = disk.graph_history().unwrap().next_graph(11).unwrap();
        let bad = Command {
            version: ENVELOPE_VERSION,
            library: LibraryId(123),
            id,
            dependencies,
            legacy: vec![],
            changes: vec![Subchange::encode(Domain::Items, 1, &"opaque").unwrap()],
        };
        disk.append_graph(&bad, &[]).unwrap();
        drop(disk);
        let dest = dir.path().join("bundle");
        export_library_dir(&library, &dest, &ExportOptions::default()).unwrap();
        let options = RestoreOptions::default();
        assert!(plan_isolated_restore(&dest, &options).is_err());
        let target = dir.path().join("dest");
        assert!(restore_bundle_isolated(&dest, &target, &options).is_err());
        assert!(!target.exists());
    }
}
