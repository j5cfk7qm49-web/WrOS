//! Read-only pinned journal reader and envelope/payload version validator.
//!
//! Reads the authoritative `Journal<PagedLoroStore>` directory without taking
//! `writer.lock` and without mutating Loro or any journal file. Supports
//! bounded incremental loading of update files, bounded scanning of legacy edit
//! pages and graph command envelopes, upfront domain payload version checks,
//! and lossless carrying of unknown graph envelope versions.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use loro::{LoroDoc, LoroValue};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::graph::GraphOpId;
use crate::graph::edges::EDGE_PAYLOAD_VERSION;
use crate::graph::fields::FIELDS_PAYLOAD_VERSION;
use crate::graph::items::PAYLOAD_VERSION as ITEMS_PAYLOAD_VERSION;
use crate::graph::publication::{Command, Domain, ENVELOPE_VERSION, GraphError};
use crate::graph::query::QUERY_VERSION;
use crate::graph::taxonomy::TAXONOMY_PAYLOAD_VERSION;
use crate::model::{Edit, OpId};
use crate::replica::Engine;

const CURRENT: &str = "CURRENT";
const JOURNAL_DIR: &str = "journal";
const CHECKSUM_LEN: usize = 32;
const MANIFEST_SCHEMA: u32 = 1;

const EDITS: &str = "brain-edits-v1";
const EDIT_PAGES: &str = "brain-edit-pages-v1";
const COMMANDS: &str = "brain-graph-commands-v1";

/// Supported payload version for `Domain::Source` (matches v1 capture record
/// contract until a future format bumps it).
pub const SOURCE_PAYLOAD_VERSION: u32 = 1;

/// Returns the supported payload version for a graph domain.
pub const fn supported_payload_version(domain: Domain) -> u32 {
    match domain {
        Domain::Items => ITEMS_PAYLOAD_VERSION,
        Domain::Edges => EDGE_PAYLOAD_VERSION,
        Domain::Taxonomy => TAXONOMY_PAYLOAD_VERSION,
        Domain::Fields => FIELDS_PAYLOAD_VERSION,
        Domain::Query => QUERY_VERSION,
        Domain::Source => SOURCE_PAYLOAD_VERSION,
    }
}

/// An unrecognized graph envelope version carried verbatim from the journal so
/// it is never dropped and can be reported at cache activation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnknownEnvelope {
    /// Content-addressed SHA-256 key inside `brain-graph-commands-v1`.
    pub key: String,
    /// Unrecognized envelope version from the JSON header.
    pub version: u32,
    /// Raw JSON record preserved verbatim.
    pub raw_json: String,
}

/// Identifies a pinned read-only view of the durable journal directory on disk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalPin {
    pub checkpoint_generation: Option<u64>,
    pub covered_through: u64,
    pub journal_tail: u64,
    pub update_count: usize,
    pub used_previous_checkpoint: bool,
}

#[derive(Debug, Clone, Copy, Deserialize)]
struct Slot {
    generation: u64,
    covered_through: u64,
    has_pending: bool,
}

#[derive(Debug, Clone, Copy, Deserialize)]
struct Manifest {
    schema: u32,
    #[serde(default)]
    engine: Engine,
    active: Slot,
    previous: Option<Slot>,
}

/// A read-only pinned snapshot plan of the durable journal directory.
#[derive(Debug)]
pub(crate) struct PinnedJournalPlan {
    pub root: PathBuf,
    pub pin: JournalPin,
    pub engine: Engine,
    /// Whether `CURRENT` named the engine. Without a manifest (a journal
    /// before its first checkpoint) the engine is read from the layout.
    pub engine_from_manifest: bool,
    pub snapshot_bytes: Option<Vec<u8>>,
    pub pending_bytes: Option<Vec<u8>>,
    pub update_files: Vec<HeldUpdate>,
}

