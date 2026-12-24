//! Session 15: Readable Markdown export for the Brain graph.
//!
//! Exports a pinned [`ReadRevision`] into a fresh staging folder inside the
//! chosen directory, promotes it to the next `export-NNNN` folder, and
//! atomically updates `LATEST.txt` only once every file has been written and
//! synced. Each live item is rendered canonically once with a stable HTML
//! anchor (`NodeId::external_id()`), additional placements become links to the
//! canonical anchor without re-expanding their subtrees, and cyclic links or
//! placements terminate in linear time without expanding every route.

mod filenames;
mod publish;
#[cfg(all(test, feature = "runtime"))]
pub(crate) use publish::test_hooks as publish_test_hooks;
#[cfg(feature = "runtime")]
pub(crate) use publish::{
    has_marked_backup, recover_interrupted_swap, recover_interrupted_swap_matching,
    replaced_after_choice_error,
};
mod render;

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use thiserror::Error;

use crate::graph::Creation;
use crate::graph::projection::{ProjectionError, ReadRevision, Revision};
use crate::graph::query::{CancelHandle, SavedDefinition};
use crate::graph::taxonomy::TagId;
use crate::library::Edition;
use crate::model::NodeId;

pub use filenames::{anchor_id, sanitize_link_label, slugify};
pub use publish::{
    CreatedFileIdentity, DestinationCheck, EXPORT_MARKER, EXPORT_READERS_LOCK, ExpectedFolder,
    ExpectedLatest, ExportConsent, ExportSink, FolderIdentity, FsExportSink, LATEST_FILENAME,
    LatestBeforeExport, LatestMarkdownExport, earlier_export_latest,
    holds_interrupted_export_backup, inspect_export_destination, latest_markdown_export,
    open_latest_markdown_export,
};
pub use render::{INDEX_FILENAME, UNFILED_FILENAME};

/// Configuration for a Markdown export run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportOptions {
    /// Page size used when paginating [`ReadRevision::children`] and
    /// [`ReadRevision::connections`].
    pub page_size: usize,
    /// Whether to export Unfiled items (supplied via [`ExportSupplement::unfiled_roots`])
    /// into `unfiled.md`.
    pub include_unfiled: bool,
    /// Whether to emit an `INDEX.md` table of contents linking exported pages.
    pub include_index: bool,
    /// What `LATEST.txt` must still say when the export publishes, so it
    /// replaces only the earlier export the writer agreed to replace. If it
    /// says anything else, the export fails and `LATEST.txt` is unchanged.
    pub latest_before: LatestBeforeExport,
    /// The exact destination folder identity, `LATEST.txt` value, and named
    /// `export-NNNN` folder identity recorded when the writer chose the folder.
    pub consent: Option<ExportConsent>,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            page_size: 128,
            include_unfiled: true,
            include_index: true,
            latest_before: LatestBeforeExport::Unchecked,
            consent: None,
        }
    }
}

/// Readable source citation and quote evidence attached to a capture item.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceCitation {
    pub title: Option<String>,
    pub author: Option<String>,
    pub issued: Option<String>,
    pub edition: Option<String>,
    pub locator: Option<String>,
    pub quote: Option<String>,
    pub unavailable_reason: Option<String>,
}

impl SourceCitation {
    /// Build readable citation details from a Library [`Edition`].
    pub fn from_edition(edition: &Edition) -> Self {
        let title = edition.title().trim();
        let author = edition.author();
        let author = author.trim();
        let label = edition.label.trim();
        Self {
            title: (!title.is_empty()).then(|| title.to_owned()),
            author: (!author.is_empty()).then(|| author.to_owned()),
            issued: edition.year().map(|year| year.to_string()),
            edition: (!label.is_empty()).then(|| label.to_owned()),
            locator: None,
            quote: None,
            unavailable_reason: None,
        }
    }
}

/// Optional supplemental metadata not exposed directly by [`ReadRevision`].
///
/// Keeping this separate allows Session 15 to render Unfiled items, named
/// relationship labels, tags, source citations/quotes, saved queries, and
/// last-known titles for deleted targets without altering shared projection
/// contracts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportSupplement {
    /// Unfiled root items to export into `unfiled.md` along with their child outlines.
    pub unfiled_roots: Vec<NodeId>,
    /// Human-readable labels for named relationship kinds (`EdgeKind::Named`).
    pub named_kinds: BTreeMap<Creation, String>,
    /// Explicit tags assigned to each item.
    pub tags: BTreeMap<NodeId, Vec<TagId>>,
    /// Source citation and quote details for reader captures.
    pub sources: BTreeMap<NodeId, SourceCitation>,
    /// Saved query definitions attached to items.
    pub saved_queries: BTreeMap<NodeId, SavedDefinition>,
    /// Last-known titles for unavailable (deleted/pending/missing) targets.
    pub last_known_titles: BTreeMap<NodeId, String>,
}

/// Summary of one Markdown file produced during an export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportedFile {
    pub filename: String,
    pub root: Option<NodeId>,
    pub is_unfiled: bool,
    pub canonical_items: usize,
}

