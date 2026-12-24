//! Local journal and checkpoint recovery for the Brain storage tests.
//!
//! Each acknowledged update has its own checked file. Publish a checkpoint
//! only after synchronizing its files. Keep enough journal to reopen the
//! previous checkpoint, and retain original updates while any are pending.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
#[cfg(feature = "runtime")]
use std::sync::Arc;
#[cfg(feature = "runtime")]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::graph::publication::{Command, History};
use crate::loro_store::{LoroStore, PagedLoroStore};
use crate::model::{Edit, Snapshot};
use crate::replica::{Checkpoint, Engine, Replica, StoreError};

const CURRENT: &str = "CURRENT";
const JOURNAL: &str = "journal";
const QUARANTINE: &str = "quarantine";
const CHECKSUM_LEN: usize = 32;
const MANIFEST_SCHEMA: u32 = 1;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("Another process already has the Brain open for writing")]
    WriterBusy,
    #[error("The last save could not be confirmed. Reopen the Brain before editing.")]
    ReopenRequired,
    #[error("Invalid Brain checkpoint manifest")]
    InvalidManifest,
    #[error("The Brain was created with a different replication engine")]
    WrongEngine,
    #[error("Brain storage I/O failed: {0}")]
    Io(#[from] io::Error),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("Invalid Brain checkpoint metadata: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Default)]
pub struct RecoveryReport {
    pub used_previous_checkpoint: bool,
    pub quarantined: Vec<PathBuf>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
struct Slot {
    generation: u64,
    covered_through: u64,
    has_pending: bool,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
struct Manifest {
    schema: u32,
    #[serde(default)]
    engine: Engine,
    active: Slot,
    previous: Option<Slot>,
}

pub type DurableStore = Journal<LoroStore>;

pub struct Journal<S: Replica> {
    root: PathBuf,
    _writer: WriterLock,
    published: File,
    store: S,
    selected: Option<Slot>,
    generation: u64,
    journal_tail: u64,
    // Successfully imported files above the selected checkpoint, excluding torn saves.
    replay_count: usize,
    /// A checkpoint was saved but the files it covers couldn't all be cleared.
    unpruned: bool,
    /// When a note was last saved before the library was opened.
    #[cfg(feature = "runtime")]
    last_saved: Option<SystemTime>,
    recovery: RecoveryReport,
    failed: bool,
    #[cfg(feature = "runtime")]
    active_pins: Arc<AtomicUsize>,
}

/// Held while a library is open. A program WrOS starts has every open file for an instant, so closing
/// this one isn't enough to let the library be opened again at once.
struct WriterLock(File);

impl Drop for WriterLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

struct PublishGuard<'a>(&'a File);

#[cfg(feature = "runtime")]
pub(crate) struct LibraryPublication(File);

#[cfg(feature = "runtime")]
impl Drop for LibraryPublication {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

impl<'a> PublishGuard<'a> {
    fn lock(file: &'a File) -> io::Result<Self> {
        file.lock()?;
        Ok(Self(file))
    }
}

impl Drop for PublishGuard<'_> {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

impl<S: Replica> Journal<S> {
    #[cfg(feature = "runtime")]
    pub(crate) fn replica(&self) -> &S {
        &self.store
    }

    pub fn open(root: &Path, device: u64) -> Result<Self, StorageError> {
        fs::create_dir_all(root)?;
        if let Some(parent) = root.parent().filter(|path| !path.as_os_str().is_empty()) {
            sync_directory(parent)?;
        }
        let writer = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join("writer.lock"))?;
        match writer.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(StorageError::WriterBusy),
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
        let writer = WriterLock(writer);
        // Now that no one else can save, and before opening does.
        #[cfg(feature = "runtime")]
        let (saves_before, checkpoint_before) =
            (saves(root).collect::<Vec<_>>(), checkpoint_time(root));
        let published = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join("publish.lock"))?;
        let guard = PublishGuard::lock(&published)?;
        let journal = root.join(JOURNAL);
        fs::create_dir_all(&journal)?;
        // A save can have failed just after its file got its name. What is read from here on counts as
        // saved, so that name has to outlast a power cut.
        sync_directory(&journal)?;
        sync_directory(root)?;

        let manifest = read_manifest(root)?;
        if manifest.is_some_and(|manifest| manifest.engine != S::ENGINE) {
            return Err(StorageError::WrongEngine);
        }
        let generation = manifest.map_or(0, |value| value.active.generation);
        let mut recovery = RecoveryReport::default();
        let (mut store, selected) = match manifest {
            None => (S::new(device)?, None),
            Some(manifest) => match open_slot(root, manifest.active, device) {
                Ok(store) => (store, Some(manifest.active)),
                Err(error) => {
                    let Some(previous) = manifest.previous else {
                        return Err(error);
                    };
                    let store = open_slot(root, previous, device)?;
                    recovery.used_previous_checkpoint = true;
                    (store, Some(previous))
                }
            },
        };

        let covered = selected.map_or(0, |previous| previous.covered_through);
        let mut journal_tail = manifest.map_or(0, |value| value.active.covered_through);
        let first = if manifest.is_none() {
            unpublished_first(root, S::ENGINE)?
        } else {
            None
        };
        let promised = first.as_ref().map_or(journal_tail, |first| first.promised);
        require_replay(root, covered, promised)?;
        let mut damaged = Vec::new();
        let mut replay_count = 0;
        for (number, path) in numbered_files(&journal, "", ".update")? {
            journal_tail = journal_tail.max(number);
            if number <= covered {
                continue;
            }
            match read_checked(&path) {
                Ok(bytes) => {
                    store.import(&bytes)?;
                    replay_count += 1;
                }
                Err(error) if number > promised && error.kind() == io::ErrorKind::InvalidData => {
                    damaged.push(path);
                }
                Err(error) => return Err(error.into()),
            }
        }
        // The journal is the whole history here, and the unpublished checkpoint must add nothing.
        // If it does, a saved edit has gone missing and the files stay as they are.
        if let Some(checkpoint) = first.and_then(|first| first.compare) {
            let known = store.known_edits();
            let waiting = store.checkpoint()?.pending;
            if let Some(snapshot) = &checkpoint.snapshot {
                store.import(snapshot)?;
            }
            if let Some(pending) = &checkpoint.pending {
                store.import(pending)?;
            }
            if store.known_edits() != known {
                return Err(StorageError::InvalidManifest);
            }
            // Edits still waiting for another one can't be compared like that. If the checkpoint
            // may hold one the journal lacks, save them to the journal before it is set aside.
            // Replaying an edit twice changes nothing.
            if let Some(pending) = checkpoint.pending
                && store.checkpoint()?.pending != waiting
            {
                let number = next_number(journal_tail)?;
                let update = journal.join(format!("{number:020}.update"));
                // Power may have gone during an earlier try at this.
                let partial = update.with_extension("new");
                if partial.is_file() {
                    quarantine(root, &partial, &mut recovery)?;
                }
                write_checked(&update, &pending)?;
                journal_tail = number;
                replay_count += 1;
            }
        }
        quarantine_partial_files(root, &journal, generation, &mut recovery)?;
        for path in damaged {
            quarantine(root, &path, &mut recovery)?;
        }
        // What a clean-up that failed or was put off has left.
        let unpruned = match manifest.and_then(|manifest| manifest.previous) {
            Some(previous) => {
                let updates = numbered_files(&journal, "", ".update")?;
                let mut checkpoints = numbered_files(root, "checkpoint-", ".snapshot")?;
                checkpoints.extend(numbered_files(root, "checkpoint-", ".pending")?);
                updates.iter().any(|(n, _)| *n <= previous.covered_through)
                    || checkpoints.iter().any(|(n, _)| *n < previous.generation)
            }
            None => false,
        };
        drop(guard);
        Ok(Self {
            root: root.to_owned(),
            _writer: writer,
            published,
            store,
            selected,
            generation,
            journal_tail,
            replay_count,
            unpruned,
            // A damaged save that was set aside above isn't one.
            #[cfg(feature = "runtime")]
            last_saved: saves_before
                .into_iter()
                .filter(|(path, _)| path.exists())
                .map(|(_, time)| time)
                .max()
                .or(checkpoint_before),
            recovery,
            failed: false,
            #[cfg(feature = "runtime")]
            active_pins: shared_active_pins(root)?,
        })
    }

    #[cfg(feature = "runtime")]
    pub(crate) fn last_saved(&self) -> Option<SystemTime> {
        self.last_saved
    }

    pub fn recovery(&self) -> &RecoveryReport {
        &self.recovery
    }

    pub fn project(&self) -> Result<Snapshot, StorageError> {
        self.require_healthy()?;
        Ok(self.store.project()?)
    }

    pub fn has_pending(&self) -> Result<bool, StorageError> {
        self.require_healthy()?;
        Ok(self.store.has_pending()?)
    }

    pub fn append(&mut self, edit: Edit) -> Result<Vec<u8>, StorageError> {
        self.append_inner(edit, false)
    }

    /// Hold the backup publication lock across file and journal changes. The
    /// journal already holds the writer lock for its lifetime.
    #[cfg(feature = "runtime")]
    pub(crate) fn lock_library_publication(&self) -> Result<LibraryPublication, StorageError> {
        self.require_healthy()?;
        let file = self.published.try_clone()?;
        file.lock()?;
        Ok(LibraryPublication(file))
    }

    #[cfg(feature = "runtime")]
    pub(crate) fn append_with_publication(
        &mut self,
        edit: Edit,
        _publication: &LibraryPublication,
    ) -> Result<Vec<u8>, StorageError> {
        self.append_inner(edit, true)
    }

    fn append_inner(
        &mut self,
        edit: Edit,
        already_publishing: bool,
    ) -> Result<Vec<u8>, StorageError> {
        self.require_healthy()?;
        let bytes = match self.store.append(edit) {
            Ok(bytes) => bytes,
            Err(error) => {
                // A failed export can happen after the engine applied the edit.
                self.failed |= match error {
                    StoreError::Encode(_) | StoreError::Loro(_) | StoreError::InvalidDocument => {
                        true
                    }
                    #[cfg(feature = "qualification")]
                    StoreError::Automerge(_) => true,
                    _ => false,
                };
                return Err(error.into());
            }
        };
        if !bytes.is_empty() {
            self.save_update_inner(&bytes, already_publishing)?;
        }
        Ok(bytes)
    }

    pub fn import(&mut self, bytes: &[u8]) -> Result<(), StorageError> {
        self.require_healthy()?;
        if let Err(error) = self.store.import(bytes) {
            self.failed = true;
            return Err(error.into());
        }
        self.save_update(bytes)
    }

    pub fn checkpoint(&mut self) -> Result<(), StorageError> {
        self.require_healthy()?;
        self.published.lock()?;
        self.checkpoint_locked()
    }

    /// A checkpoint nobody asked for, which shouldn't hold anyone up. It isn't taken, and this
    /// returns false, while something else is reading or writing the library's files, in another
    /// process say.
    #[cfg(feature = "runtime")]
    pub(crate) fn checkpoint_if_free(&mut self) -> Result<bool, StorageError> {
        self.require_healthy()?;
        match self.published.try_lock() {
            Ok(()) => self.checkpoint_locked().map(|()| true),
            Err(TryLockError::WouldBlock) => Ok(false),
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }

    /// With `published` locked, which this unlocks however it ends.
    fn checkpoint_locked(&mut self) -> Result<(), StorageError> {
        let _guard = PublishGuard(&self.published);
        let checkpoint = self.store.checkpoint()?;
        let generation = next_number(self.generation)?;
        let previous = self.selected;
        let active = Slot {
            generation,
            covered_through: if checkpoint.pending.is_some() || self.store.has_pending()? {
                previous.map_or(0, |slot| slot.covered_through)
            } else {
                self.journal_tail
            },
            has_pending: checkpoint.pending.is_some(),
        };
        if let Err(error) = publish_checkpoint(&self.root, active, previous, &checkpoint, S::ENGINE)
        {
            self.failed = true;
            // Best effort: the next open sets aside whatever is left.
            let _ = discard_unpublished(&self.root, generation);
            return Err(error);
        }
        self.generation = generation;
        self.selected = Some(active);
        if active.covered_through == self.journal_tail {
            self.replay_count = 0;
        }
        #[cfg(feature = "runtime")]
        let skip_prune = self.active_pins.load(Ordering::Acquire) > 0;
        #[cfg(not(feature = "runtime"))]
        let skip_prune = false;
        self.unpruned = true;
        if !skip_prune {
            prune_before(&self.root, previous)?;
            self.unpruned = false;
        }
        Ok(())
    }

    /// Saved edits that opening the library still has to replay, since the last checkpoint
    /// that covered everything.
    #[cfg(feature = "runtime")]
    pub(crate) fn edits_to_replay(&self) -> usize {
        self.replay_count
    }

    /// The last checkpoint couldn't clear up, so another is due however few edits there are.
    #[cfg(feature = "runtime")]
    pub(crate) fn unpruned(&self) -> bool {
        self.unpruned
    }

    /// An export is reading the current files, so a checkpoint could not tidy them yet.
    #[cfg(feature = "runtime")]
    pub(crate) fn pinned(&self) -> bool {
        self.active_pins.load(Ordering::Acquire) > 0
    }

    fn save_update(&mut self, bytes: &[u8]) -> Result<(), StorageError> {
        self.save_update_inner(bytes, false)
    }

    fn save_update_inner(
        &mut self,
        bytes: &[u8],
        already_publishing: bool,
    ) -> Result<(), StorageError> {
        let saved = next_number(self.journal_tail).and_then(|number| {
            let _guard = if already_publishing {
                None
            } else {
                Some(PublishGuard::lock(&self.published)?)
            };
            write_checked(
                &self.root.join(JOURNAL).join(format!("{number:020}.update")),
                bytes,
            )?;
            Ok(number)
        });
        match saved {
            Ok(number) => {
                self.journal_tail = number;
                self.replay_count += 1;
            }
            Err(error) => {
                self.failed = true;
                return Err(error.into());
            }
        }
        Ok(())
    }

    pub(crate) fn require_healthy(&self) -> Result<(), StorageError> {
        if self.failed {
            return Err(StorageError::ReopenRequired);
        }
        Ok(())
    }
}

impl Journal<PagedLoroStore> {
    pub fn graph_history(&self) -> Result<History, StorageError> {
        self.require_healthy()?;
        Ok(self.store.graph_history()?)
    }

    /// Pin the current committed graph revision on disk for a later read on
    /// another thread, without touching or locking the live LoroDoc.
    #[cfg(feature = "runtime")]
    pub(crate) fn pin_graph_history(&self) -> Result<GraphHistoryPin, StorageError> {
        self.require_healthy()?;
        let covered = self.selected.map_or(0, |slot| slot.covered_through);
        let required_updates = if self.journal_tail > covered {
            let journal = self.root.join(JOURNAL);
            numbered_files(&journal, "", ".update")?
                .into_iter()
                .map(|(number, _)| number)
                .filter(|&number| number > covered && number <= self.journal_tail)
                .collect()
        } else {
            Vec::new()
        };
        // Pending operations need not advance the projection stamp.
        if required_updates.len() != self.replay_count {
            return Err(StorageError::InvalidManifest);
        }
        let stamp = self.store.projection_stamp();
        self.active_pins.fetch_add(1, Ordering::AcqRel);
        Ok(GraphHistoryPin {
            root: self.root.clone(),
            selected: self.selected,
            required_updates,
            stamp,
            active_pins: Arc::clone(&self.active_pins),
        })
    }

    /// A whole graph command and any v1 counterparts share one checked
    /// journal file. The live replica sees the update only after publication.
    pub fn append_graph(
        &mut self,
        command: &Command,
        legacy: &[Edit],
    ) -> Result<Vec<u8>, StorageError> {
        self.require_healthy()?;
        let bytes = self.store.prepare_graph(command, legacy)?;
        self.commit_graph_update(bytes)
    }

    /// As [`Self::append_graph`], reusing a `History` already validated for
    /// this journal's current revision so the document is not re-read.
    pub fn append_graph_with(
        &mut self,
        history: &History,
        command: &Command,
        legacy: &[Edit],
    ) -> Result<Vec<u8>, StorageError> {
        self.require_healthy()?;
        let bytes = self.store.prepare_graph_with(history, command, legacy)?;
        self.commit_graph_update(bytes)
    }

    fn commit_graph_update(&mut self, bytes: Vec<u8>) -> Result<Vec<u8>, StorageError> {
        if !bytes.is_empty() {
            self.save_update(&bytes)?;
            if let Err(error) = self.store.import(&bytes) {
                self.failed = true;
                return Err(error.into());
            }
        }
        Ok(bytes)
    }
}

/// A first checkpoint that stopped before CURRENT was published. Nothing has been pruned yet, so
/// the journal still holds every edit.
struct UnpublishedFirst {
    /// The journal must still hold every update up to this one.
    promised: u64,
    /// Set when no manifest says how much that is: the journal must hold all of this instead.
    compare: Option<UnpublishedFiles>,
}

struct UnpublishedFiles {
    snapshot: Option<Vec<u8>>,
    pending: Option<Vec<u8>>,
}

// Without CURRENT, only the files of a first publication are safe to go on from. A later
// generation means a committed store has lost its manifest and perhaps pruned its journal.
fn unpublished_first(
    root: &Path,
    engine: Engine,
) -> Result<Option<UnpublishedFirst>, StorageError> {
    let snapshots = numbered_files(root, "checkpoint-", ".snapshot")?;
    let pending = numbered_files(root, "checkpoint-", ".pending")?;
    if snapshots.is_empty() && pending.is_empty() {
        return Ok(None);
    }
    // rc35 set the snapshot aside first, so its own tidying can have left the other file alone.
    if !matches!(snapshots.as_slice(), [] | [(1, _)])
        || !matches!(pending.as_slice(), [] | [(1, _)])
    {
        return Err(StorageError::InvalidManifest);
    }
    let manifest = match read_checked(&root.join("CURRENT.new")) {
        Ok(bytes) => Some(serde_json::from_slice::<Manifest>(&bytes)?),
        // Power went between the checkpoint's files, or part way through this one.
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::InvalidData
            ) =>
        {
            None
        }
        Err(error) => return Err(error.into()),
    };
    if manifest.is_some_and(|first| {
        first.schema != MANIFEST_SCHEMA
            || first.engine != engine
            || first.previous.is_some()
            || first.active.generation != 1
            || (first.active.has_pending && pending.is_empty())
    }) {
        return Err(StorageError::InvalidManifest);
    }
    // A checkpoint with updates still waiting promises nothing about the journal either.
    let promised = manifest.map_or(0, |first| first.active.covered_through);
    let compare = if promised == 0 {
        let read = |files: &[(u64, PathBuf)]| {
            files
                .first()
                .map(|(_, path)| read_checked(path))
                .transpose()
        };
        Some(UnpublishedFiles {
            snapshot: read(&snapshots)?,
            pending: read(&pending)?,
        })
    } else {
        None
    };
    Ok(Some(UnpublishedFirst { promised, compare }))
}

pub(crate) fn require_no_checkpoint(root: &Path) -> io::Result<()> {
    for suffix in [".snapshot", ".pending"] {
        if !numbered_files(root, "checkpoint-", suffix)?.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Missing Brain checkpoint manifest",
            ));
        }
    }
    Ok(())
}

