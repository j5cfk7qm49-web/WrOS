//! Session 16: Versioned WrOS library export, isolated restore, and the
//! authority boundary for later sync.
//!
//! # What a WrOS bundle carries
//!
//! A WrOS bundle is a self-contained, versioned directory representing one
//! pinned durable generation of a Brain library:
//!
//! - **`authority/checkpoint.snapshot`** (and optional `checkpoint.pending`):
//!   the verified Loro checkpoint preserving full causal history, legacy v1
//!   edits, graph command envelopes, tombstones, causal alternatives, aliases,
//!   Library editions, persisted card IDs, and append-only Review history.
//! - **`records.ndjson`**: a streaming newline-delimited interchange log of
//!   versioned WrOS records (`legacy_edit`, `graph_command`, plus forward-
//!   compatible unknown versioned records) hashed and cross-checked against the
//!   Loro checkpoint.
//! - **`blobs/<sha256>`**: available content-addressed source media blobs,
//!   verified by SHA-256 on export and restore; absent blobs are recorded in
//!   the attachment inventory by hash so graph records remain usable offline.
//! - **`manifest.json` + `manifest.sha256` + `COMPLETE`**: versioned inventory,
//!   causal frontier, checksums, and atomic publication marker.
//!
//! Derived SQLite caches (`live.sqlite`, `graph-v1/projection.sqlite`),
//! readable copies, UI settings, credentials, keys, local reader positions, and
//! the exporting `device-id` are excluded from the export.
//!
//! # Authority boundary for later sync
//!
//! This module marks and exposes the four authority boundaries for future Drive
//! sync and recovery-phrase work (without implementing transport, encryption,
//! or recovery phrases here):
//!
//! 1. **Pin and enumerate** ([`authority::PinnedGeneration`],
//!    [`authority::pin_replica`], [`authority::pin_store_dir`],
//!    [`authority::enumerate_updates_since`]).
//! 2. **Validate and import** ([`authority::ImportCandidate`],
//!    [`authority::ImportOutcome`], [`authority::validate_and_classify_import`]).
//! 3. **Resolve media** ([`authority::BlobRequirement`],
//!    [`authority::enumerate_required_blobs`], [`authority::verify_blob_bytes`],
//!    [`authority::resolve_media_inventory`]).
//! 4. **Restore in isolation** ([`restore::validate_bundle`],
//!    [`restore::restore_bundle_isolated`], [`authority::plan_isolated_restore`]).

use std::io;
use std::path::PathBuf;

use thiserror::Error;

use crate::graph::LibraryId;
use crate::graph::publication::GraphError;
use crate::model::ModelError;
use crate::replica::StoreError;
use crate::storage::StorageError;

pub mod authority;
pub mod export;
pub mod format;
pub mod restore;

pub use authority::{
    BlobAvailability, BlobReference, BlobRequirement, CausalFrontier, DurableCoverage,
    ImportCandidate, ImportClassification, ImportOutcome, IsolatedRestorePlan, MediaResolution,
    PinnedGeneration, UpdateSlice, checkpoint_receipt_sha256, enumerate_required_blobs,
    enumerate_updates_since, pin_replica, pin_store_dir, plan_isolated_restore,
    resolve_media_inventory, validate_and_classify_import, verify_blob_bytes,
};
pub use export::{
    ExportOptions, ExportReport, export_library_dir, export_replica, export_store_dir,
};
pub use format::{
    AttachmentEntry, AttachmentInventory, AttachmentStatus, AuthorityInventory,
    BUNDLE_FORMAT_VERSION, BundleManifest, BundleRecord, FileDigest, MissingBlob,
    RECORD_STREAM_VERSION, UnknownRecordSummary,
};
pub use restore::{
    ConflictSummary, InspectionReport, RestoreOptions, RestoreReport, UnresolvedSummary,
    restore_bundle_isolated, validate_bundle,
};

#[derive(Debug, Error)]
pub enum BundleError {
    #[error("Bundle export was interrupted or incomplete at {0}")]
    InterruptedExport(PathBuf),
    #[error("Unsupported WrOS bundle format version {0}")]
    UnsupportedFormatVersion(u32),
    #[error("Unsupported WrOS record stream version {0}")]
    UnsupportedRecordStreamVersion(u32),
    #[error("Unsupported Brain graph envelope version {0}")]
    UnsupportedEnvelopeVersion(u32),
    #[error("Unsupported WrOS record version {version} for kind '{kind}'")]
    UnsupportedRecordVersion { kind: String, version: u32 },
    #[error("Invalid WrOS bundle inventory: {0}")]
    BadInventory(String),
    #[error("Checksum mismatch for '{path}': expected {expected}, got {actual}")]
    ChecksumMismatch {
        path: String,
        expected: String,
        actual: String,
    },
    #[error("Missing required attachment blobs ({count})")]
    MissingBlobs { count: usize, hashes: Vec<String> },
    #[error("Library ID mismatch: expected {expected:?}, found {found:?}")]
    LibraryIdMismatch {
        expected: Option<LibraryId>,
        found: Option<LibraryId>,
    },
    #[error("Isolated restore destination already exists or is not empty: {0}")]
    DestinationNotIsolated(PathBuf),
    #[error("Bundle export destination already exists: {0}")]
    DestinationExists(PathBuf),
    #[error("Restored library must use a fresh device ID different from the source device ({0})")]
    ReusedDeviceId(u64),
    #[error("Invalid device ID: 0 is reserved")]
    InvalidDeviceId,
    #[error("Unsupported replication engine '{0}' for WrOS bundle")]
    UnsupportedEngine(String),
    #[error("Bundle I/O failed: {0}")]
    Io(#[from] io::Error),
    #[error("Bundle JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error(transparent)]
    Graph(#[from] GraphError),
    #[error("Brain model error: {0:?}")]
    Model(ModelError),
}

impl From<ModelError> for BundleError {
    fn from(error: ModelError) -> Self {
        Self::Model(error)
    }
}
