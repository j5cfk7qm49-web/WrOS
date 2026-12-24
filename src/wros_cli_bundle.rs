//! CLI commands for WrOS library bundle export, read-only inspection, and
//! isolated restore:
//! - `grimoire wros outline export-bundle DEST`
//! - `grimoire wros outline inspect-bundle BUNDLE`
//! - `grimoire wros outline restore-bundle BUNDLE NEW_DIR [--require-blobs]`

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::bounded_store::bundle::{
    ExportOptions, ExportReport, RestoreOptions, RestoreReport, export_library_dir_checked,
    path_is_inside, plan_isolated_restore, restore_bundle_isolated,
};

use crate::app::outline::migrate_commonplace;

pub fn export_bundle_command(mut args: impl Iterator<Item = String>, live: &Path) -> Result<()> {
    let usage = "Use grimoire wros outline export-bundle DEST";
    let dest = args
        .next()
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!(usage))?;
    if args.next().is_some() {
        bail!("{usage}");
    }
    migrate_commonplace(live)?;
    let report = export_bundle_from(live, &dest)?;
    println!("{}", format_export_summary(&report));
    Ok(())
}

pub fn inspect_bundle_command(mut args: impl Iterator<Item = String>) -> Result<()> {
    let usage = "Use grimoire wros outline inspect-bundle BUNDLE";
    let bundle = args
        .next()
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!(usage))?;
    if args.next().is_some() {
        bail!("{usage}");
    }
    print!("{}", format_inspect_bundle(&bundle)?);
    Ok(())
}

pub fn restore_bundle_command(mut args: impl Iterator<Item = String>, live: &Path) -> Result<()> {
    let usage = "Use grimoire wros outline restore-bundle BUNDLE NEW_DIR [--require-blobs]";
    let bundle = args
        .next()
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!(usage))?;
    let dest = args
        .next()
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!(usage))?;
    let mut require_blobs = false;
    for flag in args {
        match flag.as_str() {
            "--require-blobs" => require_blobs = true,
            _ => bail!("{usage}"),
        }
    }
    let report = restore_bundle_with_live(&bundle, &dest, live, require_blobs)?;
    println!("{}", format_restore_summary(&report));
    Ok(())
}

pub fn export_bundle_from(source: &Path, destination: &Path) -> Result<ExportReport> {
    if !source.join("store/journal").is_dir() {
        bail!("Choose a folder with an existing Commonplace store");
    }
    export_library_dir_checked(source, destination, &ExportOptions::default())
        .map_err(anyhow::Error::from)
}

pub fn format_inspect_bundle(bundle: &Path) -> Result<String> {
    let plan = plan_isolated_restore(bundle, &RestoreOptions::default())?;
    let mut out = String::new();
    let _ = writeln!(out, "Bundle: {}", plan.bundle_dir.display());
    match plan.library_id {
        Some(id) => {
            let _ = writeln!(out, "Library ID: {id:?}");
        }
        None => {
            let _ = writeln!(out, "Library ID: legacy-only (none yet)");
        }
    }
    let _ = writeln!(
        out,
        "Source device: {}",
        plan.exported_from_device
            .map_or_else(|| "unknown".to_owned(), |id| id.to_string())
    );
    let _ = writeln!(out, "Fresh device ID (planned): {}", plan.fresh_device_id);
    let _ = writeln!(
        out,
        "Frontier: {} tips, {} legacy edits, {} graph commands, pending={}",
        plan.frontier.tips.len(),
        plan.frontier.legacy_edit_count,
        plan.frontier.graph_command_count,
        plan.frontier.has_pending
    );
    let _ = writeln!(
        out,
        "Conflicts: text_tokens={}, edges={}, fields={}, queries={}, legacy_pending={}, graph_pending={}",
        plan.conflicts.conflicted_text_tokens,
        plan.conflicts.conflicted_edges,
        plan.conflicts.conflicted_fields,
        plan.conflicts.conflicted_queries,
        plan.conflicts.legacy_pending,
        plan.conflicts.graph_pending
    );
    let _ = writeln!(
        out,
        "Unresolved references: dangling_edges={}, missing_blob_hashes={}",
        plan.unresolved_references.dangling_edges,
        plan.unresolved_references.missing_blob_hashes.len()
    );
    if plan.missing_blobs.is_empty() {
        let _ = writeln!(out, "Missing blobs: 0");
    } else {
        let _ = writeln!(out, "Missing blobs: {}", plan.missing_blobs.len());
        for blob in &plan.missing_blobs {
            let _ = writeln!(out, "  - {}", blob.sha256);
        }
    }
    if plan.blockers.is_empty() {
        let _ = writeln!(out, "Blockers: none");
    } else {
        let _ = writeln!(out, "Blockers: {}", plan.blockers.len());
        for blocker in &plan.blockers {
            let _ = writeln!(out, "  - {blocker}");
        }
    }
    let _ = writeln!(
        out,
        "Can activate: {}",
        if plan.can_activate { "yes" } else { "no" }
    );
    Ok(out)
}

