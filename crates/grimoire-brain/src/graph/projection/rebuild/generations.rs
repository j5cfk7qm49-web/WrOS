//! Multi-generation cache directory management, atomic activation, reader
//! pinning, retirement, crash cleanup, and disk-space checks.
//!
//! All files live under `<cache_root>/graph-v1/` (distinct from legacy
//! `live.sqlite`):
//! - `ACTIVE`: SHA-256 checked JSON manifest pointing to the active generation.
//! - `generations/gen-<020>.<ext>`: committed immutable cache generations.
//! - `staging/gen-<020>.staging.<ext>`: in-progress rebuild staging files.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::graph::edges::{Direction, EdgeRecord};
use crate::graph::items::{Parent, Placement};
use crate::graph::projection::{
    Cursor, Delta, FactChange, FieldRead, GRAPH_CACHE_SUBDIR, GRAPH_PROJECTION_SCHEMA, IndexStatus,
    ItemRead, Page, Projection, ProjectionError, QueryPage, ReadRevision, ReadStamp,
    ReferenceProjection, ReferenceRead, Revision, SchemaPreview,
};
use crate::graph::query::{CancelHandle, Limits, SavedDefinition};
use crate::graph::taxonomy::TypeId;
use crate::graph::{LibraryId, OperationId};
use crate::library::{Edition, EditionKey};
use crate::model::NodeId;
use crate::review::CardKey;
use crate::storage::sync_directory;

#[cfg(feature = "runtime")]
use crate::graph::projection::{SqliteProjection, SqliteRead};

use super::RebuildError;
use super::journal::read_checked;

mod cache_dir;

use cache_dir::{CacheDirs, Folder, generation_filename, generation_number, staging_filename};

const ACTIVE_MANIFEST: &str = "ACTIVE";
const GENERATIONS_DIR: &str = "generations";
const STAGING_DIR: &str = "staging";
const MANIFEST_SCHEMA: u32 = 1;

/// Monotonically increasing cache generation identifier (1-based).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct GenerationId(pub u64);

/// Serializable representation of [`IndexStatus`] for the `ACTIVE` manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoredIndexStatus {
    Current,
    Updating,
}

impl From<IndexStatus> for StoredIndexStatus {
    fn from(status: IndexStatus) -> Self {
        match status {
            IndexStatus::Current => Self::Current,
            IndexStatus::Updating => Self::Updating,
        }
    }
}

impl From<StoredIndexStatus> for IndexStatus {
    fn from(status: StoredIndexStatus) -> Self {
        match status {
            StoredIndexStatus::Current => Self::Current,
            StoredIndexStatus::Updating => Self::Updating,
        }
    }
}

/// Metadata for a committed cache generation stored inside `ACTIVE`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenerationRecord {
    pub generation: GenerationId,
    pub library: LibraryId,
    pub schema: u32,
    pub frontier: BTreeSet<OperationId>,
    pub filename: String,
    pub status: StoredIndexStatus,
    pub journal_tail: u64,
}

impl GenerationRecord {
    pub fn revision(&self) -> Revision {
        Revision {
            library: self.library,
            frontier: self.frontier.clone(),
            schema: self.schema,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ActiveManifest {
    schema: u32,
    active: GenerationRecord,
    previous: Option<GenerationRecord>,
}

/// Health status of the on-disk graph cache directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CacheHealth {
    Healthy(GenerationRecord),
    Missing,
    Corrupt(String),
    WrongLibrary {
        expected: LibraryId,
        actual: LibraryId,
    },
    WrongSchema {
        expected: u32,
        actual: u32,
    },
    /// `ACTIVE` and its generation file are intact, but the backend has no
    /// data loaded for that generation, so the cache must be rebuilt.
    NeedsRebuild(String),
}

/// Disk-space safety thresholds checked before staging, during growth, and
/// before activation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpaceBudget {
    /// Minimum free bytes that must remain available on the cache filesystem.
    pub min_free_bytes: u64,
    /// Maximum byte size a single staged cache generation is allowed to grow to.
    pub max_staging_bytes: u64,
}

impl Default for SpaceBudget {
    fn default() -> Self {
        Self {
            min_free_bytes: 16 * 1024 * 1024,
            max_staging_bytes: 128 * 1024 * 1024,
        }
    }
}

/// Abstracts free-space inspection so production builds query the OS while
/// tests can deterministically simulate low-space conditions.
pub trait SpaceChecker: Send + Sync {
    fn available_bytes(&self, path: &Path) -> io::Result<u64>;
}

/// Production free-space checker backed by `statvfs` on Linux.
#[derive(Clone, Copy, Debug, Default)]
pub struct OsSpaceChecker;

impl SpaceChecker for OsSpaceChecker {
    fn available_bytes(&self, path: &Path) -> io::Result<u64> {
        os_available_bytes(path)
    }
}

#[cfg(all(feature = "runtime", target_os = "linux"))]
fn os_available_bytes(path: &Path) -> io::Result<u64> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let probe = nearest_existing_ancestor(path);
    let c_path = CString::new(probe.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "interior NUL in cache path"))?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `c_path` is a valid NUL-terminated path and `stat` points to
    // valid writable storage for `libc::statvfs`.
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), stat.as_mut_ptr()) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `statvfs` succeeded and initialized `stat`.
    let stat = unsafe { stat.assume_init() };
    let block_size = if stat.f_frsize > 0 {
        stat.f_frsize
    } else {
        stat.f_bsize
    };
    Ok(stat.f_bavail.saturating_mul(block_size))
}