pub(crate) fn require_replay(root: &Path, covered: u64, promised: u64) -> io::Result<()> {
    if covered < promised {
        let journal = root.join(JOURNAL);
        // Stop at the first absent record, even for a corrupt, huge watermark.
        for number in covered + 1..=promised {
            let name = format!("{number:020}.update");
            let path = journal.join(&name);
            let found = match fs::symlink_metadata(&path) {
                // A torn save was set aside when the library next opened, and later saves went on
                // from there. That one was never finished, so nothing is missing.
                Err(error)
                    if error.kind() == io::ErrorKind::NotFound
                        && root.join(QUARANTINE).join(&name).is_file() =>
                {
                    continue;
                }
                found => found?,
            };
            if !found.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Missing Brain journal update",
                ));
            }
            verify_checked(&path)?;
        }
    }
    Ok(())
}

fn read_manifest(root: &Path) -> Result<Option<Manifest>, StorageError> {
    let bytes = match read_checked(&root.join(CURRENT)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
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
        return Err(StorageError::InvalidManifest);
    }
    Ok(Some(manifest))
}

fn open_slot<S: Replica>(root: &Path, slot: Slot, device: u64) -> Result<S, StorageError> {
    let snapshot = read_checked(&checkpoint_file(root, slot.generation, "snapshot"))?;
    let pending = slot
        .has_pending
        .then(|| read_checked(&checkpoint_file(root, slot.generation, "pending")))
        .transpose()?;
    Ok(S::restore(device, &Checkpoint { snapshot, pending })?)
}