pub fn restore_bundle_with_live(
    bundle: &Path,
    destination: &Path,
    live: &Path,
    require_blobs: bool,
) -> Result<RestoreReport> {
    restore_with_cache(bundle, destination, live, require_blobs, tempfile::tempdir)
}

fn restore_with_cache(
    bundle: &Path,
    destination: &Path,
    live: &Path,
    require_blobs: bool,
    cache: impl FnOnce() -> std::io::Result<tempfile::TempDir>,
) -> Result<RestoreReport> {
    let legacy = live.with_file_name("Brain");
    if path_is_inside(destination, live)? || path_is_inside(destination, &legacy)? {
        bail!("Choose a new folder outside your live Commonplace library");
    }
    let options = RestoreOptions {
        device_id: None,
        allow_missing_blobs: !require_blobs,
    };
    let report = restore_bundle_isolated(bundle, destination, &options)?;

    // Prove the restored store opens cleanly against a disposable temporary
    // cache directory, never writing a cache into the bundle or new library.
    (|| -> Result<()> {
        let temporary = cache()?;
        let restored = PagedBrain::open_library(destination, temporary.path()).map_err(anyhow::Error::msg)?;
        let _ = restored.project().map_err(anyhow::Error::msg)?;
        Ok(())
    })().with_context(|| format!(
        "Library activated at {}, but WrOS could not verify it. Keep this copy and the bundle. Check the copy with grimoire wros outline list {} before restoring again.",
        destination.display(),
        shell_word(destination)
    ))?;

    Ok(report)
}

/// A path as one word of a command the writer can paste into a terminal.
fn shell_word(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
}

fn format_export_summary(report: &ExportReport) -> String {
    let frontier = &report.manifest.frontier;
    let blob_word = if report.included_blobs.len() == 1 {
        "blob"
    } else {
        "blobs"
    };
    if report.missing_blobs.is_empty() {
        format!(
            "Exported WrOS library to {} ({} {blob_word}, 0 missing; {} edits, {} graph commands, {} frontier tips).",
            report.bundle_dir.display(),
            report.included_blobs.len(),
            frontier.legacy_edit_count,
            frontier.graph_command_count,
            frontier.tips.len(),
        )
    } else {
        let hashes: Vec<&str> = report
            .missing_blobs
            .iter()
            .map(|blob| blob.sha256.as_str())
            .collect();
        format!(
            "Exported WrOS library to {} ({} {blob_word}, {} missing: {}; {} edits, {} graph commands, {} frontier tips).",
            report.bundle_dir.display(),
            report.included_blobs.len(),
            report.missing_blobs.len(),
            hashes.join(", "),
            frontier.legacy_edit_count,
            frontier.graph_command_count,
            frontier.tips.len(),
        )
    }
}

fn format_restore_summary(report: &RestoreReport) -> String {
    let missing = report.inspection.missing_blobs.len();
    let present = report.inspection.present_blobs.len();
    format!(
        "Restored WrOS library to {} (device {}, {} blobs present, {} missing). Inspect notes with: grimoire wros outline list {}",
        report.destination.display(),
        report.device_id,
        present,
        missing,
        report.destination.display(),
    )
}

#[cfg(test)]
#[test]
fn rc36_cr254_a01_cache_failure_preserves_activated_library() {
    let dir = tempfile::tempdir().unwrap();
    let live = dir.path().join("live");
    let bundle = dir.path().join("bundle");
    let new = dir.path().join("new");
    let mut brain = PagedBrain::open_library(&live, &dir.path().join("cache")).unwrap();
    brain
        .create_note_with_text(Default::default(), "Keep these words")
        .unwrap();
    brain.export_wros_bundle(&bundle).unwrap();
    let error = restore_with_cache(&bundle, &new, &live, false, || {
        Err(std::io::Error::other("cache unavailable"))
    })
    .unwrap_err()
    .to_string();
    assert!(new.join("device-id").is_file());
    assert!(
        error.contains("activated")
            && error.contains(&new.display().to_string())
            && error.contains("verify"),
        "{error}"
    );
}