#[cfg(not(all(feature = "runtime", target_os = "linux")))]
fn os_available_bytes(_path: &Path) -> io::Result<u64> {
    // Non-runtime / non-Linux builds rely on injected `SpaceChecker` instances
    // in tests; report ample headroom by default.
    Ok(u64::MAX / 2)
}

#[cfg(all(feature = "runtime", target_os = "linux"))]
fn nearest_existing_ancestor(path: &Path) -> &Path {
    let mut current = path;
    while !current.exists() {
        let Some(parent) = current.parent() else {
            break;
        };
        if parent.as_os_str().is_empty() {
            break;
        }
        current = parent;
    }
    current
}

/// Checks both free filesystem headroom and the staged file size cap.
pub(crate) fn check_space(
    cache_dir: &Path,
    staged_bytes: u64,
    budget: &SpaceBudget,
    checker: &dyn SpaceChecker,
) -> Result<(), RebuildError> {
    if staged_bytes > budget.max_staging_bytes {
        return Err(RebuildError::StagingBudgetExceeded {
            staged_bytes,
            max_staging_bytes: budget.max_staging_bytes,
        });
    }
    let available = checker.available_bytes(cache_dir)?;
    if available < budget.min_free_bytes {
        return Err(RebuildError::LowSpace {
            available_bytes: available,
            required_bytes: budget.min_free_bytes,
        });
    }
    Ok(())
}

/// Backend abstraction for staging and reading cache generations.
///
/// Session 7 implements this for [`ReferenceBackend`] (always available) and
/// [`SqliteBackend`] (under `feature = "runtime"`, using Session 6's
/// `SqliteProjection` unmodified).
pub trait GenerationBackend: Clone {
    type Read: ReadRevision;
    type Staged;

    fn file_extension(&self) -> &'static str;

    fn create_staging(
        &self,
        generation: GenerationId,
        path: &Path,
        initial: Revision,
    ) -> Result<Self::Staged, RebuildError>;

    fn apply_staging_batch(
        &self,
        staged: &mut Self::Staged,
        delta: &Delta,
    ) -> Result<u64, RebuildError>;

    fn finalize_staging(
        &self,
        generation: GenerationId,
        staged: Self::Staged,
        staging_path: &Path,
        final_path: &Path,
        final_revision: &Revision,
        final_status: IndexStatus,
    ) -> Result<u64, RebuildError>;

    fn open_read(&self, generation: GenerationId, path: &Path) -> Result<Self::Read, RebuildError>;

    fn verify_active_file(
        &self,
        generation: GenerationId,
        path: &Path,
        expected: &GenerationRecord,
    ) -> Result<(), RebuildError>;

    fn remove_generation_files(&self, generation: GenerationId, path: &Path);
}

/// Portable backend backed by Session 6's [`ReferenceProjection`] plus checked
/// on-disk generation marker files so atomic `ACTIVE` swaps, staging cleanup,
/// crash recovery, and file retirement work identically without `runtime`.
#[derive(Clone, Default)]
pub struct ReferenceBackend {
    projections: Arc<Mutex<BTreeMap<GenerationId, ReferenceProjection>>>,
}

impl ReferenceBackend {
    pub fn new() -> Self {
        Self::default()
    }
}

pub struct ReferenceStaged {
    projection: ReferenceProjection,
    approx_bytes: u64,
}

impl GenerationBackend for ReferenceBackend {
    type Read = ReferenceRead;
    type Staged = ReferenceStaged;

