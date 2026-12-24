//! Versioned WrOS bundle format, manifest types, streaming interchange records,
//! SHA-256 verification helpers, and read-only store loading.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::graph::LibraryId;
use crate::graph::bundle::BundleError;
use crate::graph::bundle::authority::{BlobReference, CausalFrontier, DurableCoverage};
use crate::graph::publication::Command;
use crate::library::MediaKind;
use crate::loro_store::PagedLoroStore;
use crate::model::Edit;
use crate::replica::{Checkpoint, Engine, Replica};

pub const BUNDLE_FORMAT_VERSION: u32 = 1;
pub const RECORD_STREAM_VERSION: u32 = 1;

/// The manifest lists files and checks. Far more than any library needs, far less than memory. An
/// export past it fails, so that every bundle WrOS writes is one it can read.
pub(crate) const MAX_MANIFEST_BYTES: u64 = 64 * 1024 * 1024;
pub const MANIFEST_FILE: &str = "manifest.json";
pub const MANIFEST_HASH_FILE: &str = "manifest.sha256";
pub const COMPLETE_MARKER: &str = "COMPLETE";
pub const RECORDS_FILE: &str = "records.ndjson";
pub const AUTHORITY_DIR: &str = "authority";
pub const CHECKPOINT_SNAPSHOT_REL: &str = "authority/checkpoint.snapshot";
pub const CHECKPOINT_PENDING_REL: &str = "authority/checkpoint.pending";
pub const BLOBS_DIR: &str = "blobs";

const CHECKSUM_LEN: usize = 32;
const STORE_MANIFEST_SCHEMA: u32 = 1;