/// The saves that are still separate, and when each was made.
pub(crate) fn saves(root: &Path) -> impl Iterator<Item = (PathBuf, SystemTime)> {
    // Without its folder there are no separate saves.
    fs::read_dir(root.join(JOURNAL))
        .into_iter()
        .flatten()
        // What a save that was cut off left isn't one.
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let path = entry.path();
            let info = entry.metadata().ok()?;
            if path.extension()? != "update" || !info.is_file() {
                return None;
            }
            Some((path, info.modified().ok()?))
        })
}

/// Checkpoints can leave no separate saves. The current one has the date of the last save it holds.
pub(crate) fn checkpoint_time(root: &Path) -> Option<SystemTime> {
    fs::metadata(root.join(CURRENT)).ok()?.modified().ok()
}

fn publish_checkpoint(
    root: &Path,
    active: Slot,
    previous: Option<Slot>,
    checkpoint: &Checkpoint,
    engine: Engine,
) -> Result<(), StorageError> {
    let snapshot = checkpoint_file(root, active.generation, "snapshot");
    write_checked(&snapshot, &checkpoint.snapshot)?;
    verify_checked(&snapshot)?;
    if let Some(bytes) = &checkpoint.pending {
        let pending = checkpoint_file(root, active.generation, "pending");
        write_checked(&pending, bytes)?;
        verify_checked(&pending)?;
    }
    let manifest = Manifest {
        schema: MANIFEST_SCHEMA,
        engine,
        active,
        previous,
    };
    // This can clear away the last separate save. Study asks about the date by when that was, so
    // tidying up mustn't pass for one.
    let saved = saves(root).map(|(_, time)| time).max();
    write_checked_dated(
        &root.join(CURRENT),
        &serde_json::to_vec(&manifest)?,
        saved.or_else(|| checkpoint_time(root)),
    )?;
    Ok(())
}