/// A journal update file opened when it was pinned. The open file keeps its
/// bytes readable even if a checkpoint removes the name before the rebuild
/// replays it. It is closed as soon as it has been replayed, and when the
/// rebuild is dropped or cancelled.
#[derive(Debug)]
pub(crate) struct HeldUpdate {
    pub number: u64,
    pub path: PathBuf,
    file: Option<File>,
}

impl HeldUpdate {
    fn open(number: u64, path: PathBuf) -> io::Result<Self> {
        let file = File::open(&path)?;
        Ok(Self {
            number,
            path,
            file: Some(file),
        })
    }
}

#[derive(Debug)]
pub(crate) enum JournalReadError {
    Io(io::Error),
    InvalidManifest,
    WrongEngine(Engine),
    InvalidDocument(String),
    Loro(String),
    Json(serde_json::Error),
    Graph(GraphError),
    UnsupportedPayload {
        command: GraphOpId,
        domain: Domain,
        version: u32,
        supported: u32,
    },
}

impl From<io::Error> for JournalReadError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<serde_json::Error> for JournalReadError {
    fn from(err: serde_json::Error) -> Self {
        Self::Json(err)
    }
}

impl From<GraphError> for JournalReadError {
    fn from(err: GraphError) -> Self {
        Self::Graph(err)
    }
}

/// Pin the current durable journal state on disk without taking `writer.lock`
/// and without modifying any file in `journal_root`.
pub(crate) fn pin_journal(journal_root: &Path) -> Result<PinnedJournalPlan, JournalReadError> {
    if !journal_root.exists() {
        return Err(JournalReadError::Io(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "Brain journal directory not found: {}",
                journal_root.display()
            ),
        )));
    }

    // Coordinate briefly with an active publisher if publish.lock exists, using
    // a shared lock so concurrent readers never block each other and never
    // take writer.lock.
    let _publish_guard = lock_publish_shared(journal_root)?;

    let manifest = read_manifest(journal_root)?;
    let engine_from_manifest = manifest.is_some();
    let engine = match manifest {
        Some(m) => {
            if !matches!(m.engine, Engine::LoroPaged | Engine::Loro) {
                return Err(JournalReadError::WrongEngine(m.engine));
            }
            m.engine
        }
        None => Engine::LoroPaged,
    };

    let mut used_previous_checkpoint = false;
    let (selected, snapshot_bytes, pending_bytes) = match manifest {
        None => (None, None, None),
        Some(m) => match read_slot(journal_root, m.active) {
            Ok((snap, pend)) => (Some(m.active), Some(snap), pend),
            Err(active_err) => {
                let Some(previous) = m.previous else {
                    return Err(active_err);
                };
                let (snap, pend) = read_slot(journal_root, previous)?;
                used_previous_checkpoint = true;
                (Some(previous), Some(snap), pend)
            }
        },
    };

    let covered = selected.map_or(0, |slot| slot.covered_through);
    let mut journal_tail = manifest.map_or(0, |m| m.active.covered_through);
    crate::storage::require_replay(journal_root, covered, journal_tail)?;
    let updates_dir = journal_root.join(JOURNAL_DIR);
    let mut update_files = Vec::new();
    if updates_dir.is_dir() {
        // Opened while the shared publish lock is held, so no checkpoint can
        // prune them between listing and opening.
        for (number, path) in numbered_files(&updates_dir, "", ".update")? {
            journal_tail = journal_tail.max(number);
            if number <= covered {
                continue;
            }
            update_files.push(HeldUpdate::open(number, path)?);
        }
    }

    let pin = JournalPin {
        checkpoint_generation: selected.map(|slot| slot.generation),
        covered_through: covered,
        journal_tail,
        update_count: update_files.len(),
        used_previous_checkpoint,
    };

    Ok(PinnedJournalPlan {
        root: journal_root.to_path_buf(),
        pin,
        engine,
        engine_from_manifest,
        snapshot_bytes,
        pending_bytes,
        update_files,
    })
}

