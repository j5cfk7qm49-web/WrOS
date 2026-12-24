//! What publishing EPUBs and publishing other Library files share: checking names, keeping
//! backups, and the steps that finish or undo a publication after a crash.
//!
//! `epub.rs` and `filing.rs` keep their own recovery records, and the steps where they differ.

use std::collections::BTreeMap;
use std::ffi::{CString, OsStr};
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;

use grimoire_core::epub_names::{self, AuthorName, collision_key};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::library::{Edition, epub::Directory};
use crate::projection::Result;

/// A file on disk, whatever name it has now. Recovery records hold it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct Inode {
    pub(super) device: u64,
    pub(super) number: u64,
}

impl Inode {
    pub(super) fn of(file: &File) -> io::Result<Self> {
        let metadata = file.metadata()?;
        Ok(Self {
            device: metadata.dev(),
            number: metadata.ino(),
        })
    }
}

#[cfg(test)]
pub(super) type TestHook = std::cell::RefCell<Option<Box<dyn FnOnce()>>>;

#[cfg(test)]
std::thread_local! {
    pub(super) static AFTER_REPLACEMENT_STAGED: TestHook = const { std::cell::RefCell::new(None) };
    pub(super) static BEFORE_BACKUP_SWAP: TestHook = const { std::cell::RefCell::new(None) };
    pub(super) static FAIL_SYNC_AFTER_SWAP: std::cell::Cell<Option<u8>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(super) fn run_test_hook(hook: &'static std::thread::LocalKey<TestHook>) {
    if let Some(run) = hook.with(|hook| hook.borrow_mut().take()) {
        run();
    }
}

pub(super) fn valid_component(part: &str) -> bool {
    !matches!(part, "" | "." | "..")
        && part.len() <= epub_names::MAX_COMPONENT_BYTES
        && !part
            .chars()
            .any(|c| c.is_control() || matches!(c, '\\' | '/'))
}

pub(super) fn names(directory: &Directory<'_>) -> io::Result<BTreeMap<String, Vec<String>>> {
    let mut result = BTreeMap::<String, Vec<String>>::new();
    for entry in fs::read_dir(directory.fd_path())? {
        if let Ok(name) = entry?.file_name().into_string() {
            result.entry(collision_key(&name)).or_default().push(name);
        }
    }
    Ok(result)
}

pub(super) fn optional_dir<'a>(at: &Directory<'a>, name: &str) -> io::Result<Option<Directory<'a>>> {
    match at.child(OsStr::new(name), false) {
        Ok(directory) => Ok(Some(directory)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

pub(super) fn backup_path(hash: &str) -> String {
    format!("files/{hash}")
}

pub(super) fn filing_details(edition: &Edition) -> (Vec<AuthorName>, Option<i32>, Option<&str>) {
    let authors = edition
        .bibliography
        .get("author")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|author| {
            let field = |key: &str| author.get(key).and_then(Value::as_str).map(str::to_owned);
            AuthorName {
                sort_name: field("x-wros-sort-name"),
                family: field("family"),
                given: field("given"),
                literal: field("literal"),
            }
        })
        .collect();
    let label = edition.bibliography.get("edition").and_then(Value::as_str);
    (
        authors,
        edition.year().and_then(|year| i32::try_from(year).ok()),
        label,
    )
}

pub(super) fn fingerprint(edition: &Edition) -> Result<String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(edition)?)
    ))
}

pub(super) fn exchange_entries(
    source: &Directory<'_>,
    before: &str,
    target: &Directory<'_>,
    after: &str,
) -> io::Result<()> {
    let before = CString::new(before.as_bytes())?;
    let after = CString::new(after.as_bytes())?;
    // Atomically swap the staged replacement with the backup entry, so no
    // concurrent reader or backup sees a missing `files/<sha256>` entry and
    // the displaced entry survives under the staged name.
    if unsafe {
        libc::renameat2(
            source.file.as_raw_fd(),
            before.as_ptr(),
            target.file.as_raw_fd(),
            after.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    } == -1
    {
        return Err(io::Error::last_os_error());
    }
    // The caller syncs both folders once the displaced entry is safe.
    Ok(())
}

/// Sync a folder after a backup swap. Tests can make sync `which` (0: the
/// backup's folder, 1: the folder of kept copies) fail once.
pub(super) fn sync_after_swap(folder: &Directory<'_>, which: u8) -> io::Result<()> {
    #[cfg(test)]
    if FAIL_SYNC_AFTER_SWAP.with(|fail| fail.get() == Some(which)) {
        FAIL_SYNC_AFTER_SWAP.with(|fail| fail.set(None));
        return Err(io::Error::other("injected folder sync failure"));
    }
    #[cfg(not(test))]
    let _ = which;
    folder.file.sync_all()
}