/// Give back the space a failed checkpoint took, unless it did become the current one. The saves
/// it was made from are all still there.
fn discard_unpublished(root: &Path, generation: u64) -> Result<(), StorageError> {
    if read_manifest(root)?.is_some_and(|now| now.active.generation == generation) {
        return Ok(());
    }
    // The unpublished manifest goes first, and for certain: in a new library, one that names files
    // which are gone would keep it from opening. Without it, any of them can be missing.
    let unpublished = root.join("CURRENT.new");
    if unpublished.is_file() {
        fs::remove_file(&unpublished)?;
        sync_directory(root)?;
    }
    for kind in ["pending", "snapshot", "new"] {
        match fs::remove_file(checkpoint_file(root, generation, kind)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
    }
    Ok(())
}

fn checkpoint_file(root: &Path, generation: u64, kind: &str) -> PathBuf {
    root.join(format!("checkpoint-{generation:020}.{kind}"))
}

fn prune_before(root: &Path, previous: Option<Slot>) -> io::Result<()> {
    let Some(previous) = previous else {
        return Ok(());
    };
    let journal = root.join(JOURNAL);
    for (number, path) in numbered_files(&journal, "", ".update")? {
        if number <= previous.covered_through {
            fs::remove_file(path)?;
        }
    }
    sync_directory(&journal)?;
    for suffix in [".snapshot", ".pending"] {
        for (number, path) in numbered_files(root, "checkpoint-", suffix)? {
            if number < previous.generation {
                fs::remove_file(path)?;
            }
        }
    }
    sync_directory(root)
}

fn quarantine_partial_files(
    root: &Path,
    journal: &Path,
    generation: u64,
    report: &mut RecoveryReport,
) -> io::Result<()> {
    let manifest = root.join("CURRENT.new");
    if manifest.is_file() {
        quarantine(root, &manifest, report)?;
    }
    for (directory, prefix) in [(root, "checkpoint-"), (journal, "")] {
        for (_, path) in numbered_files(directory, prefix, ".new")? {
            quarantine(root, &path, report)?;
        }
    }
    // The snapshot goes last: while it is here, the next open knows what the rest belonged to.
    for suffix in [".pending", ".snapshot"] {
        for (number, path) in numbered_files(root, "checkpoint-", suffix)? {
            if number > generation {
                quarantine(root, &path, report)?;
            }
        }
    }
    Ok(())
}

fn quarantine(root: &Path, path: &Path, report: &mut RecoveryReport) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("missing quarantine source directory"))?;
    let destination = root.join(QUARANTINE);
    fs::create_dir_all(&destination)?;
    let filename = path
        .file_name()
        .ok_or_else(|| io::Error::other("missing quarantine source filename"))?
        .to_string_lossy();
    let mut target = destination.join(filename.as_ref());
    let mut suffix = 1;
    while target.exists() {
        target = destination.join(format!("{filename}.{suffix}"));
        suffix = next_number(suffix)?;
    }
    fs::rename(path, &target)?;
    sync_directory(parent)?;
    sync_directory(&destination)?;
    sync_directory(root)?;
    report.quarantined.push(target);
    Ok(())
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

