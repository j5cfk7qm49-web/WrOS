//! Round 128: versioned export-NNNN + atomic LATEST.txt layout tests (PR #250, finding 4906668790).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use grimoire_brain::graph::items::{
    Item, ItemStatus, OrderKey, Parent, Placement, PlacementId, Position,
};
use grimoire_brain::graph::markdown::{
    CreatedFileIdentity, EXPORT_MARKER, EXPORT_READERS_LOCK, ExportError, ExportOptions,
    ExportSink, ExportSupplement, FsExportSink, INDEX_FILENAME, LATEST_FILENAME, export_markdown,
    export_markdown_with_sink, latest_markdown_export, open_latest_markdown_export,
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

fn projection(body_one: &str, body_two: &str) -> ReferenceProjection {
    let base = Revision {
        library: LibraryId(128),
        frontier: Default::default(),
        schema: GRAPH_PROJECTION_SCHEMA,
    };
    let mut proj = ReferenceProjection::new(base.clone());
    let mut changes = Vec::new();
    for (rank, (id, body)) in [(note(1), body_one), (note(2), body_two)]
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

fn snapshot_tree(root: &Path) -> io::Result<BTreeMap<String, Vec<u8>>> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) -> io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let rel = path
                .strip_prefix(base)
                .map_err(io::Error::other)?
                .to_string_lossy()
                .into_owned();
            if entry.file_type()?.is_dir() {
                walk(base, &path, out)?;
            } else {
                out.insert(rel, fs::read(&path)?);
            }
        }
        Ok(())
    }
    let mut files = BTreeMap::new();
    walk(root, root, &mut files)?;
    Ok(files)
}

