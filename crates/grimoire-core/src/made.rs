//! The files Grimoire makes for others: the manuscript for an agent, the
//! ebook, the paperback. Each export makes them new. But one that somebody
//! worked in since (an editor's comments in the Word file) is theirs, so it
//! steps aside under a name of its own and never goes away.
//!
//! `.grimoire/made.txt` holds what each file looked like when Grimoire left
//! it: `<size> <hash> <path in the book>`, one to a line.

use crate::sync::Fingerprint;
use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// Write a file that Grimoire makes for the book in `root`. What was there
/// steps aside first if it isn't as Grimoire left it: the answer is its new
/// place.
pub fn put(root: &Path, path: &Path, bytes: &[u8]) -> Result<Option<PathBuf>> {
    let seen = Fingerprint::read(path);
    let kept = if seen == Some(Fingerprint::of_bytes(bytes)) {
        None
    } else {
        step_aside(root, path)?
    };
    let expected = if kept.is_some() { None } else { seen };
    let saved = crate::sync::save_bytes_guarded(path, bytes, expected).and_then(|outcome| {
        anyhow::ensure!(
            outcome == crate::sync::SaveOutcome::Written,
            "The file changed during export. Try again."
        );
        Ok(())
    });
    if let Some(kept) = &kept {
        saved.with_context(|| format!("The earlier export is at {}.", kept.display()))?;
    } else {
        saved?;
    }
    remember(root, path, Fingerprint::of_bytes(bytes));
    Ok(kept)
}

/// Make room at `path` for a file that another program is about to write.
pub fn step_aside(root: &Path, path: &Path) -> Result<Option<PathBuf>> {
    let before = as_left(root, path);
    let path = &crate::atomic::real(path);
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Ok(None);
    };
    anyhow::ensure!(
        !meta.is_dir(),
        "there's a folder called {}, so the export can't have that name",
        path.file_name().unwrap_or_default().to_string_lossy()
    );
    let now = Fingerprint::read(path);
    if now.is_some_and(|now| now.len == 0 || before == Some(now)) {
        return Ok(None);
    }
    let day = day_of(meta.modified().unwrap_or_else(|_| SystemTime::now()));
    let part = |s: Option<&std::ffi::OsStr>| s.unwrap_or_default().to_string_lossy().to_string();
    let (stem, ext) = (part(path.file_stem()), part(path.extension()));
    let mut tries = 1;
    loop {
        let more = match tries {
            1 => String::new(),
            n => format!(", {n}"),
        };
        let end = format!(" (changed {day}{more}).{ext}");
        match crate::names::with_affixes("", &stem, &end, |name| {
            let aside = path.with_file_name(name);
            crate::atomic::publish_new(path, &aside).map(|()| aside)
        }) {
            Ok(aside) => return Ok(Some(aside)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && tries < 1000 => tries += 1,
            Err(e) => {
                return Err(e).with_context(|| {
                    format!(
                        "{stem}.{ext} was changed since it was made, and it can't be moved \
                         out of the way (is it open in another program?)"
                    )
                });
            }
        }
    }
}

/// The book that an export belongs to: it's in the book's `exports` folder.
pub fn book_of(export: &Path) -> &Path {
    let dir = export.parent().unwrap_or(Path::new(""));
    dir.parent().unwrap_or(dir)
}

/// What to say of a file that stepped aside.
pub fn kept_line(aside: &Path) -> String {
    format!(
        "The last one may have notes or changes in it, so it's kept: {}",
        aside.file_name().unwrap_or_default().to_string_lossy()
    )
}

/// `2026-12-23`, by the clock here.
fn day_of(time: SystemTime) -> String {
    let secs = time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    // No calendar goes on for ever; a file's time can say anything.
    chrono::DateTime::from_timestamp(secs.min(250_000_000_000) as i64, 0)
        .unwrap_or_default()
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d")
        .to_string()
}

fn list(root: &Path) -> PathBuf {
    root.join(".grimoire").join("made.txt")
}

/// What a file is called in the list, on every system.
fn name_in(root: &Path, path: &Path) -> Option<String> {
    let name = path.strip_prefix(root).ok()?;
    Some(name.to_string_lossy().replace('\\', "/"))
}

/// The file as Grimoire left it, if it made this one.
fn as_left(root: &Path, path: &Path) -> Option<Fingerprint> {
    let name = name_in(root, path)?;
    let text = fs::read_to_string(list(root)).ok()?;
    text.lines()
        .filter_map(entry)
        .find(|(_, of)| *of == name)
        .map(|(print, _)| print)
}