fn next_number(number: u64) -> io::Result<u64> {
    number.checked_add(1).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Brain storage sequence exhausted",
        )
    })
}

fn write_checked(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_checked_dated(path, bytes, None)
}

fn write_checked_dated(path: &Path, bytes: &[u8], date: Option<SystemTime>) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("missing Brain storage directory"))?;
    let temporary = path.with_extension("new");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    file.write_all(&Sha256::digest(bytes))?;
    file.write_all(bytes)?;
    if let Some(date) = date {
        let _ = file.set_modified(date); // the words matter more
    }
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, path)?;
    sync_directory(parent)
}

fn checked_reader(path: &Path) -> io::Result<(File, [u8; CHECKSUM_LEN])> {
    let mut file = File::open(path)?;
    let mut expected = [0; CHECKSUM_LEN];
    file.read_exact(&mut expected).map_err(|error| {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            checksum_error(path)
        } else {
            error
        }
    })?;
    Ok((file, expected))
}

fn read_checked(path: &Path) -> io::Result<Vec<u8>> {
    let (mut file, expected) = checked_reader(path)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    if <[u8; CHECKSUM_LEN]>::from(Sha256::digest(&bytes)) != expected {
        return Err(checksum_error(path));
    }
    Ok(bytes)
}

fn verify_checked(path: &Path) -> io::Result<()> {
    let (mut file, expected) = checked_reader(path)?;
    let mut digest = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    if <[u8; CHECKSUM_LEN]>::from(digest.finalize()) != expected {
        return Err(checksum_error(path));
    }
    Ok(())
}

