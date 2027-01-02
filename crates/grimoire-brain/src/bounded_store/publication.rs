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

use crate::library::{Edition, Media, epub::Directory};
use crate::projection::Result;

/// A file on disk, whatever name it has now. Recovery records hold it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Inode {
    pub(super) device: u64,
    pub(super) number: u64,
    // Detach names belong to the original intent, even after a reboot.
    #[serde(skip)]
    pub(super) old_device: Option<u64>,
}

impl PartialEq for Inode {
    fn eq(&self, other: &Self) -> bool {
        self.same_live_file(other.device, other.number)
    }
}

impl Eq for Inode {}

impl Inode {
    pub(super) fn of(file: &File) -> io::Result<Self> {
        let metadata = file.metadata()?;
        Ok(Self {
            device: metadata.dev(),
            number: metadata.ino(),
            old_device: None,
        })
    }

    fn same_live_file(&self, device: u64, number: u64) -> bool {
        self.device == device && self.number == number
    }

    pub(super) fn is(&self, file: &fs::Metadata) -> bool {
        file.is_file() && self.same_live_file(file.dev(), file.ino())
    }

    pub(super) fn detach_device(&self) -> u64 {
        self.old_device.unwrap_or(self.device)
    }

    // Only a verified backup can rebind a recorded number across boots.
    // Never infer a device from the readable name we are about to change.
    fn rebind_from_backup(&mut self, backup: &File) -> io::Result<()> {
        let live = Self::of(backup)?;
        if live.number == self.number && live.device != self.device {
            self.old_device = Some(self.device);
            self.device = live.device;
        }
        Ok(())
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

pub(super) fn optional_dir<'a>(
    at: &Directory<'a>,
    name: &str,
) -> io::Result<Option<Directory<'a>>> {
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

/// What differs between the two kinds of publication. The file and folder names are already on
/// people's disks, so they can't change.
pub(super) struct Rules {
    /// The recovery record's file name.
    pub(super) intent: &'static str,
    /// The folder that keeps the damaged files a repair replaced.
    pub(super) damaged: &'static str,
    /// The error for a name that some other file has taken.
    pub(super) occupied: &'static str,
    /// The top folders that hold readable names.
    pub(super) folders: &'static [&'static str],
    /// What the errors about a stored path call the file.
    pub(super) noun: &'static str,
    /// The error for a missing `files` folder.
    pub(super) missing_files: &'static str,
}