/// What the durable journal holds after a sequence number.
#[derive(Debug)]
pub(crate) struct JournalTail {
    /// The newest durable sequence, from update files and the checkpoint.
    pub tail: u64,
    /// `.update` files strictly newer than the sequence asked about, in order,
    /// held open from the scan until they are replayed.
    pub newer: Vec<HeldUpdate>,
    /// Whether every sequence after the one asked about, through `tail`,
    /// still has its own update file. When a checkpoint has folded some in
    /// and pruned their files, the journal must be pinned again.
    pub contiguous: bool,
}

impl JournalTail {
    /// Whether anything was saved after the sequence asked about.
    pub fn advanced(&self, after_sequence: u64) -> bool {
        self.tail > after_sequence || !self.newer.is_empty()
    }
}

/// Inspect the current durable `journal_tail` and any `.update` files strictly
/// newer than `after_sequence`, without mutating the journal directory.
pub(crate) fn scan_updates_after(
    journal_root: &Path,
    after_sequence: u64,
) -> Result<JournalTail, JournalReadError> {
    let _publish_guard = lock_publish_shared(journal_root)?;
    scan_updates_unlocked(journal_root, after_sequence)
}

/// Like [`scan_updates_after`], but keep the shared publish lock: the writer
/// cannot save until the returned guard drops, so the scan stays true while
/// the caller publishes what it decided from it.
pub(crate) fn scan_updates_after_held(
    journal_root: &Path,
    after_sequence: u64,
) -> Result<(SharedLockGuard, JournalTail), JournalReadError> {
    let guard = lock_publish_shared_for_activation(journal_root)?;
    let tail = scan_updates_unlocked(journal_root, after_sequence)?;
    Ok((guard, tail))
}

/// The shared publish lock for a scan whose result is about to be published.
///
/// A store restored from a backup has no publish.lock until a writer opens it.
/// Without the file, a first writer could create it and save between the scan
/// and the publication, and `Current` would hide that save. So create the
/// file here and hold it. If the store directory cannot take the file, a
/// writer running as the same user cannot create it either, and so cannot
/// save; fall back to the ordinary shared lock.
fn lock_publish_shared_for_activation(journal_root: &Path) -> io::Result<SharedLockGuard> {
    let lock_path = journal_root.join("publish.lock");
    let file = match File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
    {
        Ok(file) => file,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
            ) =>
        {
            return lock_publish_shared(journal_root);
        }
        Err(error) => return Err(error),
    };
    file.lock_shared()?;
    Ok(SharedLockGuard(Some(file)))
}

fn scan_updates_unlocked(
    journal_root: &Path,
    after_sequence: u64,
) -> Result<JournalTail, JournalReadError> {
    let manifest = read_manifest(journal_root)?;
    let mut tail = manifest.map_or(after_sequence, |m| {
        m.active.covered_through.max(after_sequence)
    });
    let updates_dir = journal_root.join(JOURNAL_DIR);
    let mut newer = Vec::new();
    if updates_dir.is_dir() {
        for (number, path) in numbered_files(&updates_dir, "", ".update")? {
            tail = tail.max(number);
            if number > after_sequence {
                newer.push(HeldUpdate::open(number, path)?);
            }
        }
    }
    newer.sort_by_key(|update| update.number);
    let contiguous = newer
        .iter()
        .map(|update| update.number)
        .eq((after_sequence + 1)..=tail);
    Ok(JournalTail {
        tail,
        newer,
        contiguous,
    })
}

/// Import a single held, checked `.update` file into a read-only `LoroDoc`
/// and let go of it. Corrupt/partial update files (checksum mismatch) are
/// reported as `false` without modifying disk, matching `storage.rs`
/// recovery semantics.
pub(crate) fn import_checked_update(
    doc: &LoroDoc,
    update: &mut HeldUpdate,
) -> Result<bool, JournalReadError> {
    let read = match update.file.take() {
        Some(file) => read_checked_file(file, &update.path),
        None => read_checked(&update.path),
    };
    match read {
        Ok(bytes) => {
            doc.import(&bytes)
                .map_err(|err| JournalReadError::Loro(err.to_string()))?;
            Ok(true)
        }
        Err(err) if err.kind() == io::ErrorKind::InvalidData => Ok(false),
        Err(err) => Err(JournalReadError::Io(err)),
    }
}