    fn file_extension(&self) -> &'static str {
        "ref"
    }

    fn create_staging(
        &self,
        _generation: GenerationId,
        path: &Path,
        initial: Revision,
    ) -> Result<Self::Staged, RebuildError> {
        let mut projection = ReferenceProjection::new(initial.clone());
        projection.set_status(IndexStatus::Updating);
        let marker = serde_json::to_vec(&(initial.library, initial.schema, &initial.frontier))?;
        write_checked(path, &marker)?;
        Ok(ReferenceStaged {
            projection,
            approx_bytes: marker.len() as u64,
        })
    }

    fn apply_staging_batch(
        &self,
        staged: &mut Self::Staged,
        delta: &Delta,
    ) -> Result<u64, RebuildError> {
        staged.projection.apply_staging_delta(delta)?;
        // Track bounded memory/staging growth deterministically.
        staged.approx_bytes = staged
            .approx_bytes
            .saturating_add((delta.changes.len() as u64).saturating_mul(256));
        Ok(staged.approx_bytes)
    }

    fn finalize_staging(
        &self,
        generation: GenerationId,
        mut staged: Self::Staged,
        staging_path: &Path,
        final_path: &Path,
        final_revision: &Revision,
        final_status: IndexStatus,
    ) -> Result<u64, RebuildError> {
        staged.projection.set_status(final_status);
        let read = staged.projection.open_read()?;
        if read.stamp().revision != *final_revision || read.stamp().status != final_status {
            return Err(RebuildError::ValidationFailed(
                "staged reference projection stamp mismatch".into(),
            ));
        }
        drop(read);

        let marker = serde_json::to_vec(&(
            generation,
            final_revision.library,
            final_revision.schema,
            &final_revision.frontier,
            StoredIndexStatus::from(final_status),
        ))?;
        write_checked(staging_path, &marker)?;
        fs::rename(staging_path, final_path)?;
        if let Some(parent) = final_path.parent() {
            sync_directory(parent)?;
        }
        self.projections
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(generation, staged.projection);
        Ok(staged.approx_bytes.max(marker.len() as u64))
    }

    fn open_read(&self, generation: GenerationId, path: &Path) -> Result<Self::Read, RebuildError> {
        let _ = read_checked(path).map_err(|err| {
            RebuildError::CacheCorrupt(format!(
                "generation file {} unreadable: {err}",
                path.display()
            ))
        })?;
        let guard = self
            .projections
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let projection = guard
            .get(&generation)
            .ok_or_else(|| not_loaded(generation))?;
        Ok(projection.open_read()?)
    }

    fn verify_active_file(
        &self,
        generation: GenerationId,
        path: &Path,
        expected: &GenerationRecord,
    ) -> Result<(), RebuildError> {
        let _ = read_checked(path).map_err(|err| {
            RebuildError::CacheCorrupt(format!(
                "active generation file {} failed checksum: {err}",
                path.display()
            ))
        })?;
        let guard = self
            .projections
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // The marker alone holds no facts: a backend without this
        // generation's data can't serve it, so the cache needs a rebuild.
        let projection = guard
            .get(&generation)
            .ok_or_else(|| not_loaded(generation))?;
        let read = projection.open_read()?;
        if read.stamp().revision != expected.revision() {
            return Err(RebuildError::CacheCorrupt(
                "active reference stamp does not match manifest".into(),
            ));
        }
        Ok(())
    }

    fn remove_generation_files(&self, generation: GenerationId, path: &Path) {
        self.projections
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&generation);
        let _ = fs::remove_file(path);
    }
}

fn not_loaded(generation: GenerationId) -> RebuildError {
    RebuildError::NeedsRebuild(format!(
        "reference projection for generation {} is not loaded",
        generation.0
    ))
}

/// Production SQLite backend using Session 6's [`SqliteProjection`] unmodified.
#[cfg(feature = "runtime")]
#[derive(Clone, Copy, Debug, Default)]
pub struct SqliteBackend;

#[cfg(feature = "runtime")]
pub struct SqliteStaged {
    projection: SqliteProjection,
}

#[cfg(feature = "runtime")]
impl GenerationBackend for SqliteBackend {
    type Read = SqliteRead;
    type Staged = SqliteStaged;

    fn file_extension(&self) -> &'static str {
        "sqlite"
    }

    fn create_staging(
        &self,
        _generation: GenerationId,
        path: &Path,
        initial: Revision,
    ) -> Result<Self::Staged, RebuildError> {
        let mut projection = SqliteProjection::open(path, initial)?;
        projection.set_status(IndexStatus::Updating)?;
        Ok(SqliteStaged { projection })
    }

    fn apply_staging_batch(
        &self,
        staged: &mut Self::Staged,
        delta: &Delta,
    ) -> Result<u64, RebuildError> {
        staged.projection.apply_delta(delta)?;
        Ok(sqlite_files_size(staged.projection.db_path()))
    }

    fn finalize_staging(
        &self,
        _generation: GenerationId,
        mut staged: Self::Staged,
        staging_path: &Path,
        final_path: &Path,
        final_revision: &Revision,
        final_status: IndexStatus,
    ) -> Result<u64, RebuildError> {
        staged.projection.set_status(final_status)?;
        {
            let read = staged.projection.open_read()?;
            if read.stamp().revision != *final_revision || read.stamp().status != final_status {
                return Err(RebuildError::ValidationFailed(
                    "staged SQLite projection stamp mismatch".into(),
                ));
            }
        }
        drop(staged);

        // Flush WAL into the main SQLite file and verify integrity before
        // promoting the generation file into `generations/`.
        {
            let conn = rusqlite::Connection::open(staging_path)
                .map_err(|err| RebuildError::ValidationFailed(err.to_string()))?;
            let check: String = conn
                .query_row("PRAGMA quick_check(1);", [], |row| row.get(0))
                .map_err(|err| RebuildError::ValidationFailed(err.to_string()))?;
            if check != "ok" {
                return Err(RebuildError::ValidationFailed(format!(
                    "SQLite quick_check failed: {check}"
                )));
            }
            conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
                .map_err(|err| RebuildError::ValidationFailed(err.to_string()))?;
        }

        // Remove empty sidecars after WAL truncation, sync the main DB file,
        // and atomically move it into `generations/`.
        remove_sqlite_sidecars(staging_path);
        fs::File::open(staging_path)?.sync_all()?;
        let final_size = fs::metadata(staging_path)?.len();
        fs::rename(staging_path, final_path)?;
        if let Some(parent) = final_path.parent() {
            sync_directory(parent)?;
        }
        Ok(final_size)
    }

    fn open_read(
        &self,
        _generation: GenerationId,
        path: &Path,
    ) -> Result<Self::Read, RebuildError> {
        if !path.is_file() {
            return Err(RebuildError::CacheCorrupt(format!(
                "SQLite generation file missing: {}",
                path.display()
            )));
        }
        let conn = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|err| RebuildError::CacheCorrupt(err.to_string()))?;
        let check: String = conn
            .query_row("PRAGMA quick_check(1);", [], |row| row.get(0))
            .map_err(|err| RebuildError::CacheCorrupt(err.to_string()))?;
        if check != "ok" {
            return Err(RebuildError::CacheCorrupt(format!(
                "SQLite generation failed quick_check: {check}"
            )));
        }
        drop(conn);

        // A published generation is only ever read: open the same read-only
        // WAL snapshot `SqliteProjection::open_read` uses, without the writer
        // connection (and its schema set-up transaction) that `open` takes.
        // The caller checks the stamp against `ACTIVE`.
        Ok(SqliteRead::open_published(path)?)
    }

    fn verify_active_file(
        &self,
        generation: GenerationId,
        path: &Path,
        expected: &GenerationRecord,
    ) -> Result<(), RebuildError> {
        let read = self.open_read(generation, path)?;
        if read.stamp().revision != expected.revision() {
            return Err(RebuildError::CacheCorrupt(
                "active SQLite stamp does not match manifest".into(),
            ));
        }
        Ok(())
    }

    fn remove_generation_files(&self, _generation: GenerationId, path: &Path) {
        let _ = fs::remove_file(path);
        remove_sqlite_sidecars(path);
    }
}