fn checksum_error(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("Brain checksum mismatch in {}", path.display()),
    )
}

#[cfg(unix)]
pub(crate) fn sync_directory(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

#[cfg(not(unix))]
pub(crate) fn sync_directory(_path: &Path) -> io::Result<()> {
    // The Stage 0 durability gate runs on WrOS. Rust does not provide a
    // portable directory synchronization operation on the other targets.
    Ok(())
}

/// Process-wide active-pin counter per canonical Brain store root, so dropping
/// and reopening a `Journal` while a `GraphHistoryPin` is still alive keeps
/// `checkpoint()` from pruning the files that pin needs.
#[cfg(feature = "runtime")]
fn shared_active_pins(root: &Path) -> io::Result<Arc<AtomicUsize>> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock, Weak};

    static REGISTRY: OnceLock<Mutex<HashMap<PathBuf, Weak<AtomicUsize>>>> = OnceLock::new();
    let canonical = fs::canonicalize(root)?;
    let registry = REGISTRY.get_or_init(|| Mutex::new(HashMap::new()));
    let mut map = registry
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    map.retain(|_, counter| counter.strong_count() > 0);
    if let Some(existing) = map.get(&canonical).and_then(Weak::upgrade) {
        return Ok(existing);
    }
    let counter = Arc::new(AtomicUsize::new(0));
    map.insert(canonical, Arc::downgrade(&counter));
    Ok(counter)
}

/// A pinned committed revision of a Brain journal on disk. Reading it builds a
/// fresh `PagedLoroStore` from the pinned checkpoint slot (if any) and the
/// exact list of journal updates present at pin time, so it never acquires the
/// live `LoroDoc` transaction lock and fails instead of publishing a partial
/// read if any required file is missing.
#[cfg(feature = "runtime")]
pub(crate) struct GraphHistoryPin {
    root: PathBuf,
    selected: Option<Slot>,
    required_updates: Vec<u64>,
    stamp: Vec<u8>,
    active_pins: Arc<AtomicUsize>,
}

#[cfg(feature = "runtime")]
impl Drop for GraphHistoryPin {
    fn drop(&mut self) {
        self.active_pins.fetch_sub(1, Ordering::AcqRel);
    }
}

#[cfg(feature = "runtime")]
impl GraphHistoryPin {
    /// Read and validate the pinned revision's graph history from disk, on
    /// whatever thread calls this. Returns `Ok(None)` once `stopped` says so.
    pub(crate) fn read(&self, stopped: &dyn Fn() -> bool) -> Result<Option<History>, StorageError> {
        if stopped() {
            return Ok(None);
        }
        let mut store = match self.selected {
            Some(slot) => open_slot::<PagedLoroStore>(&self.root, slot, 0)?,
            None => PagedLoroStore::new(0)?,
        };
        if stopped() {
            return Ok(None);
        }
        if !self.required_updates.is_empty() {
            let journal = self.root.join(JOURNAL);
            for &number in &self.required_updates {
                if stopped() {
                    return Ok(None);
                }
                let path = journal.join(format!("{number:020}.update"));
                let bytes = read_checked(&path).map_err(|err| {
                    if err.kind() == io::ErrorKind::NotFound {
                        io::Error::new(
                            io::ErrorKind::NotFound,
                            format!(
                                "Pinned Brain journal update {number:020} is missing at {}",
                                path.display()
                            ),
                        )
                    } else {
                        err
                    }
                })?;
                store.import(&bytes)?;
            }
        }
        if stopped() {
            return Ok(None);
        }
        if store.projection_stamp() != self.stamp {
            return Err(StorageError::InvalidManifest);
        }
        Ok(store.read_graph_history_unless(stopped)?)
    }
}