/// Initialize an isolated read-only `LoroDoc` from the pinned checkpoint
/// snapshot and pending bytes (if any).
pub(crate) fn init_doc_from_plan(plan: &PinnedJournalPlan) -> Result<LoroDoc, JournalReadError> {
    let doc = LoroDoc::new();
    if let Some(snapshot) = &plan.snapshot_bytes {
        doc.import(snapshot)
            .map_err(|err| JournalReadError::Loro(err.to_string()))?;
    }
    if let Some(pending) = &plan.pending_bytes {
        doc.import(pending)
            .map_err(|err| JournalReadError::Loro(err.to_string()))?;
    }
    Ok(doc)
}

/// The engine whose layout `doc` holds. When `CURRENT` named the engine it
/// is trusted. Without a manifest, an unpaged `Journal<LoroStore>` and a
/// paged one look alike on disk, so look at which layout has edits: the
/// unpaged one keeps them in `brain-edits-v1`, the paged one in pages listed
/// by `brain-edit-pages-v1`.
pub(crate) fn engine_for_layout(doc: &LoroDoc, engine: Engine, from_manifest: bool) -> Engine {
    if from_manifest {
        return engine;
    }
    let has_pages = !doc.get_map(EDIT_PAGES).is_empty();
    let has_unpaged = !doc.get_map(EDITS).is_empty();
    match (has_pages, has_unpaged) {
        (false, true) => Engine::Loro,
        (true, _) => Engine::LoroPaged,
        (false, false) => engine,
    }
}

/// Collect the ordered list of legacy edit map names present in `doc`.
pub(crate) fn collect_legacy_map_names(
    doc: &LoroDoc,
    engine: Engine,
) -> Result<Vec<String>, JournalReadError> {
    if engine == Engine::Loro {
        return Ok(vec![EDITS.to_string()]);
    }
    let LoroValue::Map(pages) = doc.get_map(EDIT_PAGES).get_value() else {
        return Err(JournalReadError::InvalidDocument(
            "brain-edit-pages-v1 is not a map".into(),
        ));
    };
    let mut addresses = Vec::with_capacity(pages.len());
    for address in pages.keys() {
        let parsed: u64 = address.parse().map_err(|_| {
            JournalReadError::InvalidDocument(format!("invalid edit page address: {address}"))
        })?;
        addresses.push(parsed);
    }
    addresses.sort_unstable();
    Ok(addresses
        .into_iter()
        .map(|addr| format!("brain-edits-page-{addr}"))
        .collect())
}

/// Extract raw `(key, json)` pairs from a single legacy edit map in deterministic
/// key order.
pub(crate) fn read_legacy_map_entries(
    doc: &LoroDoc,
    map_name: &str,
) -> Result<Vec<(String, String)>, JournalReadError> {
    let LoroValue::Map(records) = doc.get_map(map_name).get_value() else {
        return Err(JournalReadError::InvalidDocument(format!(
            "{map_name} is not a map"
        )));
    };
    let mut entries = Vec::with_capacity(records.len());
    for (key, value) in records.iter() {
        let LoroValue::String(record) = value else {
            return Err(JournalReadError::InvalidDocument(format!(
                "non-string edit record in {map_name}"
            )));
        };
        entries.push((key.clone(), record.to_string()));
    }
    entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    Ok(entries)
}