impl Rules {
    pub(super) fn check_record<'a>(
        &self,
        root: &Directory<'_>,
        before: Option<&str>,
        after: &str,
        entries: impl Iterator<Item = (&'a Media, &'a mut Inode, &'a str, Option<&'a str>)>,
        verify: impl Fn(&Directory<'_>, &str, &Media) -> Result<Option<File>>,
    ) -> Result<()> {
        use crate::pdf_reference::is_valid_sha256;
        if !is_valid_sha256(after) || before.is_some_and(|hash| !is_valid_sha256(hash)) {
            return Err("Invalid edition fingerprint in Library recovery record".into());
        }
        for (media, inode, path, destination) in entries {
            if !media.is_valid() {
                return Err("Invalid file details in Library recovery record".into());
            }
            let backup = backup_path(&media.sha256);
            for name in [Some(path), destination].into_iter().flatten() {
                if name.starts_with("files/") && (destination.is_some() || name != backup) {
                    return Err("Invalid backup path in Library recovery record".into());
                }
                self.parent(root, name, false)?;
            }
            if let Some((folder, name)) = self.parent(root, &backup, false)? {
                match fs::symlink_metadata(folder.fd_path().join(name)) {
                    Ok(meta) if meta.dev() != inode.device && meta.ino() == inode.number => {
                        match verify(root, &backup, media) {
                            Ok(Some(file)) => inode.rebind_from_backup(&file)?,
                            Ok(None) => {}
                            Err(error) if self.is_unrelated(error.as_ref()) => {}
                            Err(error) => return Err(error),
                        }
                    }
                    Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    pub(super) fn parent<'a, 'p>(
        &self,
        root: &Directory<'a>,
        path: &'p str,
        create: bool,
    ) -> Result<Option<(Directory<'a>, &'p str)>> {
        let Some((folders, name)) = path.rsplit_once('/') else {
            return Err(format!("Invalid stored {} path", self.noun).into());
        };
        if !valid_component(name) {
            return Err(format!("Invalid stored {} name", self.noun).into());
        }
        let parts: Vec<_> = folders.split('/').collect();
        let known = match parts.as_slice() {
            ["files"] => true,
            [top, _] => self.folders.contains(top),
            _ => false,
        };
        if !known || !parts.iter().all(|part| valid_component(part)) {
            return Err(format!("Invalid stored {} folder", self.noun).into());
        }
        if parts[0] == "files" && !crate::pdf_reference::is_valid_sha256(name) {
            return Err(format!("Invalid {} fingerprint path", self.noun).into());
        }
        let mut directory = None;
        for part in parts {
            let at = directory.as_ref().unwrap_or(root);
            directory = if create {
                Some(at.child(OsStr::new(part), true)?)
            } else {
                optional_dir(at, part)?
            };
            if directory.is_none() {
                return Ok(None);
            }
        }
        Ok(directory.map(|at| (at, name)))
    }

    /// None means absent. A symlink is an occupant, never a path to follow.
    pub(super) fn name_holds(
        &self,
        root: &Directory<'_>,
        path: &str,
        inode: &Inode,
    ) -> Result<Option<bool>> {
        let Some((folder, name)) = self.parent(root, path, false)? else {
            return Ok(None);
        };
        match fs::symlink_metadata(folder.fd_path().join(name)) {
            Ok(meta) => Ok(Some(inode.is(&meta))),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub(super) fn is_unrelated(&self, error: &(dyn std::error::Error + Send + Sync)) -> bool {
        let text = error.to_string();
        text == self.occupied || text == Directory::DIFFERS
    }

    pub(super) fn clear_intent(&self, root: &Directory<'_>) -> Result<()> {
        match fs::remove_file(root.fd_path().join(self.intent)) {
            Ok(()) => root.file.sync_all()?,
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    /// Verify the backup entry under the held publication guard. A damaged entry is
    /// preserved in the `damaged` folder and atomically replaced with the verified
    /// original so `files/<sha256>` is never absent.
    pub(super) fn verify_backup(
        &self,
        root: &Directory<'_>,
        hash: &str,
        media: &Media,
        replacement: Option<&File>,
        verify_path: impl Fn(&Directory<'_>, &str, &Media) -> Result<Option<File>>,
    ) -> Result<Option<File>> {
        let path = backup_path(hash);
        // Validate the fingerprint before using it in a staging name.
        let _ = self.parent(root, &path, false)?;
        if let Some(kept) = optional_dir(root, self.damaged)? {
            super::retry_repair_link(root, &kept, hash)?;
        }
        match verify_path(root, &path, media) {
            Err(error) if error.to_string() == Directory::DIFFERS => {
                let Some(replacement) = replacement else {
                    return Err(error);
                };
                // Backup inventories refuse any name in `files/` that is not a
                // fingerprint, so the damaged copy and staging name live in their
                // own folder while `files/<sha256>` is atomically replaced.
                let (folder, name) = self.parent(root, &path, false)?.ok_or(self.missing_files)?;
                let damaged = folder.open_file(OsStr::new(name))?;
                let damaged_inode = Inode::of(&damaged)?;
                let kept = root.child(OsStr::new(self.damaged), true)?;
                let mut number = 0_u32;
                loop {
                    let aside = format!("{name}.{number}");
                    match kept.link(&damaged, &aside) {
                        Ok(()) => break,
                        Err(error) if error.kind() == ErrorKind::AlreadyExists => number += 1,
                        Err(error) => return Err(error.into()),
                    }
                }
                let staged_name = format!(".{name}.replace.pending");
                let staged_inode = Inode::of(replacement)?;
                kept.link(replacement, &staged_name)?;
                #[cfg(test)]
                run_test_hook(&AFTER_REPLACEMENT_STAGED);
                let remove_staged =
                    || super::retire_repair_link(&kept, &staged_name, hash, &staged_inode, false);
                // Preserve an unexpected occupant even when the recheck fails.
                let current = match folder
                    .open_file(OsStr::new(name))
                    .and_then(|current| Inode::of(&current))
                {
                    Ok(current) => current,
                    Err(error) => {
                        remove_staged()?;
                        return Err(error.into());
                    }
                };
                if current != damaged_inode {
                    remove_staged()?;
                    return Err(self.occupied.into());
                }
                #[cfg(test)]
                run_test_hook(&BEFORE_BACKUP_SWAP);
                if !staged_inode.is(&fs::symlink_metadata(kept.fd_path().join(&staged_name))?) {
                    remove_staged()?;
                    return Err(self.occupied.into());
                }
                if let Err(error) = exchange_entries(&kept, &staged_name, &folder, name) {
                    remove_staged()?;
                    return Err(error.into());
                }
                // The staged name now holds whatever `files/<sha256>` held at the
                // swap. Anything other than the damaged copy already kept aside was
                // written by someone else in the meantime: keep it too. Only then is
                // the staged name ours to remove, and only then are the folders
                // synced, so a failing sync can't cost the displaced file its bytes.
                let displaced = kept.open_file(OsStr::new(&staged_name))?;
                let displaced_inode = Inode::of(&displaced)?;
                if displaced_inode != damaged_inode {
                    let mut number = 0_u32;
                    loop {
                        let aside = format!("{name}.{number}");
                        match kept.link(&displaced, &aside) {
                            Ok(()) => break,
                            Err(error) if error.kind() == ErrorKind::AlreadyExists => number += 1,
                            Err(error) => return Err(error.into()),
                        }
                    }
                }
                sync_after_swap(&folder, 0)?;
                sync_after_swap(&kept, 1)?;
                super::retire_repair_link(&kept, &staged_name, hash, &displaced_inode, true)?;
                verify_path(root, &path, media)
            }
            other => other,
        }
    }
}