#[cfg(all(test, feature = "runtime"))]
mod r129_f8_tests {
    use super::*;
    use crate::model::{Change, Edit, OpId, Place};
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn only_a_checkpoint_that_never_became_current_is_discarded() {
        let dir = tempfile::TempDir::new().unwrap();
        let root = dir.path();
        let mut journal = Journal::<PagedLoroStore>::open(root, 1).unwrap();
        journal.checkpoint().unwrap();
        journal.checkpoint().unwrap();
        drop(journal);
        let files = || {
            let mut names: Vec<_> = fs::read_dir(root)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .filter(|name| name.starts_with("checkpoint-") || name.starts_with("CURRENT"))
                .collect();
            names.sort();
            names
        };
        let all = files();
        discard_unpublished(root, 2).unwrap();
        assert_eq!(files(), all);

        // The next one stopped with its manifest written and not yet in place.
        for kind in ["snapshot", "pending", "new"] {
            fs::write(checkpoint_file(root, 3, kind), "third").unwrap();
        }
        fs::copy(root.join(CURRENT), root.join("CURRENT.new")).unwrap();
        discard_unpublished(root, 3).unwrap();
        assert_eq!(files(), all);

        // Which one is current can't be told, so nothing goes.
        fs::write(checkpoint_file(root, 3, "snapshot"), "third").unwrap();
        fs::write(root.join(CURRENT), "damaged").unwrap();
        let before = files();
        assert!(discard_unpublished(root, 3).is_err());
        assert_eq!(files(), before);
    }

    #[test]
    fn r129_f8_pinned_graph_history_read_does_not_block_on_live_loro_txn_lock() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut journal = Journal::<PagedLoroStore>::open(dir.path(), 1).unwrap();
        journal
            .append(Edit {
                id: OpId {
                    clock: 1,
                    device: 1,
                },
                dependencies: Default::default(),
                change: Change::CreateWithText {
                    place: Place::default(),
                    text: "Pinned note".into(),
                    tag: None,
                },
            })
            .unwrap();
        let pin = journal.pin_graph_history().unwrap();