/// Decode and validate a single legacy edit entry and insert it into `legacy`.
pub(crate) fn decode_legacy_entry(
    key: &str,
    record: &str,
    legacy: &mut BTreeMap<OpId, Edit>,
) -> Result<(), JournalReadError> {
    let edit: Edit = serde_json::from_str(record)?;
    if key != edit_key(edit.id) {
        return Err(JournalReadError::InvalidDocument(format!(
            "legacy edit key mismatch for {:?}",
            edit.id
        )));
    }
    edit.validate()
        .map_err(|err| JournalReadError::InvalidDocument(format!("invalid edit: {err:?}")))?;
    if let Some(existing) = legacy.insert(edit.id, edit.clone())
        && existing != edit
    {
        return Err(JournalReadError::InvalidDocument(format!(
            "conflicting legacy edit ID {:?}",
            edit.id
        )));
    }
    Ok(())
}

/// Extract raw `(key, json)` pairs from `brain-graph-commands-v1` in
/// deterministic key order.
pub(crate) fn read_graph_command_entries(
    doc: &LoroDoc,
) -> Result<Vec<(String, String)>, JournalReadError> {
    let LoroValue::Map(records) = doc.get_map(COMMANDS).get_value() else {
        return Err(JournalReadError::InvalidDocument(
            "brain-graph-commands-v1 is not a map".into(),
        ));
    };
    let mut entries = Vec::with_capacity(records.len());
    for (key, value) in records.iter() {
        let LoroValue::String(record) = value else {
            return Err(JournalReadError::InvalidDocument(
                "non-string graph command record".into(),
            ));
        };
        entries.push((key.clone(), record.to_string()));
    }
    entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    Ok(entries)
}

/// Decode a single `brain-graph-commands-v1` entry.
///
/// - Verifies the content-addressed SHA-256 key.
/// - Reads the envelope `version` header first:
///   - If `version != ENVELOPE_VERSION`, carries it verbatim in
///     `unknown_envelopes` without dropping it.
///   - If `version == ENVELOPE_VERSION`, decodes `Command`, validates its
///     envelope, checks every domain subchange payload version upfront, and
///     inserts it into `commands`.
pub(crate) fn decode_graph_command_entry(
    key: &str,
    record: &str,
    commands: &mut BTreeMap<GraphOpId, Command>,
    unknown_envelopes: &mut Vec<UnknownEnvelope>,
) -> Result<(), JournalReadError> {
    if key != record_key(record) {
        return Err(JournalReadError::InvalidDocument(
            "graph command content hash mismatch".into(),
        ));
    }

    #[derive(Deserialize)]
    struct Header {
        version: u32,
    }

    let header: Header = serde_json::from_str(record)?;
    if header.version != ENVELOPE_VERSION {
        if !unknown_envelopes.iter().any(|existing| existing.key == key) {
            unknown_envelopes.push(UnknownEnvelope {
                key: key.to_string(),
                version: header.version,
                raw_json: record.to_string(),
            });
        }
        return Ok(());
    }

    let command: Command = serde_json::from_str(record)?;
    command.validate()?;

    // Check domain payload versions before applying any revision.
    for subchange in &command.changes {
        let supported = supported_payload_version(subchange.domain);
        if subchange.version != supported {
            return Err(JournalReadError::UnsupportedPayload {
                command: command.id,
                domain: subchange.domain,
                version: subchange.version,
                supported,
            });
        }
    }

    if let Some(previous) = commands.insert(command.id, command.clone())
        && previous != command
    {
        return Err(GraphError::ReusedId(command.id).into());
    }
    Ok(())
}

pub(crate) struct SharedLockGuard(Option<File>);

impl Drop for SharedLockGuard {
    fn drop(&mut self) {
        if let Some(file) = &self.0 {
            let _ = file.unlock();
        }
    }
}

fn lock_publish_shared(journal_root: &Path) -> io::Result<SharedLockGuard> {
    let lock_path = journal_root.join("publish.lock");
    if !lock_path.exists() {
        return Ok(SharedLockGuard(None));
    }
    let file = File::open(&lock_path)?;
    file.lock_shared()?;
    Ok(SharedLockGuard(Some(file)))
}