#[cfg(feature = "runtime")]
fn sqlite_files_size(path: &Path) -> u64 {
    let mut total = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    for suffix in ["-wal", "-shm"] {
        let mut os = path.as_os_str().to_os_string();
        os.push(suffix);
        total = total.saturating_add(
            fs::metadata(PathBuf::from(os))
                .map(|m| m.len())
                .unwrap_or(0),
        );
    }
    total
}

#[cfg(feature = "runtime")]
fn remove_sqlite_sidecars(path: &Path) {
    for suffix in ["-wal", "-shm"] {
        let mut os = path.as_os_str().to_os_string();
        os.push(suffix);
        let _ = fs::remove_file(PathBuf::from(os));
    }
}

struct TrackedGeneration {
    path: PathBuf,
    readers: usize,
    retired: bool,
}

struct TrackerState<B: GenerationBackend> {
    backend: B,
    /// The open cache folders and the owner lock. Pinned readers keep them
    /// (and so the lock) alive through their lease.
    dirs: Arc<CacheDirs>,
    active: Option<GenerationRecord>,
    next_generation: u64,
    tracked: BTreeMap<GenerationId, TrackedGeneration>,
}

impl<B: GenerationBackend> TrackerState<B> {
    /// Make cache folders that were deleted (or moved away) again.
    ///
    /// Generations in a `generations` folder that is gone are forgotten: their
    /// paths go through a handle that is about to close. Their numbers aren't
    /// used again, so a reader that still has one open can't touch a new one
    /// when it is dropped.
    fn reopen_missing_folders(&mut self, cache_root: &Path) -> Result<(), RebuildError> {
        let Some(dirs) = self.dirs.reopen_missing(cache_root)? else {
            return Ok(());
        };
        // Somebody may have made the folders again and left files in them.
        self.next_generation = self.next_generation.max(first_unused_generation(&dirs)?);
        if !dirs.shares_generations(&self.dirs) {
            self.tracked.clear();
            self.active = None;
        }
        self.dirs = Arc::new(dirs);
        Ok(())
    }
}

/// The lowest number that no cache-named entry in the folders uses, not even
/// one that is kept because it isn't a regular file.
fn first_unused_generation(dirs: &CacheDirs) -> Result<u64, RebuildError> {
    let mut next = 1;
    for folder in [Folder::Staging, Folder::Generations] {
        for name in dirs.names(folder)? {
            if let Some(number) = generation_number(folder, &name) {
                next = next.max(number.saturating_add(1));
            }
        }
    }
    Ok(next)
}

/// Active reader pin guard; when the last reader on a superseded generation
/// drops, the generation's files are automatically retired from disk.
struct GenerationLease<B: GenerationBackend> {
    generation: GenerationId,
    state: Arc<Mutex<TrackerState<B>>>,
}

impl<B: GenerationBackend> Drop for GenerationLease<B> {
    fn drop(&mut self) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let should_remove = if let Some(entry) = guard.tracked.get_mut(&self.generation) {
            entry.readers = entry.readers.saturating_sub(1);
            entry.retired && entry.readers == 0
        } else {
            false
        };
        if should_remove && let Some(entry) = guard.tracked.remove(&self.generation) {
            guard
                .backend
                .remove_generation_files(self.generation, &entry.path);
        }
    }
}

