//! Round 114: CodeRabbit Major findings on PR #250 for Markdown publish.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use grimoire_brain::graph::items::{
    Item, ItemStatus, OrderKey, Parent, Placement, PlacementId, Position,
};
use grimoire_brain::graph::markdown::{
    CreatedFileIdentity, ExportError, ExportOptions, ExportSink, ExportSupplement, FsExportSink,
    INDEX_FILENAME, export_markdown, export_markdown_with_sink, latest_markdown_export,
};
use grimoire_brain::graph::projection::{
    Delta, FactChange, GRAPH_PROJECTION_SCHEMA, ItemRead, Projection, ReferenceProjection, Revision,
};
use grimoire_brain::graph::query::CancelHandle;
use grimoire_brain::graph::{GraphOpId, LibraryId, Lifecycle, OperationId};
use grimoire_brain::model::{NodeId, OpId};
use tempfile::TempDir;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn note(clock: u64) -> NodeId {
    NodeId::Note(OpId { clock, device: 1 })
}

fn op_id(clock: u64) -> OperationId {
    OperationId::Graph(GraphOpId { clock, device: 1 })
}

fn latest_dir(chosen: &Path) -> Result<PathBuf, Box<dyn std::error::Error>> {
    latest_markdown_export(chosen)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "missing LATEST.txt").into())
}

fn projection() -> ReferenceProjection {
    let base = Revision {
        library: LibraryId(114),
        frontier: Default::default(),
        schema: GRAPH_PROJECTION_SCHEMA,
    };
    let mut proj = ReferenceProjection::new(base.clone());
    let mut changes = Vec::new();
    for (rank, (id, body)) in [(note(1), "First Page\nBody one."), (note(2), "Second Page")]
        .into_iter()
        .enumerate()
    {
        changes.push(FactChange::Item(
            id,
            Some(ItemRead {
                status: ItemStatus::Live,
                item: Some(Item {
                    id,
                    lifecycle: Lifecycle::Live,
                    body: body.to_owned(),
                    tokens: Vec::new(),
                }),
            }),
        ));
        let placement = PlacementId::Legacy(id);
        changes.push(FactChange::Placement(
            placement,
            Some(Placement {
                id: placement,
                child: id,
                position: Position {
                    parent: Parent::Root,
                    after: None,
                    order: OrderKey(vec![rank as u64 + 1]),
                },
                lifecycle: Lifecycle::Live,
            }),
        ));
    }
    let to = Revision {
        frontier: [op_id(1)].into(),
        ..base.clone()
    };
    let applied = proj.apply_delta(&Delta {
        from: base,
        to,
        changes,
    });
    assert!(applied.is_ok(), "{applied:?}");
    proj
}

fn leftovers(dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.contains(".staging-")
                || name.contains(".previous-")
                || name.starts_with("LATEST.txt.tmp-")
            {
                names.push(name);
            }
        }
    }
    names
}

/// Finding 4906668802: an existing folder the exporter does not own must never
/// be replaced or have its contents deleted. Repeat exports to a folder the
/// exporter made, and exports to an empty folder, still work.
#[test]
fn r114_export_refuses_a_nonempty_folder_it_does_not_own() -> TestResult {
    let proj = projection();
    let read = proj.open_read()?;
    let cancel = CancelHandle::default();
    let tmp = TempDir::new()?;

    let foreign = tmp.path().join("my-drafts");
    fs::create_dir(&foreign)?;
    fs::write(foreign.join("draft.txt"), b"keep me")?;
    fs::create_dir(foreign.join("chapter"))?;
    fs::write(foreign.join("chapter").join("notes.md"), b"also keep me")?;

    let result = export_markdown(&read, &foreign, &cancel);
    assert!(
        matches!(result, Err(ExportError::InvalidDestination(_))),
        "a foreign folder must be refused: {result:?}"
    );
    assert_eq!(fs::read(foreign.join("draft.txt"))?, b"keep me");
    assert_eq!(
        fs::read(foreign.join("chapter").join("notes.md"))?,
        b"also keep me"
    );
    assert!(latest_markdown_export(&foreign)?.is_none());
    assert!(
        leftovers(tmp.path()).is_empty(),
        "{:?}",
        leftovers(tmp.path())
    );
    assert!(leftovers(&foreign).is_empty(), "{:?}", leftovers(&foreign));

    // An empty existing folder is fine to export into.
    let empty = tmp.path().join("empty");
    fs::create_dir(&empty)?;
    export_markdown(&read, &empty, &cancel)?;
    assert!(latest_dir(&empty)?.join(INDEX_FILENAME).is_file());

    // A folder the exporter made can be exported to again and again.
    let owned = tmp.path().join("export");
    export_markdown(&read, &owned, &cancel)?;
    export_markdown(&read, &owned, &cancel)?;
    assert!(latest_dir(&owned)?.join("first-page.md").is_file());

    // If a writer adds a file to an export folder, the next export leaves
    // it: the marker says the exports are the exporter's, not the folder.
    fs::write(owned.join("stray.txt"), b"scratch")?;
    export_markdown(&read, &owned, &cancel)?;
    assert_eq!(fs::read(owned.join("stray.txt"))?, b"scratch");
    assert!(
        leftovers(tmp.path()).is_empty(),
        "{:?}",
        leftovers(tmp.path())
    );
    assert!(leftovers(&owned).is_empty(), "{:?}", leftovers(&owned));
    Ok(())
}