fn read_manifest(root: &Path) -> Result<Option<Manifest>, JournalReadError> {
    let bytes = match read_checked(&root.join(CURRENT)) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            crate::storage::require_no_checkpoint(root)?;
            return Ok(None);
        }
        Err(err) => return Err(JournalReadError::Io(err)),
    };
    let manifest: Manifest = serde_json::from_slice(&bytes)?;
    if manifest.schema != MANIFEST_SCHEMA
        || manifest.active.generation == 0
        || manifest.previous.is_some_and(|previous| {
            previous.generation == 0
                || previous.generation >= manifest.active.generation
                || previous.covered_through > manifest.active.covered_through
        })
    {
        return Err(JournalReadError::InvalidManifest);
    }
    Ok(Some(manifest))
}

fn read_slot(root: &Path, slot: Slot) -> Result<(Vec<u8>, Option<Vec<u8>>), JournalReadError> {
    let snapshot = read_checked(&checkpoint_file(root, slot.generation, "snapshot"))?;
    let pending = slot
        .has_pending
        .then(|| read_checked(&checkpoint_file(root, slot.generation, "pending")))
        .transpose()?;
    Ok((snapshot, pending))
}

fn checkpoint_file(root: &Path, generation: u64, kind: &str) -> PathBuf {
    root.join(format!("checkpoint-{generation:020}.{kind}"))
}

fn numbered_files(directory: &Path, prefix: &str, suffix: &str) -> io::Result<Vec<(u64, PathBuf)>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some(digits) = name
            .to_str()
            .and_then(|name| name.strip_prefix(prefix))
            .and_then(|name| name.strip_suffix(suffix))
        else {
            continue;
        };
        if digits.len() == 20
            && digits.bytes().all(|digit| digit.is_ascii_digit())
            && let Ok(number) = digits.parse::<u64>()
        {
            files.push((number, entry.path()));
        }
    }
    files.sort_unstable_by_key(|(number, _)| *number);
    Ok(files)
}

pub(crate) fn read_checked(path: &Path) -> io::Result<Vec<u8>> {
    read_checked_file(File::open(path)?, path)
}

fn read_checked_file(mut file: File, path: &Path) -> io::Result<Vec<u8>> {
    let mut expected = [0u8; CHECKSUM_LEN];
    file.read_exact(&mut expected).map_err(|err| {
        if err.kind() == io::ErrorKind::UnexpectedEof {
            checksum_error(path)
        } else {
            err
        }
    })?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    if <[u8; CHECKSUM_LEN]>::from(Sha256::digest(&bytes)) != expected {
        return Err(checksum_error(path));
    }
    Ok(bytes)
}

fn checksum_error(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("Brain checksum mismatch in {}", path.display()),
    )
}

fn edit_key(id: OpId) -> String {
    format!("{:016x}-{:016x}", id.clock, id.device)
}

fn record_key(record: &str) -> String {
    format!("{:x}", Sha256::digest(record.as_bytes()))
}

#[cfg(test)]
mod publish_lock_tests {
    use super::*;
    use std::fs::TryLockError;

    /// Finding 4906675955: with no publish.lock (a store restored from a
    /// backup), a first writer must still be kept from saving between the
    /// final scan and the activation that publishes `Current`.
    #[test]
    fn the_final_scan_holds_off_a_first_writer_when_publish_lock_is_missing() {
        let root = tempfile::tempdir().unwrap();
        let journal_root = root.path();
        fs::create_dir_all(journal_root.join(JOURNAL_DIR)).unwrap();
        assert!(!journal_root.join("publish.lock").exists());

        let (guard, _tail) = scan_updates_after_held(journal_root, 0).unwrap();

        // A first writer opens (and if needed creates) publish.lock and takes
        // it exclusively before it saves; that must wait while the guard lives.
        let writer = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(journal_root.join("publish.lock"))
            .unwrap();
        assert!(matches!(writer.try_lock(), Err(TryLockError::WouldBlock)));
        drop(guard);
        writer.try_lock().unwrap();
    }
}

#[cfg(test)]
mod tests;