/// A read handle pinned to a specific cache generation. Keeps that generation's
/// files alive on disk until dropped, even after a newer generation activates.
pub struct PinnedRead<B: GenerationBackend> {
    generation: GenerationId,
    read: B::Read,
    _lease: GenerationLease<B>,
}

impl<B: GenerationBackend> PinnedRead<B> {
    pub fn generation(&self) -> GenerationId {
        self.generation
    }
}

impl<B: GenerationBackend> Deref for PinnedRead<B> {
    type Target = B::Read;

    fn deref(&self) -> &Self::Target {
        &self.read
    }
}

impl<B: GenerationBackend> ReadRevision for PinnedRead<B> {
    fn stamp(&self) -> &ReadStamp {
        self.read.stamp()
    }

    fn item(&self, id: NodeId) -> Result<ItemRead, ProjectionError> {
        self.read.item(id)
    }

    fn children(
        &self,
        parent: Parent,
        cursor: Option<&Cursor>,
        count: usize,
    ) -> Result<Page<Placement>, ProjectionError> {
        self.read.children(parent, cursor, count)
    }

    fn connections(
        &self,
        item: NodeId,
        direction: Direction,
        cursor: Option<&Cursor>,
        count: usize,
    ) -> Result<Page<EdgeRecord>, ProjectionError> {
        self.read.connections(item, direction, cursor, count)
    }

    fn effective_types(&self, item: NodeId) -> Result<Vec<TypeId>, ProjectionError> {
        self.read.effective_types(item)
    }

    fn fields(&self, item: NodeId) -> Result<Vec<FieldRead>, ProjectionError> {
        self.read.fields(item)
    }

    fn edition(&self, key: EditionKey) -> Result<Option<Edition>, ProjectionError> {
        self.read.edition(key)
    }

    fn due_cards(
        &self,
        now: i64,
        items: Option<&BTreeSet<NodeId>>,
    ) -> Result<Vec<CardKey>, ProjectionError> {
        self.read.due_cards(now, items)
    }

    fn run_query(
        &self,
        query: &SavedDefinition,
        cursor: Option<&Cursor>,
        limits: Limits,
        cancel: &CancelHandle,
    ) -> Result<QueryPage, ProjectionError> {
        self.read.run_query(query, cursor, limits, cancel)
    }

    fn preview_schema(
        &self,
        proposal: &[FactChange],
        limits: Limits,
        cancel: &CancelHandle,
    ) -> Result<SchemaPreview, ProjectionError> {
        self.read.preview_schema(proposal, limits, cancel)
    }
}

/// An in-progress staged cache generation isolated inside `staging/`.
/// Automatically cleans up its staging file on drop if not activated.
pub(crate) struct StagedGeneration<B: GenerationBackend> {
    pub generation: GenerationId,
    pub staging_path: PathBuf,
    pub final_path: PathBuf,
    pub filename: String,
    pub staged: Option<B::Staged>,
    pub backend: B,
    pub staged_bytes: u64,
    /// The paths above go through these open folders.
    dirs: Arc<CacheDirs>,
}

impl<B: GenerationBackend> StagedGeneration<B> {
    pub fn apply_batch(&mut self, delta: &Delta) -> Result<u64, RebuildError> {
        let staged = self.staged.as_mut().ok_or_else(|| {
            RebuildError::ValidationFailed("staging handle already consumed".into())
        })?;
        self.staged_bytes = self.backend.apply_staging_batch(staged, delta)?;
        Ok(self.staged_bytes)
    }

    pub fn discard(mut self) {
        self.staged.take();
        self.backend
            .remove_generation_files(self.generation, &self.staging_path);
    }
}

impl<B: GenerationBackend> Drop for StagedGeneration<B> {
    fn drop(&mut self) {
        if self.staged.take().is_some() {
            self.backend
                .remove_generation_files(self.generation, &self.staging_path);
        }
    }
}

/// Manages versioned cache generations under `<cache_root>/graph-v1/`.
///
/// Guarantees:
/// - Atomic all-or-nothing activation via SHA-256 checked `ACTIVE` manifest.
/// - Readers pinned to a prior generation continue reading cleanly while a new
///   generation is staged and activated.
/// - Superseded generations are retired once their last reader handle drops.
/// - Restarting after a mid-rebuild crash cleans up `staging/` and orphaned
///   files while leaving the active generation intact.
pub struct GenerationManager<B: GenerationBackend> {
    cache_root: PathBuf,
    root: PathBuf,
    state: Arc<Mutex<TrackerState<B>>>,
}

