//! Bounded-store adapter for WrOS library bundles and the four sync authority
//! boundaries.
//!
//! Exports read the durable Loro store and `files/` directory without mutating
//! the live library, and refuse destinations that already exist or sit inside
//! the live library folder.

use std::io;
use std::path::{Component, Path, PathBuf};

use super::PagedBrain;

pub use crate::graph::bundle::{
    AttachmentEntry, AttachmentInventory, AttachmentStatus, AuthorityInventory,
    BUNDLE_FORMAT_VERSION, BlobAvailability, BlobReference, BlobRequirement, BundleError,
    BundleManifest, BundleRecord, CausalFrontier, ConflictSummary, DurableCoverage, ExportOptions,
    ExportReport, FileDigest, ImportCandidate, ImportClassification, ImportOutcome,
    InspectionReport, IsolatedRestorePlan, MediaResolution, MissingBlob, PinnedGeneration,
    RECORD_STREAM_VERSION, RestoreOptions, RestoreReport, UnknownRecordSummary, UnresolvedSummary,
    UpdateSlice, enumerate_required_blobs, enumerate_updates_since, export_library_dir,
    export_replica, export_store_dir, pin_replica, pin_store_dir, plan_isolated_restore,
    resolve_media_inventory, restore_bundle_isolated, validate_and_classify_import,
    validate_bundle, verify_blob_bytes,
};

/// Return `true` when `candidate` is the same path as `root` or sits inside
/// `root`, resolving existing ancestors and normalizing `.` / `..` components.
pub fn path_is_inside(candidate: &Path, root: &Path) -> Result<bool, BundleError> {
    let resolved_root = resolve_path(root)?;
    let resolved_candidate = resolve_path(candidate)?;
    Ok(resolved_candidate == resolved_root || resolved_candidate.starts_with(&resolved_root))
}

fn resolve_path(path: &Path) -> Result<PathBuf, BundleError> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let normalized = normalize_lexical(&absolute);

    // Canonicalize the deepest existing ancestor so symlinks cannot hide an
    // export or restore destination inside a live library.
    let mut existing = normalized.as_path();
    let mut suffix = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            break;
        };
        suffix.push(name.to_os_string());
        let Some(parent) = existing.parent() else {
            break;
        };
        existing = parent;
    }
    let mut base = if existing.exists() {
        existing.canonicalize()?
    } else {
        existing.to_path_buf()
    };
    for part in suffix.into_iter().rev() {
        base.push(part);
    }
    Ok(base)
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !matches!(
                    out.components().next_back(),
                    Some(Component::RootDir | Component::Prefix(_))
                ) {
                    out.pop();
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Export a WrOS bundle from `library_root` after refusing any existing
/// destination or any path equal to or inside `library_root`.
pub fn export_library_dir_checked(
    library_root: &Path,
    destination: &Path,
    options: &ExportOptions,
) -> Result<ExportReport, BundleError> {
    if destination.symlink_metadata().is_ok() {
        return Err(BundleError::DestinationExists(destination.to_owned()));
    }
    if path_is_inside(destination, library_root)? {
        return Err(BundleError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Choose an export folder outside your Commonplace library",
        )));
    }
    export_library_dir(library_root, destination, options)
}

impl PagedBrain {
    /// Export the open Commonplace library to a new WrOS bundle directory.
    ///
    /// Refuses destinations that already exist or lie inside the live library
    /// folder, and leaves missing source blobs non-fatal (reported in
    /// `ExportReport::missing_blobs`).
    pub fn export_wros_bundle(&self, destination: &Path) -> Result<ExportReport, BundleError> {
        let Some(library_root) = self.library_root.as_deref() else {
            return Err(BundleError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Open a Commonplace library before exporting a WrOS bundle",
            )));
        };
        let options = ExportOptions {
            source_device: Some(self.device),
            ..ExportOptions::default()
        };
        export_library_dir_checked(library_root, destination, &options)
    }

    /// Authority boundary 1/4: pin the current committed generation of this
    /// library without reading derived SQLite caches.
    pub fn pin_generation(&self) -> Result<PinnedGeneration, BundleError> {
        if let Some(library_root) = self.library_root.as_deref() {
            pin_store_dir(&library_root.join("store"))
        } else {
            pin_replica(self.journal.replica())
        }
    }

    /// Authority boundary 1/4: enumerate bounded authoritative operations
    /// after `since`.
    pub fn enumerate_updates_since(
        &self,
        since: &CausalFrontier,
        max_bytes: usize,
    ) -> Result<UpdateSlice, BundleError> {
        enumerate_updates_since(self.journal.replica(), since, max_bytes)
    }

    /// Authority boundary 3/4: resolve local SHA-256 media availability for
    /// this library's history.
    pub fn resolve_media_inventory(&self) -> Result<Vec<MediaResolution>, BundleError> {
        let history = self.journal.replica().graph_history()?;
        let files = self.library_root.as_deref().map(|root| root.join("files"));
        resolve_media_inventory(&history, files.as_deref())
    }
}
