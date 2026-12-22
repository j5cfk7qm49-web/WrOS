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
    FileDigest, MANIFEST_FILE, MANIFEST_HASH_FILE, ManifestHeader, MissingBlob,
    RECORD_STREAM_VERSION, StreamLine, UnknownRecordSummary, extract_records_by_id,
    generate_fresh_device_id, hash_file, is_valid_sha256_hex, sha256_hex, staging_dir_for,
    verify_relative_bundle_path,
};
use crate::graph::projection::rebuild::supported_payload_version;
use crate::graph::publication::{Domain, ENVELOPE_VERSION, GraphError, History};
use crate::graph::{LibraryId, Lifecycle};
use crate::loro_store::PagedLoroStore;
use crate::replica::{Checkpoint, Engine, Replica, StoreError};
use crate::storage::{Journal, sync_directory};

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
    fs::create_dir_all(&staging)?;

    let staged_result =
        stage_restored_library(bundle_dir, &staging, &inspection, &checkpoint, device_id);

    match staged_result {
        Ok(()) => {
            sync_directory(&staging)?;
            if pre_existing_empty_dir {
                fs::remove_dir(destination)?;
            }
            if let Err(error) = fs::rename(&staging, destination) {
                let _ = fs::remove_dir_all(&staging);
                return Err(BundleError::Io(error));
            }
            if !parent.as_os_str().is_empty() {
                sync_directory(parent)?;
            }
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
        Err(error) => {
            let _ = fs::remove_dir_all(&staging);
            Err(error)
        }
    }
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
            let source = verify_relative_bundle_path(bundle_dir, relative_path)?;
            let target = files_dir.join(&entry.sha256);
            copy_verified_blob(&source, &target, &entry.sha256, entry.expected_size)?;
        }
    }
    sync_directory(&files_dir)?;
    Ok(())
}

fn copy_verified_blob(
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
            path: source_path.display().to_string(),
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

    let complete_marker = bundle_dir.join(COMPLETE_MARKER);
    let manifest_path = bundle_dir.join(MANIFEST_FILE);
    let manifest_hash_path = bundle_dir.join(MANIFEST_HASH_FILE);

    if !complete_marker.is_file() || !manifest_path.is_file() || !manifest_hash_path.is_file() {
        return Err(BundleError::InterruptedExport(bundle_dir.to_owned()));
    }

    let expected_manifest_hash = fs::read_to_string(&manifest_hash_path)?.trim().to_owned();
    if !is_valid_sha256_hex(&expected_manifest_hash) {
        return Err(BundleError::BadInventory(
            "Invalid SHA-256 digest in manifest.sha256".into(),
        ));
    }

    let manifest_bytes = fs::read(&manifest_path)?;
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
                let blob_path = verify_relative_bundle_path(bundle_dir, relative_path)?;
                let meta = blob_path.symlink_metadata().map_err(|_| {
                    BundleError::BadInventory(format!(
                        "Attachment blob '{}' declared as included is missing at '{}'",
                        entry.sha256, relative_path
                    ))
                })?;
                if !meta.is_file() {
                    return Err(BundleError::BadInventory(format!(
                        "Attachment blob '{}' is not a regular file",
                        relative_path
                    )));
                }
                let (actual_hash, actual_size) = hash_file(&blob_path)?;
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

    let (conflicts, unresolved_references) = inspect_history(&history, &missing_blobs)?;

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

fn read_and_verify_digest(bundle_dir: &Path, digest: &FileDigest) -> Result<Vec<u8>, BundleError> {
    if !is_valid_sha256_hex(&digest.sha256) {
        return Err(BundleError::BadInventory(format!(
            "Invalid SHA-256 digest for '{}'",
            digest.relative_path
        )));
    }
    let path = verify_relative_bundle_path(bundle_dir, &digest.relative_path)?;
    let meta = path.symlink_metadata().map_err(|_| {
        BundleError::BadInventory(format!(
            "Required bundle file '{}' is missing",
            digest.relative_path
        ))
    })?;
    if !meta.is_file() {
        return Err(BundleError::BadInventory(format!(
            "Bundle file '{}' is not a regular file",
            digest.relative_path
        )));
    }
    let bytes = fs::read(&path)?;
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
    let path = verify_relative_bundle_path(bundle_dir, &digest.relative_path)?;
    let meta = path.symlink_metadata().map_err(|_| {
        BundleError::BadInventory(format!(
            "Required record stream '{}' is missing",
            digest.relative_path
        ))
    })?;
    if !meta.is_file() {
        return Err(BundleError::BadInventory(format!(
            "Record stream '{}' is not a regular file",
            digest.relative_path
        )));
    }

    let (actual_hash, actual_bytes) = hash_file(&path)?;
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

    let file = File::open(&path)?;
    let reader = BufReader::new(file);
    let mut records = Vec::new();
    let mut unknown = Vec::new();

    for (index, line_result) in reader.lines().enumerate() {
        let line = line_result?;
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

    let conflicts = ConflictSummary {
        conflicted_text_tokens,
        conflicted_edges,
        conflicted_fields,
        conflicted_queries,
        legacy_pending: history.legacy_pending.len(),
        graph_pending: history.graph_pending.len(),
    };

    let unresolved_references = UnresolvedSummary {
        dangling_edges,
        missing_blob_hashes: missing_blobs
            .iter()
            .map(|blob| blob.sha256.clone())
            .collect(),
    };

    Ok((conflicts, unresolved_references))
}