impl<B: GenerationBackend> GenerationManager<B> {
    /// Open the versioned graph cache under `cache_root` (`<cache_root>/graph-v1/`)
    /// and clean up any interrupted staging files from a prior crash.
    ///
    /// Refuses a `graph-v1`, `generations` or `staging` folder that is a link
    /// ([`RebuildError::UnsafeCacheFolder`]), and a cache that another manager
    /// already owns ([`RebuildError::CacheBusy`]). Clean-up removes only the
    /// regular files the cache itself names; anything else is kept.
    pub fn open(cache_root: &Path, backend: B) -> Result<Self, RebuildError> {
        let root = cache_root.join(GRAPH_CACHE_SUBDIR);
        let dirs = CacheDirs::open(cache_root)?;

        // Clean up any leftover `ACTIVE.new` from an interrupted swap.
        dirs.remove_regular(Folder::Root, &format!("{ACTIVE_MANIFEST}.new"));

        let mut next_generation = first_unused_generation(&dirs)?;

        // Clean up any partial staging files from an interrupted rebuild.
        for name in dirs.names(Folder::Staging)? {
            if generation_number(Folder::Staging, &name).is_some() {
                dirs.remove_regular(Folder::Staging, &name);
            }
        }

        let active = match read_active_manifest(&dirs) {
            Ok(Some(manifest)) => Some(manifest.active),
            Ok(None) | Err(_) => None,
        };

        if let Some(rec) = &active {
            next_generation = next_generation.max(rec.generation.0.saturating_add(1));
        }
        let mut tracked = BTreeMap::new();
        if let Some(rec) = &active {
            tracked.insert(
                rec.generation,
                TrackedGeneration {
                    path: dirs.path(Folder::Generations, &rec.filename),
                    readers: 0,
                    retired: false,
                },
            );
        }

        // Remove orphaned generation files not referenced by `ACTIVE` (e.g.
        // a crash between moving into `generations/` and renaming `ACTIVE`).
        for name in dirs.names(Folder::Generations)? {
            if generation_number(Folder::Generations, &name).is_none() {
                continue;
            }
            let is_active = active.as_ref().is_some_and(|rec| {
                name == rec.filename
                    || name == format!("{}-wal", rec.filename)
                    || name == format!("{}-shm", rec.filename)
            });
            if !is_active {
                dirs.remove_regular(Folder::Generations, &name);
            }
        }

        Ok(Self {
            cache_root: cache_root.to_path_buf(),
            root,
            state: Arc::new(Mutex::new(TrackerState {
                backend,
                dirs: Arc::new(dirs),
                active,
                next_generation,
                tracked,
            })),
        })
    }

    fn dirs(&self) -> Arc<CacheDirs> {
        Arc::clone(
            &self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .dirs,
        )
    }

    /// Root directory of the versioned graph cache (`<cache_root>/graph-v1`).
    pub fn graph_cache_dir(&self) -> &Path {
        &self.root
    }

    pub fn generations_dir(&self) -> PathBuf {
        self.dirs().display_path(Folder::Generations).to_path_buf()
    }

    pub fn staging_dir(&self) -> PathBuf {
        self.dirs().display_path(Folder::Staging).to_path_buf()
    }

    /// Inspect cache health against the on-disk `ACTIVE` manifest and active
    /// generation file.
    pub fn health(&self, expected_library: Option<LibraryId>) -> CacheHealth {
        if !self.root.exists() {
            return CacheHealth::Missing;
        }
        let dirs = self.dirs();
        let manifest = match read_active_manifest(&dirs) {
            Ok(Some(manifest)) => manifest,
            Ok(None) => return CacheHealth::Missing,
            Err(err) => return CacheHealth::Corrupt(err.to_string()),
        };
        let active = manifest.active;
        if active.schema != GRAPH_PROJECTION_SCHEMA {
            return CacheHealth::WrongSchema {
                expected: GRAPH_PROJECTION_SCHEMA,
                actual: active.schema,
            };
        }
        if let Some(expected) = expected_library
            && active.library != expected
        {
            return CacheHealth::WrongLibrary {
                expected,
                actual: active.library,
            };
        }
        let path = dirs.path(Folder::Generations, &active.filename);
        if !path.is_file() {
            return CacheHealth::Corrupt(format!(
                "active generation file {} is missing",
                dirs.display_path(Folder::Generations)
                    .join(&active.filename)
                    .display()
            ));
        }
        let backend = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .backend
            .clone();
        match backend.verify_active_file(active.generation, &path, &active) {
            Ok(()) => {}
            Err(RebuildError::NeedsRebuild(reason)) => return CacheHealth::NeedsRebuild(reason),
            Err(err) => return CacheHealth::Corrupt(err.to_string()),
        }
        CacheHealth::Healthy(active)
    }