/// Categories explicitly excluded from WrOS bundles so callers and auditors
/// can verify what stays device-local.
pub const EXCLUDED_CATEGORIES: &[&str] = &[
    "sqlite_views",
    "readable_copy",
    "ui_settings",
    "credentials_and_keys",
    "local_reader_positions",
    "device_identity",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileDigest {
    pub relative_path: String,
    pub sha256: String,
    pub bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_count: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthorityInventory {
    pub engine: Engine,
    pub snapshot: FileDigest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<FileDigest>,
    pub coverage: DurableCoverage,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AttachmentStatus {
    Included { relative_path: String },
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttachmentEntry {
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<MediaKind>,
    pub references: Vec<BlobReference>,
    pub availability: AttachmentStatus,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttachmentInventory {
    pub entries: Vec<AttachmentEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingBlob {
    pub sha256: String,
    pub expected_size: Option<u64>,
    pub name: Option<String>,
    pub references: Vec<BlobReference>,
}

/// Top-level versioned inventory for a WrOS bundle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleManifest {
    pub format_version: u32,
    pub record_stream_version: u32,
    pub envelope_version: u32,
    pub complete: bool,
    pub library_id: Option<LibraryId>,
    /// Recorded for provenance only. Isolated restore must always allocate a
    /// fresh device ID distinct from this value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exported_from_device: Option<u64>,
    pub frontier: CausalFrontier,
    pub authority: AuthorityInventory,
    pub records: FileDigest,
    pub attachments: AttachmentInventory,
    pub excluded_categories: Vec<String>,
}

/// Minimal header decoded first so unsupported bundle versions are reported
/// cleanly before strict schema deserialization.
#[derive(Deserialize)]
pub(crate) struct ManifestHeader {
    pub format_version: u32,
    #[serde(default)]
    pub record_stream_version: Option<u32>,
    #[serde(default)]
    pub envelope_version: Option<u32>,
}

/// One streamed line in `records.ndjson`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamLine {
    pub record_version: u32,
    pub kind: String,
    pub payload: serde_json::Value,
}

/// Decoded versioned WrOS interchange record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BundleRecord {
    LegacyEdit(Box<Edit>),
    GraphCommand(Box<Command>),
    Unknown {
        record_version: u32,
        kind: String,
        payload: serde_json::Value,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownRecordSummary {
    pub line_number: usize,
    pub record_version: u32,
    pub kind: String,
}

impl BundleRecord {
    pub fn to_stream_line(&self) -> Result<StreamLine, BundleError> {
        match self {
            Self::LegacyEdit(edit) => Ok(StreamLine {
                record_version: RECORD_STREAM_VERSION,
                kind: "legacy_edit".into(),
                payload: serde_json::to_value(edit)?,
            }),
            Self::GraphCommand(command) => Ok(StreamLine {
                record_version: RECORD_STREAM_VERSION,
                kind: "graph_command".into(),
                payload: serde_json::to_value(command)?,
            }),
            Self::Unknown {
                record_version,
                kind,
                payload,
            } => Ok(StreamLine {
                record_version: *record_version,
                kind: kind.clone(),
                payload: payload.clone(),
            }),
        }
    }

    pub fn from_stream_line(line: StreamLine) -> Result<Self, BundleError> {
        if line.record_version != RECORD_STREAM_VERSION {
            return Ok(Self::Unknown {
                record_version: line.record_version,
                kind: line.kind,
                payload: line.payload,
            });
        }
        match line.kind.as_str() {
            "legacy_edit" => Ok(Self::LegacyEdit(Box::new(serde_json::from_value(
                line.payload,
            )?))),
            "graph_command" => Ok(Self::GraphCommand(Box::new(serde_json::from_value(
                line.payload,
            )?))),
            _ => Ok(Self::Unknown {
                record_version: line.record_version,
                kind: line.kind,
                payload: line.payload,
            }),
        }
    }
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) fn hash_file(path: &Path) -> io::Result<(String, u64)> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
        total += count as u64;
    }
    Ok((format!("{:x}", hasher.finalize()), total))
}

pub(crate) fn is_valid_sha256_hex(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

pub(crate) fn verify_relative_bundle_path(
    bundle_dir: &Path,
    relative: &str,
) -> Result<PathBuf, BundleError> {
    let rel = Path::new(relative);
    if rel.is_absolute()
        || rel.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return Err(BundleError::BadInventory(format!(
            "Unsafe relative path in bundle inventory: {relative}"
        )));
    }
    Ok(bundle_dir.join(rel))
}

/// Read-only snapshot of a durable `Journal<PagedLoroStore>` directory on disk.
/// Never takes the writer lock and never writes or quarantines files in the
/// live library.
pub(crate) struct ReadOnlyStore {
    pub replica: PagedLoroStore,
    pub generation: Option<u64>,
    pub covered_through: u64,
    pub journal_tail: u64,
    pub checkpoint_has_pending: bool,
}

#[derive(Deserialize)]
struct StoreSlot {
    generation: u64,
    covered_through: u64,
    has_pending: bool,
}

#[derive(Deserialize)]
struct StoreManifest {
    schema: u32,
    #[serde(default)]
    engine: Engine,
    active: StoreSlot,
    previous: Option<StoreSlot>,
}

pub(crate) fn load_store_readonly(store_root: &Path) -> Result<ReadOnlyStore, BundleError> {
    if !store_root.is_dir() {
        return Err(BundleError::Io(io::Error::new(
            io::ErrorKind::NotFound,
            format!("Brain store directory not found: {}", store_root.display()),
        )));
    }
    load_store_readonly_observed(store_root, || {})
}

/// [`load_store_readonly`], with `after_unguarded_read` run after a read made
/// without the publication lock, so tests can start a writer in that window.
fn load_store_readonly_observed(
    store_root: &Path,
    mut after_unguarded_read: impl FnMut(),
) -> Result<ReadOnlyStore, BundleError> {
    // Hold the writer's publication lock in shared mode for the whole read so
    // CURRENT, the checkpoint slot and the journal tail come from one
    // committed generation, never from the middle of a save or compaction.
    // Shared mode never blocks other readers and never takes writer.lock.
    //
    // A store restored from a backup has no publish.lock until a writer opens
    // it, and a read-only path never creates the file. A writer always creates
    // publish.lock before it saves anything, and nothing removes it while the
    // store is live. So a read made without the lock is kept only if the file
    // is still missing afterwards; otherwise a writer started during the read,
    // and the store is read again under the lock that writer now uses.
    loop {
        let publication = lock_publication_shared(store_root)?;
        let guarded = publication.0.is_some();
        let loaded = load_store_unlocked(store_root);
        if guarded {
            return loaded;
        }
        after_unguarded_read();
        if !store_root.join("publish.lock").exists() {
            return loaded;
        }
    }
}

fn load_store_unlocked(store_root: &Path) -> Result<ReadOnlyStore, BundleError> {
    // Use an ephemeral peer ID for read-only inspection so we never collide
    // with or reuse the live device's identity.
    let ephemeral_device = loro::LoroDoc::new().peer_id();
    let manifest = read_store_manifest(store_root)?;
    if let Some(ref manifest) = manifest
        && manifest.engine != Engine::LoroPaged
    {
        return Err(BundleError::UnsupportedEngine(
            manifest.engine.as_str().to_owned(),
        ));
    }

    let (mut replica, selected) = match manifest {
        None => (PagedLoroStore::new(ephemeral_device)?, None),
        Some(ref manifest) => match open_store_slot(store_root, &manifest.active, ephemeral_device)
        {
            Ok(store) => (store, Some(&manifest.active)),
            Err(error) => {
                let Some(ref previous) = manifest.previous else {
                    return Err(error);
                };
                let store = open_store_slot(store_root, previous, ephemeral_device)?;
                (store, Some(previous))
            }
        },
    };

    let covered_through = selected.map_or(0, |slot| slot.covered_through);
    let mut journal_tail = manifest
        .as_ref()
        .map_or(0, |manifest| manifest.active.covered_through);
    if manifest.is_none() {
        crate::storage::require_no_checkpoint(store_root)?;
    }
    crate::storage::require_replay(store_root, covered_through, journal_tail)?;
    let journal_dir = store_root.join("journal");
    if journal_dir.is_dir() {
        for (number, path) in numbered_updates(&journal_dir)? {
            journal_tail = journal_tail.max(number);
            if number <= covered_through {
                continue;
            }
            let bytes = read_checked_store_file(&path)?;
            replica.import(&bytes)?;
        }
    }

    Ok(ReadOnlyStore {
        replica,
        generation: selected.map(|slot| slot.generation),
        covered_through,
        journal_tail,
        checkpoint_has_pending: selected.is_some_and(|slot| slot.has_pending),
    })
}

/// Shared hold on a Brain store's `publish.lock`, released on drop.
struct SharedPublication(Option<File>);

impl Drop for SharedPublication {
    fn drop(&mut self) {
        if let Some(file) = &self.0 {
            let _ = file.unlock();
        }
    }
}

fn lock_publication_shared(store_root: &Path) -> Result<SharedPublication, BundleError> {
    // A store that has never been opened by a writer has no publish.lock and
    // no publisher to wait for. Never create the file from a read-only path.
    let file = match File::open(store_root.join("publish.lock")) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(SharedPublication(None));
        }
        Err(error) => return Err(error.into()),
    };
    file.lock_shared()?;
    Ok(SharedPublication(Some(file)))
}

fn read_store_manifest(root: &Path) -> Result<Option<StoreManifest>, BundleError> {
    let path = root.join("CURRENT");
    let bytes = match read_checked_store_file(&path) {
        Ok(bytes) => bytes,
        Err(BundleError::Io(error)) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let manifest: StoreManifest = serde_json::from_slice(&bytes)?;
    if manifest.schema != STORE_MANIFEST_SCHEMA || manifest.active.generation == 0 {
        return Err(BundleError::BadInventory(
            "Invalid Brain store CURRENT manifest".into(),
        ));
    }
    Ok(Some(manifest))
}

fn open_store_slot(
    root: &Path,
    slot: &StoreSlot,
    device: u64,
) -> Result<PagedLoroStore, BundleError> {
    let snapshot = read_checked_store_file(
        &root.join(format!("checkpoint-{:020}.snapshot", slot.generation)),
    )?;
    let pending = slot
        .has_pending
        .then(|| {
            read_checked_store_file(
                &root.join(format!("checkpoint-{:020}.pending", slot.generation)),
            )
        })
        .transpose()?;
    Ok(PagedLoroStore::restore(
        device,
        &Checkpoint { snapshot, pending },
    )?)
}

fn read_checked_store_file(path: &Path) -> Result<Vec<u8>, BundleError> {
    let mut file = File::open(path)?;
    let mut expected = [0u8; CHECKSUM_LEN];
    file.read_exact(&mut expected).map_err(|error| {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            BundleError::BadInventory(format!(
                "Truncated checked Brain store file: {}",
                path.display()
            ))
        } else {
            BundleError::Io(error)
        }
    })?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let actual: [u8; CHECKSUM_LEN] = Sha256::digest(&bytes).into();
    if actual != expected {
        return Err(BundleError::ChecksumMismatch {
            path: path.display().to_string(),
            expected: hex_bytes(&expected),
            actual: hex_bytes(&actual),
        });
    }
    Ok(bytes)
}

fn numbered_updates(journal_dir: &Path) -> io::Result<Vec<(u64, PathBuf)>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(journal_dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some(digits) = name.to_str().and_then(|name| name.strip_suffix(".update")) else {
            continue;
        };
        if digits.len() == 20
            && digits.bytes().all(|byte| byte.is_ascii_digit())
            && let Ok(number) = digits.parse::<u64>()
        {
            files.push((number, entry.path()));
        }
    }
    files.sort_unstable_by_key(|(number, _)| *number);
    Ok(files)
}