/// Completion report returned by a successful Markdown export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportReport {
    pub revision: Revision,
    /// Path to the published versioned export folder (e.g. `<chosen>/export-0001`).
    pub published_dir: PathBuf,
    pub files: Vec<ExportedFile>,
    pub canonical_items: usize,
    pub shared_references: usize,
    pub unfiled_items: usize,
    pub edges_rendered: usize,
    pub unresolved_targets: usize,
    pub cycles_broken: usize,
    /// Set when projection-side unfiled-note discovery failed while root pages
    /// and caller-supplied unfiled roots were still exported.
    pub unfiled_discovery_error: Option<String>,
}

/// Errors that can halt a Markdown export before publication.
#[derive(Debug, Error)]
pub enum ExportError {
    #[error("Markdown export was cancelled")]
    Cancelled,
    #[error(transparent)]
    Projection(ProjectionError),
    #[error("Markdown export I/O failed: {0}")]
    Io(#[from] io::Error),
    #[error("Invalid Markdown export destination: {0}")]
    InvalidDestination(String),
}

impl ExportError {
    /// Whether this error indicates that another export arrived or replaced
    /// the destination after the writer chose it.
    pub fn is_replaced_after_choice(&self) -> bool {
        matches!(self, Self::InvalidDestination(msg) if msg.contains(publish::REPLACED_AFTER_CHOICE_HINT))
    }
}

/// Export a pinned [`ReadRevision`] to `output_dir` using default options and
/// no supplemental metadata.
pub fn export_markdown<R: ReadRevision>(
    read: &R,
    output_dir: &Path,
    cancel: &CancelHandle,
) -> Result<ExportReport, ExportError> {
    export_markdown_with_options(
        read,
        output_dir,
        &ExportOptions::default(),
        &ExportSupplement::default(),
        cancel,
    )
}

/// Export a pinned [`ReadRevision`] to `output_dir` with explicit options and
/// supplemental metadata.
pub fn export_markdown_with_options<R: ReadRevision>(
    read: &R,
    output_dir: &Path,
    options: &ExportOptions,
    supplement: &ExportSupplement,
    cancel: &CancelHandle,
) -> Result<ExportReport, ExportError> {
    export_markdown_with_options_tracking_commit(
        read, output_dir, options, supplement, cancel, None,
    )
}

/// Like [`export_markdown_with_options`], setting `committing` to `true` right
/// before the atomic `LATEST.txt` rename (the commit point).
pub fn export_markdown_with_options_tracking_commit<R: ReadRevision>(
    read: &R,
    output_dir: &Path,
    options: &ExportOptions,
    supplement: &ExportSupplement,
    cancel: &CancelHandle,
    committing: Option<&AtomicBool>,
) -> Result<ExportReport, ExportError> {
    let mut sink = FsExportSink;
    export_markdown_with_sink_tracking_commit(
        read, output_dir, options, supplement, cancel, committing, &mut sink,
    )
}

/// Export a pinned [`ReadRevision`] to `output_dir` using a caller-supplied
/// [`ExportSink`].
///
/// Writes every rendered file into a fresh staging folder inside `output_dir`,
/// promotes it to the next `export-NNNN` folder, and atomically replaces
/// `LATEST.txt` only after every file write succeeds and cancellation has not
/// been requested. On cancellation or write failure, the staging directory is
/// removed and any prior complete export in `output_dir` remains available and
/// unchanged.
///
/// A successful [`ExportSink::write_file`] call must write and sync the
/// supplied contents to the requested file in the staging directory.
pub fn export_markdown_with_sink<R: ReadRevision, S: ExportSink>(
    read: &R,
    output_dir: &Path,
    options: &ExportOptions,
    supplement: &ExportSupplement,
    cancel: &CancelHandle,
    sink: &mut S,
) -> Result<ExportReport, ExportError> {
    export_markdown_with_sink_tracking_commit(
        read, output_dir, options, supplement, cancel, None, sink,
    )
}

fn export_markdown_with_sink_tracking_commit<R: ReadRevision, S: ExportSink>(
    read: &R,
    output_dir: &Path,
    options: &ExportOptions,
    supplement: &ExportSupplement,
    cancel: &CancelHandle,
    committing: Option<&AtomicBool>,
    sink: &mut S,
) -> Result<ExportReport, ExportError> {
    if cancel.is_cancelled() {
        return Err(ExportError::Cancelled);
    }

    let revision = read.stamp().revision.clone();
    let rendered = render::render_revision(read, options, supplement, cancel)?;

    let mut staging =
        publish::StagingDir::create_for_with_consent(output_dir, options.consent.clone())?
            .expecting(options.latest_before.clone());
    for file in &rendered.files {
        if cancel.is_cancelled() {
            return Err(ExportError::Cancelled);
        }
        staging.write_file(sink, &file.filename, file.contents.as_bytes())?;
        let staged_file = staging.path().join(&file.filename);
        let meta = std::fs::symlink_metadata(&staged_file).map_err(|err| {
            if err.kind() == io::ErrorKind::NotFound {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("export sink did not write staged file '{}'", file.filename),
                )
            } else {
                err
            }
        })?;
        if !meta.file_type().is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "export sink did not write regular staged file '{}'",
                    file.filename
                ),
            )
            .into());
        }
    }

    let published_dir = staging.publish_tracking_commit(cancel, committing)?;

    let files = rendered
        .files
        .into_iter()
        .map(|file| ExportedFile {
            filename: file.filename,
            root: file.root,
            is_unfiled: file.is_unfiled,
            canonical_items: file.canonical_items,
        })
        .collect();

    Ok(ExportReport {
        revision,
        published_dir,
        files,
        canonical_items: rendered.stats.canonical_items,
        shared_references: rendered.stats.shared_references,
        unfiled_items: rendered.stats.unfiled_items,
        edges_rendered: rendered.stats.edges_rendered,
        unresolved_targets: rendered.stats.unresolved_targets,
        cycles_broken: rendered.stats.cycles_broken,
        unfiled_discovery_error: rendered.stats.unfiled_discovery_error,
    })
}