    /// Return the currently active generation metadata, if any.
    pub fn active_record(&self) -> Option<GenerationRecord> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active
            .clone()
    }

    /// Open a pinned read handle on the currently active generation.
    pub fn open_read(&self) -> Result<PinnedRead<B>, RebuildError> {
        // The folders stay open until the generation is, because its path goes
        // through their handles.
        let (active, generation, path, backend, _dirs) = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let active = guard
                .active
                .clone()
                .ok_or(RebuildError::NoActiveGeneration)?;
            let path = guard.dirs.path(Folder::Generations, &active.filename);
            let entry =
                guard
                    .tracked
                    .entry(active.generation)
                    .or_insert_with(|| TrackedGeneration {
                        path: path.clone(),
                        readers: 0,
                        retired: false,
                    });
            entry.readers += 1;
            (
                active.clone(),
                active.generation,
                entry.path.clone(),
                guard.backend.clone(),
                Arc::clone(&guard.dirs),
            )
        };

        // Hold the lease across `backend.open_read` so a failed open still
        // retires the generation if it was superseded while opening.
        let lease = GenerationLease {
            generation,
            state: Arc::clone(&self.state),
        };
        let read = backend.open_read(generation, &path)?;
        if read.stamp().revision != active.revision() {
            return Err(RebuildError::CacheCorrupt(format!(
                "generation {} stamp does not match ACTIVE",
                generation.0
            )));
        }
        Ok(PinnedRead {
            generation,
            read,
            _lease: lease,
        })
    }

    /// Number of currently live `PinnedRead` handles on `generation`.
    pub fn active_reader_count(&self, generation: GenerationId) -> usize {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .tracked
            .get(&generation)
            .map_or(0, |entry| entry.readers)
    }

    /// Path to a generation file inside `generations/`.
    pub fn generation_path(&self, filename: &str) -> PathBuf {
        self.generations_dir().join(filename)
    }

    /// Explicitly retire any superseded generations that currently have zero
    /// active readers. Returns how many generations were removed.
    pub fn retire_unused(&self) -> usize {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let to_remove: Vec<GenerationId> = guard
            .tracked
            .iter()
            .filter_map(|(&id, entry)| (entry.retired && entry.readers == 0).then_some(id))
            .collect();
        let mut removed = 0;
        for id in to_remove {
            if let Some(entry) = guard.tracked.remove(&id) {
                guard.backend.remove_generation_files(id, &entry.path);
                removed += 1;
            }
        }
        removed
    }

    /// Start a new staged generation. Cache folders that were deleted since
    /// they were opened are made again first.
    pub(crate) fn begin_staging(
        &self,
        initial: Revision,
        budget: &SpaceBudget,
        space: &dyn SpaceChecker,
    ) -> Result<StagedGeneration<B>, RebuildError> {
        check_space(&self.root, 0, budget, space)?;

        let (generation, backend, dirs) = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.reopen_missing_folders(&self.cache_root)?;
            let gen_id = GenerationId(guard.next_generation);
            guard.next_generation = guard.next_generation.saturating_add(1);
            (gen_id, guard.backend.clone(), Arc::clone(&guard.dirs))
        };

        let ext = backend.file_extension();
        let filename = generation_filename(generation.0, ext);
        let staging_path = dirs.path(Folder::Staging, &staging_filename(generation.0, ext));
        let final_path = dirs.path(Folder::Generations, &filename);
        let staged = backend.create_staging(generation, &staging_path, initial)?;

        Ok(StagedGeneration {
            generation,
            staging_path,
            final_path,
            filename,
            staged: Some(staged),
            backend,
            staged_bytes: 0,
            dirs,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn activate(
        &self,
        mut staged: StagedGeneration<B>,
        final_revision: Revision,
        final_status: IndexStatus,
        journal_tail: u64,
        budget: &SpaceBudget,
        space: &dyn SpaceChecker,
        fail_before_commit: bool,
        fail_manifest_sync: bool,
        base_active_generation: Option<GenerationId>,
        cancel: &crate::graph::query::CancelHandle,
    ) -> Result<GenerationRecord, RebuildError> {
        check_space(&self.root, staged.staged_bytes, budget, space)?;

        let inner = staged.staged.take().ok_or_else(|| {
            RebuildError::ValidationFailed("staging handle already consumed".into())
        })?;
        let final_bytes = match staged.backend.finalize_staging(
            staged.generation,
            inner,
            &staged.staging_path,
            &staged.final_path,
            &final_revision,
            final_status,
        ) {
            Ok(bytes) => bytes,
            Err(err) => {
                staged
                    .backend
                    .remove_generation_files(staged.generation, &staged.staging_path);
                staged
                    .backend
                    .remove_generation_files(staged.generation, &staged.final_path);
                return Err(err);
            }
        };
        if let Err(err) = check_space(&self.root, final_bytes, budget, space) {
            staged
                .backend
                .remove_generation_files(staged.generation, &staged.final_path);
            return Err(err);
        }

        if fail_before_commit {
            staged
                .backend
                .remove_generation_files(staged.generation, &staged.final_path);
            return Err(RebuildError::ActivationAborted(
                "injected pre-commit activation failure".into(),
            ));
        }

        let new_record = GenerationRecord {
            generation: staged.generation,
            library: final_revision.library,
            schema: final_revision.schema,
            frontier: final_revision.frontier,
            filename: staged.filename.clone(),
            status: final_status.into(),
            journal_tail,
        };

        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // `ACTIVE` may only name a file in the `generations` folder beside it.
        if !staged.dirs.shares_generations(&guard.dirs) {
            guard
                .backend
                .remove_generation_files(staged.generation, &staged.final_path);
            return Err(RebuildError::ActivationAborted(
                "the cache folder was replaced during the rebuild".into(),
            ));
        }
        let previous = guard.active.clone();
        // Reject a candidate with a smaller tail only if another generation
        // replaced the active baseline while this rebuild was running. A fresh
        // rebuild started after journal recovery quarantined the newest update
        // still observes the same active generation and must be allowed through.
        if let Some(ref active) = previous
            && Some(active.generation) != base_active_generation
            && journal_tail < active.journal_tail
        {
            guard
                .backend
                .remove_generation_files(staged.generation, &staged.final_path);
            return Err(RebuildError::ActivationAborted(format!(
                "candidate tail {journal_tail} is older than active tail {}",
                active.journal_tail
            )));
        }
        let manifest = ActiveManifest {
            schema: MANIFEST_SCHEMA,
            active: new_record.clone(),
            previous: previous.clone(),
        };
        if cancel.is_cancelled() {
            guard
                .backend
                .remove_generation_files(staged.generation, &staged.final_path);
            return Err(RebuildError::Cancelled);
        }
        let manifest_bytes = serde_json::to_vec(&manifest)?;
        if let Err(err) = replace_checked(
            &guard.dirs.path(Folder::Root, ACTIVE_MANIFEST),
            &manifest_bytes,
        ) {
            // `ACTIVE` still names the previous generation.
            guard
                .backend
                .remove_generation_files(staged.generation, &staged.final_path);
            return Err(err.into());
        }
        // From here `ACTIVE` names the new generation, so its files must stay.
        let synced = if fail_manifest_sync {
            Err(io::Error::other("injected ACTIVE directory sync failure"))
        } else {
            sync_directory(&guard.dirs.folder_path(Folder::Root))
        };
        if let Err(err) = synced {
            // The rename may not survive a crash, so keep the previous
            // generation's files too; reopening removes whichever one
            // `ACTIVE` no longer names.
            guard.tracked.insert(
                new_record.generation,
                TrackedGeneration {
                    path: staged.final_path.clone(),
                    readers: 0,
                    retired: false,
                },
            );
            guard.active = Some(new_record);
            return Err(err.into());
        }

        // Mark prior generation as superseded; retire it immediately if no
        // readers hold a pin, otherwise defer retirement until the last reader
        // drops.
        if let Some(prev) = previous
            && let Some(entry) = guard.tracked.get_mut(&prev.generation)
        {
            entry.retired = true;
            if entry.readers == 0 {
                let removed = guard.tracked.remove(&prev.generation);
                if let Some(removed) = removed {
                    guard
                        .backend
                        .remove_generation_files(prev.generation, &removed.path);
                }
            }
        }

        guard.tracked.insert(
            new_record.generation,
            TrackedGeneration {
                path: staged.final_path.clone(),
                readers: 0,
                retired: false,
            },
        );
        guard.active = Some(new_record.clone());
        Ok(new_record)
    }
}

fn read_active_manifest(dirs: &CacheDirs) -> Result<Option<ActiveManifest>, RebuildError> {
    let path = dirs.path(Folder::Root, ACTIVE_MANIFEST);
    let bytes = match read_checked(&path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(RebuildError::CacheCorrupt(format!(
                "ACTIVE manifest unreadable: {err}"
            )));
        }
    };
    let manifest: ActiveManifest = serde_json::from_slice(&bytes).map_err(|err| {
        RebuildError::CacheCorrupt(format!("ACTIVE manifest JSON invalid: {err}"))
    })?;
    if manifest.schema != MANIFEST_SCHEMA || manifest.active.generation.0 == 0 {
        return Err(RebuildError::CacheCorrupt(
            "ACTIVE manifest schema or generation invalid".into(),
        ));
    }
    // A name in `ACTIVE` is joined to the generations folder and may later be
    // deleted, so it must be exactly the name the cache gives that generation.
    for record in std::iter::once(&manifest.active).chain(manifest.previous.as_ref()) {
        if !is_generation_filename(record) {
            return Err(RebuildError::CacheCorrupt(
                "ACTIVE manifest names a file the cache did not make".into(),
            ));
        }
    }
    Ok(Some(manifest))
}

/// True if `record.filename` is `gen-<generation, 20 digits>.<ext>` with a
/// plain lowercase extension and nothing else.
fn is_generation_filename(record: &GenerationRecord) -> bool {
    let prefix = format!("gen-{:020}.", record.generation.0);
    record.filename.strip_prefix(&prefix).is_some_and(|ext| {
        !ext.is_empty()
            && ext
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    })
}

pub(crate) fn write_checked(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("missing Brain cache directory"))?;
    replace_checked(path, bytes)?;
    sync_directory(parent)
}

/// Write `bytes` with their checksum and rename them over `path`, without
/// syncing the directory. Once this returns `Ok`, `path` holds the new bytes.
fn replace_checked(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = path.with_extension(
        path.extension()
            .map(|ext| format!("{}.new", ext.to_string_lossy()))
            .unwrap_or_else(|| "new".into()),
    );
    if temporary.exists() {
        let _ = fs::remove_file(&temporary);
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    file.write_all(&Sha256::digest(bytes))?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests;