pub(crate) fn hex_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub(crate) fn read_optional_device_id(library_root: &Path) -> Result<Option<u64>, BundleError> {
    let path = library_root.join("device-id");
    match fs::read_to_string(&path) {
        Ok(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            let parsed = trimmed.parse::<u64>().map_err(|_| {
                BundleError::BadInventory(format!("Invalid device-id file at {}", path.display()))
            })?;
            Ok(Some(parsed))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(BundleError::Io(error)),
    }
}

pub(crate) fn generate_fresh_device_id(avoid: Option<u64>) -> u64 {
    loop {
        let candidate = loro::LoroDoc::new().peer_id();
        if candidate != 0 && Some(candidate) != avoid {
            return candidate;
        }
    }
}

pub(crate) fn staging_dir_for(destination: &Path, tag: &str) -> Result<PathBuf, BundleError> {
    let parent = destination.parent().ok_or_else(|| {
        BundleError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Destination path has no parent directory",
        ))
    })?;
    let name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| {
            BundleError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Destination path has an invalid filename",
            ))
        })?;
    let nonce = loro::LoroDoc::new().peer_id();
    let pid = std::process::id();
    Ok(parent.join(format!(".{name}.{tag}-{pid}-{nonce:016x}")))
}

pub(crate) type ExtractedRecords = (
    BTreeMap<crate::model::OpId, Edit>,
    BTreeMap<crate::graph::GraphOpId, Command>,
);