fn entry(line: &str) -> Option<(Fingerprint, &str)> {
    let mut parts = line.splitn(3, ' ');
    let len = parts.next()?.parse().ok()?;
    let hash = u64::from_str_radix(parts.next()?, 16).ok()?;
    Some((Fingerprint { len, hash }, parts.next()?))
}

/// A list that can't be written costs nothing: the next export takes the
/// file for somebody's work and keeps it.
fn remember(root: &Path, path: &Path, print: Fingerprint) {
    if !crate::project::is_here(root) {
        return;
    }
    // The PDFs are made on a thread of their own.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let (list, Some(name)) = (list(root), name_in(root, path)) else {
        return;
    };
    let mut text = String::new();
    for line in fs::read_to_string(&list).unwrap_or_default().lines() {
        if entry(line).is_some_and(|(_, of)| of != name) {
            text.push_str(line);
            text.push('\n');
        }
    }
    text.push_str(&format!("{} {:016x} {name}\n", print.len, print.hash));
    let _ = fs::create_dir_all(list.parent().unwrap_or(Path::new("")));
    let _ = crate::atomic::write_text(&list, &text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn r6_long_export_names_leave_room_for_the_preserved_version() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let file = root.join(format!("{}a.docx", "é".repeat(124)));
        let date = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        fs::write(&file, "The earlier export.").unwrap();
        fs::File::open(&file).unwrap().set_modified(date).unwrap();
        let first = step_aside(root, &file).unwrap().unwrap();
        fs::write(&file, "The edited export.").unwrap();
        fs::File::open(&file).unwrap().set_modified(date).unwrap();
        let second = put(root, &file, b"The new export.").unwrap().unwrap();
        assert_eq!(fs::read(&first).unwrap(), b"The earlier export.");
        assert_eq!(fs::read(&second).unwrap(), b"The edited export.");
        assert_eq!(fs::read(&file).unwrap(), b"The new export.");
        assert_eq!(second.extension().unwrap(), "docx");
        assert!(
            second
                .file_stem()
                .unwrap()
                .to_string_lossy()
                .contains(", 2)")
        );
    }

    #[test]
    fn a_project_that_went_away_isnt_made_again_for_the_list() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Gone");
        let export = root.join("exports/Gone.docx");
        let print = Fingerprint::of_bytes(b"made");
        remember(&root, &export, print);
        assert!(!root.exists());
        // The empty folder a drive was attached to.
        fs::create_dir(&root).unwrap();
        remember(&root, &export, print);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        // One that's there has its list.
        fs::create_dir(root.join("exports")).unwrap();
        remember(&root, &export, print);
        assert_eq!(as_left(&root, &export), Some(print));
    }
}

#[cfg(test)]
mod r2_tests {
    use super::*;

    #[test]
    fn r8_a_folder_with_the_name_of_an_export_stays_where_it_is() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("Draft.docx");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("mine.txt"), "Not an export.").unwrap();
        assert!(step_aside(d.path(), &path).is_err());
        assert!(put(d.path(), &path, b"New version.").is_err());
        assert_eq!(fs::read(path.join("mine.txt")).unwrap(), b"Not an export.");
    }

    #[test]
    fn r4_an_export_conflict_names_the_earlier_edited_file() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let path = root.join("Draft.docx");
        fs::write(&path, "First edits.").unwrap();
        crate::sync::BEFORE_PUBLISH.with(|cb| {
            cb.set(Some(|p| fs::write(p, "More edits.").unwrap()));
        });
        let err = format!("{:#}", put(root, &path, b"New version.").unwrap_err());
        let kept = fs::read_dir(root)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .find(|p| fs::read(p).is_ok_and(|b| b == b"First edits."))
            .unwrap();
        assert!(err.contains(&*kept.to_string_lossy()), "{err}");
        assert_eq!(fs::read(path).unwrap(), b"More edits.");
    }

    #[test]
    fn the_same_export_twice_is_no_mistake() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("Draft.docx");
        for _ in 0..3 {
            assert_eq!(put(d.path(), &path, b"first").unwrap(), None);
        }
        assert_eq!(fs::read(path).unwrap(), b"first");
    }

    #[test]
    fn r2_an_edit_during_export_survives() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let path = root.join("Draft.docx");
        put(root, &path, b"first").unwrap();
        crate::sync::BEFORE_PUBLISH.with(|cb| cb.set(Some(|p| fs::write(p, "annotated").unwrap())));
        let _ = put(root, &path, b"second");
        assert!(
            fs::read_dir(root)
                .unwrap()
                .flatten()
                .any(|e| fs::read(e.path()).is_ok_and(|b| b == b"annotated"))
        );
    }
}