/// Concurrent reader repeatedly opens the latest export and lists the folder
/// it names during 100 overwrites (without relying on renameat2). It must
/// never see a missing LATEST.txt, a missing folder, or an incomplete folder,
/// even when an export publishes and cleans up while it reads.
#[test]
fn r128_concurrent_reader_never_sees_gap_or_partial_export() -> TestResult {
    let proj = projection("First Page\nBody one.", "Second Page\nBody two.");
    let read = proj.open_read()?;
    let cancel = CancelHandle::default();
    let tmp = TempDir::new()?;
    let out = tmp.path().join("export");

    let initial = export_markdown(&read, &out, &cancel)?;
    assert_eq!(initial.published_dir, out.join("export-0001"));
    assert_eq!(latest_markdown_export(&out)?, Some(initial.published_dir));

    let expected: BTreeSet<String> = [INDEX_FILENAME, "first-page.md", "second-page.md"]
        .into_iter()
        .map(str::to_owned)
        .collect();

    let stop = Arc::new(AtomicBool::new(false));
    let missing_latest = Arc::new(AtomicUsize::new(0));
    let missing_dir = Arc::new(AtomicUsize::new(0));
    let incomplete_dir = Arc::new(AtomicUsize::new(0));
    let successful_reads = Arc::new(AtomicUsize::new(0));

    let reader = {
        let stop = Arc::clone(&stop);
        let missing_latest = Arc::clone(&missing_latest);
        let missing_dir = Arc::clone(&missing_dir);
        let incomplete_dir = Arc::clone(&incomplete_dir);
        let successful_reads = Arc::clone(&successful_reads);
        let out = out.clone();
        let expected = expected.clone();
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                // The reader holds the export open while it lists it, so a
                // concurrent export's cleanup must leave this folder alone.
                let held = match open_latest_markdown_export(&out) {
                    Ok(Some(held)) => held,
                    _ => {
                        missing_latest.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                };
                match fs::read_dir(held.path()) {
                    Ok(entries) => {
                        let names: BTreeSet<String> = entries
                            .flatten()
                            .map(|e| e.file_name().to_string_lossy().into_owned())
                            .collect();
                        if expected.is_subset(&names) {
                            successful_reads.fetch_add(1, Ordering::Relaxed);
                        } else {
                            incomplete_dir.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    Err(_) => {
                        missing_dir.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        })
    };

    for _ in 0..100 {
        export_markdown(&read, &out, &cancel)?;
    }
    stop.store(true, Ordering::Relaxed);
    let _ = reader.join();

    assert_eq!(missing_latest.load(Ordering::Relaxed), 0);
    assert_eq!(missing_dir.load(Ordering::Relaxed), 0);
    assert_eq!(incomplete_dir.load(Ordering::Relaxed), 0);
    assert!(
        successful_reads.load(Ordering::Relaxed) > 0,
        "reader thread should complete at least one full check"
    );

    // Cleanup skips older folders while the reader holds one, so they may
    // remain until an export runs with no reader.
    export_markdown(&read, &out, &cancel)?;
    let final_dir = latest_markdown_export(&out)?.ok_or("expected LATEST.txt")?;
    assert_eq!(final_dir, out.join("export-0102"));
    assert!(final_dir.is_dir());
    // Only the marker, the readers lock, LATEST.txt, and export-0102 remain.
    let top_entries: BTreeSet<String> = fs::read_dir(&out)?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        top_entries,
        BTreeSet::from([
            EXPORT_MARKER.to_owned(),
            EXPORT_READERS_LOCK.to_owned(),
            LATEST_FILENAME.to_owned(),
            "export-0102".to_owned(),
        ])
    );
    Ok(())
}

struct CancelAfterFirstWrite {
    writes: usize,
    cancel: CancelHandle,
    inner: FsExportSink,
}

impl ExportSink for CancelAfterFirstWrite {
    fn write_file(
        &mut self,
        dir: &Path,
        filename: &str,
        contents: &[u8],
    ) -> (Option<CreatedFileIdentity>, io::Result<()>) {
        let (created, res) = self.inner.write_file(dir, filename, contents);
        if let Err(err) = res {
            return (created, Err(err));
        }
        self.writes += 1;
        if self.writes == 1 {
            self.cancel.cancel();
        }
        (created, Ok(()))
    }
}

struct FailOnSecondWrite {
    writes: usize,
    inner: FsExportSink,
}

impl ExportSink for FailOnSecondWrite {
    fn write_file(
        &mut self,
        dir: &Path,
        filename: &str,
        contents: &[u8],
    ) -> (Option<CreatedFileIdentity>, io::Result<()>) {
        self.writes += 1;
        if self.writes == 2 {
            return (
                None,
                Err(io::Error::other("injected write error during step 3")),
            );
        }
        self.inner.write_file(dir, filename, contents)
    }
}

/// Cancellation and a write failure during step 3 leave the entire chosen
/// folder byte-for-byte unchanged (no stray staging dirs, marker untouched,
/// LATEST.txt untouched, active export-NNNN untouched).
#[test]
fn r128_step3_cancel_and_write_failure_leave_chosen_folder_byte_identical() -> TestResult {
    let proj_v1 = projection("First Page\nV1.", "Second Page\nV1.");
    let proj_v2 = projection("First Page\nV2.", "Second Page\nV2.");
    let read_v1 = proj_v1.open_read()?;
    let read_v2 = proj_v2.open_read()?;
    let ok_cancel = CancelHandle::default();
    let tmp = TempDir::new()?;
    let out = tmp.path().join("export");

    export_markdown(&read_v1, &out, &ok_cancel)?;
    let before = snapshot_tree(&out)?;

    // Cancel during step 3 after first file write.
    let mid_cancel = CancelHandle::default();
    let mut cancel_sink = CancelAfterFirstWrite {
        writes: 0,
        cancel: mid_cancel.clone(),
        inner: FsExportSink,
    };
    let cancelled = export_markdown_with_sink(
        &read_v2,
        &out,
        &ExportOptions::default(),
        &ExportSupplement::default(),
        &mid_cancel,
        &mut cancel_sink,
    );
    assert!(matches!(cancelled, Err(ExportError::Cancelled)));
    assert_eq!(snapshot_tree(&out)?, before);

    // Write failure during step 3 on second file write.
    let mut fail_sink = FailOnSecondWrite {
        writes: 0,
        inner: FsExportSink,
    };
    let failed = export_markdown_with_sink(
        &read_v2,
        &out,
        &ExportOptions::default(),
        &ExportSupplement::default(),
        &ok_cancel,
        &mut fail_sink,
    );
    assert!(matches!(failed, Err(ExportError::Io(_))));
    assert_eq!(snapshot_tree(&out)?, before);
    Ok(())
}

/// An old flat export (marker + top-level .md files, no LATEST.txt) migrates
/// cleanly: after one export, LATEST.txt names a complete export-0001 folder.
/// The old top-level files stay, because the same folder shape is left by a
/// cancelled first export whose pages the writer saved there (4941105835).
#[test]
fn r128_old_flat_export_migrates_and_keeps_legacy_files() -> TestResult {
    let proj = projection("First Page\nNew.", "Second Page\nNew.");
    let read = proj.open_read()?;
    let cancel = CancelHandle::default();
    let tmp = TempDir::new()?;
    let out = tmp.path().join("legacy");

    fs::create_dir(&out)?;
    fs::write(
        out.join(EXPORT_MARKER),
        b"This folder is a WrOS Brain Markdown export.\n",
    )?;
    fs::write(out.join(INDEX_FILENAME), b"# Old flat index\n")?;
    fs::write(out.join("old-flat-page.md"), b"# Old flat page\n")?;
    assert!(latest_markdown_export(&out)?.is_none());

    let report = export_markdown(&read, &out, &cancel)?;
    let latest = latest_markdown_export(&out)?.ok_or("expected LATEST.txt after migration")?;
    assert_eq!(report.published_dir, latest);
    assert_eq!(latest, out.join("export-0001"));
    assert!(latest.join(INDEX_FILENAME).is_file());
    assert!(latest.join("first-page.md").is_file());
    assert!(latest.join("second-page.md").is_file());

    // Old top-level flat files stay beside the marker, LATEST.txt, and export-0001.
    assert_eq!(fs::read(out.join(INDEX_FILENAME))?, b"# Old flat index\n");
    assert_eq!(
        fs::read(out.join("old-flat-page.md"))?,
        b"# Old flat page\n"
    );
    assert!(out.join(EXPORT_MARKER).is_file());
    assert!(out.join(LATEST_FILENAME).is_file());
    Ok(())
}

/// Stale leftovers from stopped exports (orphan export-NNNN, .staging-*,
/// LATEST.txt.tmp-*) are cleaned up by the next successful export, and export
/// numbering expands past 4 digits when needed.
#[test]
fn r128_leftovers_cleaned_and_numbering_widens_past_9999() -> TestResult {
    let proj = projection("First Page", "Second Page");
    let read = proj.open_read()?;
    let cancel = CancelHandle::default();
    let tmp = TempDir::new()?;
    let out = tmp.path().join("export");

    export_markdown(&read, &out, &cancel)?;
    // Plant leftovers simulating stopped exports, including export-9999. A
    // folder the exporter made carries its own folder marker.
    fs::create_dir(out.join("export-9999"))?;
    fs::write(out.join("export-9999").join("orphan.md"), b"orphan")?;
    fs::write(
        out.join("export-9999").join(".wros-markdown-export-folder"),
        b"marker",
    )?;
    fs::create_dir(out.join(".staging-4294967294-1"))?;
    fs::write(
        out.join(".staging-4294967294-1")
            .join(".wros-markdown-export-folder"),
        b"marker",
    )?;
    fs::write(
        out.join("export-9999")
            .join(".wros-latest.tmp-4294967294-2"),
        b"export-9999\n",
    )?;
    fs::write(out.join("LATEST.txt.tmp-4294967294-2"), b"export-9999\n")?;

    let report = export_markdown(&read, &out, &cancel)?;
    assert_eq!(report.published_dir, out.join("export-10000"));
    assert_eq!(
        latest_markdown_export(&out)?,
        Some(out.join("export-10000"))
    );
    assert!(!out.join("export-0001").exists());
    assert!(!out.join("export-9999").exists());
    assert!(!out.join(".staging-4294967294-1").exists());
    assert!(out.join("LATEST.txt.tmp-4294967294-2").is_file());
    Ok(())
}

/// `latest_markdown_export` refuses `../x`, `a/b`, absolute paths, and any
/// value that is not a plain `export-NNNN` folder name.
#[test]
fn r128_latest_markdown_export_refuses_unsafe_pointer_names() -> TestResult {
    let tmp = TempDir::new()?;
    let out = tmp.path().join("export");
    fs::create_dir(&out)?;

    // Missing LATEST.txt returns Ok(None).
    assert_eq!(latest_markdown_export(&out)?, None);

    for bad in [
        "../x\n",
        "a/b\n",
        "/tmp/export-0001\n",
        "export-0001/sub\n",
        "export-0001\\sub\n",
        "export-..\n",
        "export-123\n",
        "export-\n",
        "\n",
        "export-0001\nexport-0002\n",
    ] {
        fs::write(out.join(LATEST_FILENAME), bad)?;
        let res = latest_markdown_export(&out);
        assert!(
            res.as_ref()
                .is_err_and(|e| e.kind() == io::ErrorKind::InvalidData),
            "expected InvalidData for {bad:?}, got {res:?}"
        );
    }

    // Valid plain names (4 digits or wider) succeed.
    fs::write(out.join(LATEST_FILENAME), "export-0007\n")?;
    assert_eq!(latest_markdown_export(&out)?, Some(out.join("export-0007")));
    fs::write(out.join(LATEST_FILENAME), "export-10000\n")?;
    assert_eq!(
        latest_markdown_export(&out)?,
        Some(out.join("export-10000"))
    );
    Ok(())
}

/// A folder without the marker that holds the writer's own files is refused
/// and left completely untouched.
#[test]
fn r128_foreign_folder_without_marker_is_refused_and_untouched() -> TestResult {
    let proj = projection("First Page", "Second Page");
    let read = proj.open_read()?;
    let cancel = CancelHandle::default();
    let tmp = TempDir::new()?;
    let foreign = tmp.path().join("writer-notes");
    fs::create_dir(&foreign)?;
    fs::write(foreign.join("chapter-1.md"), b"my draft")?;

    let before = snapshot_tree(&foreign)?;
    let res = export_markdown(&read, &foreign, &cancel);
    assert!(matches!(res, Err(ExportError::InvalidDestination(_))));
    assert_eq!(snapshot_tree(&foreign)?, before);
    Ok(())
}

/// A symlinked destination is refused and untouched.
#[cfg(unix)]
#[test]
fn r128_symlinked_destination_is_refused() -> TestResult {
    use std::os::unix::fs::symlink;

    let proj = projection("First Page", "Second Page");
    let read = proj.open_read()?;
    let cancel = CancelHandle::default();
    let tmp = TempDir::new()?;
    let target = tmp.path().join("real-dir");
    fs::create_dir(&target)?;
    let link = tmp.path().join("link-dir");
    symlink(&target, &link)?;

    let res = export_markdown(&read, &link, &cancel);
    assert!(matches!(res, Err(ExportError::InvalidDestination(_))));
    assert!(fs::read_dir(&target)?.next().is_none());
    Ok(())
}