pub(crate) fn extract_records_by_id(
    records: &[BundleRecord],
) -> Result<ExtractedRecords, BundleError> {
    let mut legacy = BTreeMap::new();
    let mut commands = BTreeMap::new();
    for record in records {
        match record {
            BundleRecord::LegacyEdit(edit) => {
                if let Some(previous) = legacy.insert(edit.id, (**edit).clone())
                    && previous != **edit
                {
                    return Err(BundleError::BadInventory(format!(
                        "Duplicate conflicting legacy edit {:?} in record stream",
                        edit.id
                    )));
                }
            }
            BundleRecord::GraphCommand(command) => {
                if let Some(previous) = commands.insert(command.id, (**command).clone())
                    && previous != **command
                {
                    return Err(BundleError::BadInventory(format!(
                        "Duplicate conflicting graph command {:?} in record stream",
                        command.id
                    )));
                }
            }
            BundleRecord::Unknown { .. } => {}
        }
    }
    Ok((legacy, commands))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::bundle::pin_replica;
    use crate::model::{Change, Edit, Place};
    use crate::storage::Journal;

    const DEVICE: u64 = 7_401;

    fn save_note(store_root: &Path, text: &str) {
        let mut store = Journal::<PagedLoroStore>::open(store_root, DEVICE).unwrap();
        let history = store.graph_history().unwrap();
        let (id, dependencies) = history.next_legacy(DEVICE).unwrap();
        store
            .append(Edit {
                id,
                dependencies,
                change: Change::CreateWithText {
                    place: Place::default(),
                    text: text.to_owned(),
                    tag: None,
                },
            })
            .unwrap();
    }

    #[test]
    fn rc36_maj_b_004_export_rejects_unproven_history() {
        let dir = tempfile::tempdir().unwrap();
        use crate::graph::bundle::export_store_dir;
        let dir_root = dir.path().join("store");
        let root = dir_root.as_path();
        let target = dir.path().join("bundle");
        save_note(root, "first");
        export_store_dir(root, &dir.path().join("first"), &Default::default()).unwrap();
        Journal::<PagedLoroStore>::open(root, DEVICE)
            .unwrap()
            .checkpoint()
            .unwrap();
        save_note(root, "second");
        Journal::<PagedLoroStore>::open(root, DEVICE)
            .unwrap()
            .checkpoint()
            .unwrap();
        let current = fs::read(root.join("CURRENT")).unwrap();
        fs::remove_file(root.join("CURRENT")).unwrap();
        assert!(export_store_dir(root, &target, &Default::default()).is_err());
        assert!(!target.exists());
        fs::write(root.join("CURRENT"), &current).unwrap();
        fs::write(
            root.join("checkpoint-00000000000000000002.snapshot"),
            b"damaged",
        )
        .unwrap();
        assert!(load_store_readonly(root).is_ok());
        fs::remove_file(root.join("journal/00000000000000000002.update")).unwrap();
        assert!(export_store_dir(root, &target, &Default::default()).is_err());
        assert!(!target.exists());
        assert_eq!(fs::read(root.join("CURRENT")).unwrap(), current);
    }

    /// Finding 4906675915: a store restored from a backup has no publish.lock.
    /// When a writer opens it and saves while a bundle read is under way, the
    /// read must not keep what it saw without the lock.
    #[test]
    fn a_read_without_publish_lock_is_redone_when_a_writer_starts_during_it() {
        let root = tempfile::tempdir().unwrap();
        let store_root = root.path().join("store");
        save_note(&store_root, "Saved before the backup");
        fs::remove_file(store_root.join("publish.lock")).unwrap();

        let mut unguarded_reads = 0;
        let loaded = load_store_readonly_observed(&store_root, || {
            unguarded_reads += 1;
            if unguarded_reads == 1 {
                save_note(&store_root, "Saved during the read");
            }
        })
        .unwrap();

        assert_eq!(unguarded_reads, 1);
        let pinned = pin_replica(&loaded.replica).unwrap();
        assert_eq!(pinned.frontier.legacy_edit_count, 2);
    }

    /// With no writer at all, a store without publish.lock is read once and
    /// the read never creates the file.
    #[test]
    fn a_store_without_publish_lock_and_no_writer_is_read_once_without_creating_it() {
        let root = tempfile::tempdir().unwrap();
        let store_root = root.path().join("store");
        save_note(&store_root, "Saved before the backup");
        fs::remove_file(store_root.join("publish.lock")).unwrap();

        let mut unguarded_reads = 0;
        let loaded = load_store_readonly_observed(&store_root, || unguarded_reads += 1).unwrap();

        assert_eq!(unguarded_reads, 1);
        assert!(!store_root.join("publish.lock").exists());
        let pinned = pin_replica(&loaded.replica).unwrap();
        assert_eq!(pinned.frontier.legacy_edit_count, 1);
    }
}