#[cfg(test)]
mod rc36_tests {
    use super::*;
    use crate::graph::LibraryId;
    use crate::graph::projection::{Projection, ReferenceProjection};
    use std::collections::BTreeSet;

    struct NoOpSink;

    impl ExportSink for NoOpSink {
        fn write_file(
            &mut self,
            _dir: &Path,
            _filename: &str,
            _contents: &[u8],
        ) -> (Option<CreatedFileIdentity>, io::Result<()>) {
            (None, Ok(()))
        }
    }

    #[test]
    fn rc36_cr250_066() {
        let dir = tempfile::tempdir().expect("tempdir");
        let projection = ReferenceProjection::new(Revision {
            library: LibraryId(1),
            frontier: BTreeSet::new(),
            schema: 1,
        });
        let read = projection.open_read().expect("open_read");
        let cancel = CancelHandle::default();
        let mut sink = NoOpSink;

        let res = export_markdown_with_sink(
            &read,
            dir.path(),
            &ExportOptions::default(),
            &ExportSupplement::default(),
            &cancel,
            &mut sink,
        );
        assert!(
            res.is_err(),
            "publishing a stage missing files reported by ExportSink must fail, got {res:?}"
        );
        assert!(
            latest_markdown_export(dir.path())
                .expect("read latest")
                .is_none(),
            "no export should be published when sink skipped writing files"
        );
    }

    #[test]
    fn rc36_cr250_065() {
        use crate::graph::Lifecycle;
        use crate::graph::items::{Item, ItemStatus};
        use crate::graph::projection::{Delta, FactChange, GRAPH_PROJECTION_SCHEMA, ItemRead};
        use crate::graph::{GraphOpId, OperationId};
        use crate::model::OpId;

        let dir = tempfile::tempdir().expect("tempdir");
        let note_id = NodeId::Note(OpId {
            clock: 1,
            device: 1,
        });
        let base_rev = Revision {
            library: LibraryId(1),
            frontier: BTreeSet::new(),
            schema: GRAPH_PROJECTION_SCHEMA,
        };
        let next_rev = Revision {
            library: LibraryId(1),
            frontier: [OperationId::Graph(GraphOpId {
                clock: 1,
                device: 1,
            })]
            .into_iter()
            .collect(),
            schema: GRAPH_PROJECTION_SCHEMA,
        };
        let mut projection = ReferenceProjection::new(base_rev.clone());
        let delta = Delta {
            from: base_rev,
            to: next_rev,
            changes: vec![FactChange::Item(
                note_id,
                Some(ItemRead {
                    status: ItemStatus::Live,
                    item: Some(Item {
                        id: note_id,
                        lifecycle: Lifecycle::Live,
                        body: "Unplaced note body".to_owned(),
                        tokens: Vec::new(),
                    }),
                }),
            )],
        };
        projection.apply_delta(&delta).expect("apply delta");
        let read = projection.open_read().expect("open_read");
        let cancel = CancelHandle::default();

        let report = export_markdown(&read, dir.path(), &cancel).expect("export_markdown");
        assert!(
            report
                .files
                .iter()
                .any(|f| f.is_unfiled && f.filename == UNFILED_FILENAME),
            "default export must include unfiled.md for live unplaced notes, got {:?}",
            report.files
        );
        assert_eq!(report.unfiled_items, 1);
        let unfiled = std::fs::read_to_string(report.published_dir.join(UNFILED_FILENAME))
            .expect("read unfiled.md");
        assert!(
            unfiled.contains("Unplaced note body"),
            "unfiled.md must contain the note body:\n{unfiled}"
        );

        let opt_out = export_markdown_with_options(
            &read,
            dir.path(),
            &ExportOptions {
                include_unfiled: false,
                ..ExportOptions::default()
            },
            &ExportSupplement::default(),
            &cancel,
        )
        .expect("export with include_unfiled: false");
        assert!(
            opt_out.files.iter().all(|f| !f.is_unfiled),
            "include_unfiled: false must still omit unfiled.md"
        );
    }
}