/// Finding 4906668790: a reader must always see a complete export while it is
/// overwritten, never a missing pointer or missing folder.
#[test]
fn r114_overwrite_keeps_an_export_visible_throughout() -> TestResult {
    let proj = projection();
    let read = proj.open_read()?;
    let cancel = CancelHandle::default();
    let tmp = TempDir::new()?;
    let out = tmp.path().join("export");
    export_markdown(&read, &out, &cancel)?;

    let stop = Arc::new(AtomicBool::new(false));
    let gaps = Arc::new(AtomicUsize::new(0));
    let watcher = {
        let stop = Arc::clone(&stop);
        let gaps = Arc::clone(&gaps);
        let out = out.clone();
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let dir = match latest_markdown_export(&out) {
                    Ok(Some(dir)) => dir,
                    _ => {
                        gaps.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                };
                match dir.join(INDEX_FILENAME).symlink_metadata() {
                    Ok(meta) if meta.is_file() => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        // Only acceptable if LATEST.txt already moved to a newer export.
                        match latest_markdown_export(&out) {
                            Ok(Some(newer)) if newer != dir => {}
                            _ => {
                                gaps.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                    _ => {
                        gaps.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        })
    };
    for _ in 0..300 {
        export_markdown(&read, &out, &cancel)?;
    }
    stop.store(true, Ordering::Relaxed);
    let _ = watcher.join();
    assert_eq!(
        gaps.load(Ordering::Relaxed),
        0,
        "a reader saw no export while it was being replaced"
    );
    assert!(
        leftovers(tmp.path()).is_empty(),
        "{:?}",
        leftovers(tmp.path())
    );
    assert!(leftovers(&out).is_empty(), "{:?}", leftovers(&out));
    Ok(())
}

struct FailFirstWrite;

impl ExportSink for FailFirstWrite {
    fn write_file(
        &mut self,
        _dir: &Path,
        _filename: &str,
        _contents: &[u8],
    ) -> (Option<CreatedFileIdentity>, io::Result<()>) {
        (None, Err(io::Error::other("injected failure")))
    }
}

/// Finding 4906668790 (second half): if the process stopped between moving the
/// old export aside and moving the new one in (legacy swap), the previous
/// export is put back the next time the exporter runs, even if that export
/// then fails.
#[test]
fn r114_interrupted_swap_restores_the_previous_export() -> TestResult {
    let proj = projection();
    let read = proj.open_read()?;
    let cancel = CancelHandle::default();
    let tmp = TempDir::new()?;
    let out = tmp.path().join("export");
    export_markdown(&read, &out, &cancel)?;
    let before = fs::read(latest_dir(&out)?.join("first-page.md"))?;

    // Simulate a stop between the two renames of the legacy fallback path.
    let backup = tmp.path().join(".export.previous-999999-1");
    fs::rename(&out, &backup)?;
    assert!(!out.exists());

    let mut sink = FailFirstWrite;
    let result = export_markdown_with_sink(
        &read,
        &out,
        &ExportOptions::default(),
        &ExportSupplement::default(),
        &cancel,
        &mut sink,
    );
    assert!(matches!(result, Err(ExportError::Io(_))));
    assert_eq!(fs::read(latest_dir(&out)?.join("first-page.md"))?, before);
    assert!(
        leftovers(tmp.path()).is_empty(),
        "{:?}",
        leftovers(tmp.path())
    );
    assert!(leftovers(&out).is_empty(), "{:?}", leftovers(&out));

    // And a normal export still works afterwards.
    let mut sink = FsExportSink;
    export_markdown_with_sink(
        &read,
        &out,
        &ExportOptions::default(),
        &ExportSupplement::default(),
        &cancel,
        &mut sink,
    )?;
    assert!(latest_dir(&out)?.join(INDEX_FILENAME).is_file());
    Ok(())
}