        // Hold the live LoroDoc's transaction barrier via a root subscriber during import.
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Arc::new(std::sync::Mutex::new(release_rx));
        let _sub = journal
            .replica()
            .doc_for_test()
            .subscribe_root(Arc::new(move |_| {
                let _ = entered_tx.send(());
                let _ = release_rx
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5));
            }));

        let other = loro::LoroDoc::new();
        other.set_peer_id(2).unwrap();
        other.get_map("barrier-trigger").insert("k", "v").unwrap();
        other.commit();
        let update = other.export(loro::ExportMode::all_updates()).unwrap();

        let live_doc = journal.replica().doc_for_test().clone();
        let writer = std::thread::spawn(move || {
            live_doc.import(&update).unwrap();
        });
        entered_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("subscriber entered Loro with_barrier");

        let (done_tx, done_rx) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            let res = pin.read(&|| false);
            let _ = done_tx.send(res.is_ok());
        });

        let finished_without_blocking = done_rx.recv_timeout(Duration::from_millis(500));
        let _ = release_tx.send(());
        let _ = writer.join();
        let _ = reader.join();

        assert_eq!(
            finished_without_blocking.ok(),
            Some(true),
            "pin.read() blocked on the live LoroDoc transaction lock"
        );
    }

    #[test]
    fn r129_f8_pin_survives_multiple_checkpoints_and_exports_exact_pinned_revision() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut journal = Journal::<PagedLoroStore>::open(dir.path(), 1).unwrap();
        journal
            .append(Edit {
                id: OpId {
                    clock: 1,
                    device: 1,
                },
                dependencies: Default::default(),
                change: Change::CreateWithText {
                    place: Place::default(),
                    text: "Pinned note".into(),
                    tag: None,
                },
            })
            .unwrap();
        let pin = journal.pin_graph_history().unwrap();

        // Advance the live journal through multiple edits and checkpoints while pin is held.
        for clock in 2..=4 {
            journal
                .append(Edit {
                    id: OpId { clock, device: 1 },
                    dependencies: Default::default(),
                    change: Change::CreateWithText {
                        place: Place::default(),
                        text: format!("Later note {clock}"),
                        tag: None,
                    },
                })
                .unwrap();
            journal.checkpoint().unwrap();
        }

        let history = pin.read(&|| false).unwrap().expect("not stopped");
        assert_eq!(history.legacy.len(), 1, "only the pinned edit is visible");
        drop(pin);
        // Subsequent checkpoint prunes normally once the pin is dropped.
        journal.checkpoint().unwrap();
    }

    /// Round 136 C (thread 4943793409): a pin taken before the Brain drops and
    /// reopens keeps the shared active-pin count alive across `Journal`
    /// lifetimes, so two checkpoints after reopen do not prune the files it
    /// needs (tested for both a pre-checkpoint pin and a checkpointed pin).
    #[test]
    fn r136_c_pin_survives_reopen_and_two_checkpoints() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut journal = Journal::<PagedLoroStore>::open(dir.path(), 1).unwrap();
        journal
            .append(Edit {
                id: OpId {
                    clock: 1,
                    device: 1,
                },
                dependencies: Default::default(),
                change: Change::CreateWithText {
                    place: Place::default(),
                    text: "Pinned note".into(),
                    tag: None,
                },
            })
            .unwrap();
        let pin = journal.pin_graph_history().unwrap();
        drop(journal);

        // Reopen the Brain and checkpoint twice while the pre-checkpoint pin is alive.
        let mut journal = Journal::<PagedLoroStore>::open(dir.path(), 1).unwrap();
        for clock in 2..=3 {
            journal
                .append(Edit {
                    id: OpId { clock, device: 1 },
                    dependencies: Default::default(),
                    change: Change::CreateWithText {
                        place: Place::default(),
                        text: format!("Later note {clock}"),
                        tag: None,
                    },
                })
                .unwrap();
            journal.checkpoint().unwrap();
        }

        let history = pin.read(&|| false).unwrap().expect("not stopped");
        assert_eq!(
            history.legacy.len(),
            1,
            "pinned revision must still have its note after reopen and two checkpoints"
        );
        drop(pin);

        // Also verify a pin anchored to a checkpoint slot survives reopen + two checkpoints.
        let checkpoint_pin = journal.pin_graph_history().unwrap();
        drop(journal);

        let mut journal = Journal::<PagedLoroStore>::open(dir.path(), 1).unwrap();
        for clock in 4..=5 {
            journal
                .append(Edit {
                    id: OpId { clock, device: 1 },
                    dependencies: Default::default(),
                    change: Change::CreateWithText {
                        place: Place::default(),
                        text: format!("Later note {clock}"),
                        tag: None,
                    },
                })
                .unwrap();
            journal.checkpoint().unwrap();
        }

        let checkpoint_history = checkpoint_pin
            .read(&|| false)
            .unwrap()
            .expect("not stopped");
        assert_eq!(
            checkpoint_history.legacy.len(),
            3,
            "checkpoint-anchored pin must still match its pinned revision after reopen and two checkpoints"
        );
    }

    #[test]
    fn rc36_maj_b_003_pin_rejects_update_missing_before_preparation() {
        for checkpoint in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let mut journal = Journal::<PagedLoroStore>::open(dir.path(), 1).unwrap();
            for clock in 1..=2 {
                journal
                    .append(Edit {
                        id: OpId { clock, device: 1 },
                        dependencies: Default::default(),
                        change: Change::CreateWithText {
                            place: Place::default(),
                            text: format!("Pinned note {clock}"),
                            tag: None,
                        },
                    })
                    .unwrap();
                if checkpoint && clock == 1 {
                    journal.checkpoint().unwrap();
                }
            }
            let tail = dir.path().join("journal/00000000000000000002.update");
            let parked = dir.path().join("held");
            fs::rename(&tail, &parked).unwrap();
            assert!(
                journal
                    .pin_graph_history()
                    .and_then(|pin| pin.read(&|| false))
                    .is_err()
            );
            fs::rename(parked, tail).unwrap();
            let history = journal
                .pin_graph_history()
                .unwrap()
                .read(&|| false)
                .unwrap()
                .unwrap();
            assert_eq!(history.legacy.len(), 2);
        }
    }

    /// Round 136 C (thread 4943793409): if a journal update file required by a
    /// pin is missing at read time, `GraphHistoryPin::read` returns an error
    /// instead of silently publishing a partial export.
    #[test]
    fn r136_c_pin_with_missing_journal_file_fails_instead_of_publishing() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut journal = Journal::<PagedLoroStore>::open(dir.path(), 1).unwrap();
        for clock in 1..=2 {
            journal
                .append(Edit {
                    id: OpId { clock, device: 1 },
                    dependencies: Default::default(),
                    change: Change::CreateWithText {
                        place: Place::default(),
                        text: format!("Pinned note {clock}"),
                        tag: None,
                    },
                })
                .unwrap();
        }
        let pin = journal.pin_graph_history().unwrap();

        fs::remove_file(dir.path().join("journal/00000000000000000001.update")).unwrap();

        let err = pin
            .read(&|| false)
            .expect_err("pin.read must fail when a required journal update is missing");
        assert!(
            matches!(err, StorageError::Io(ref io_err) if io_err.kind() == io::ErrorKind::NotFound),
            "expected NotFound error, got {err}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_library_opens_again_while_a_starting_program_still_has_its_files() {
        let folder = tempfile::tempdir().unwrap();
        let open = || Journal::<LoroStore>::open(folder.path(), 1);
        let first = open().unwrap();
        assert!(matches!(open(), Err(StorageError::WriterBusy)));
        let inherited = first._writer.0.try_clone().unwrap();
        drop(first);
        open().unwrap();
        drop(inherited);
    }
}
