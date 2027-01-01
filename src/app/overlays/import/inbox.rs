//! Local (`~/Documents/Library Drop`) and Google Drive (`WrOS/Library Drop`) inboxes.
//!
//! Scans direct children only, stages only the selected file on demand, leaves
//! source files untouched, and verifies exact bytes on confirmation.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::TryRecvError;

use grimoire_brain::bounded_store::PagedBrain;
#[cfg(test)]
use grimoire_brain::library::{Edition, bibliography_for_work};
use grimoire_brain::library::{EditionKey, MediaKind};
#[cfg(test)]
use grimoire_brain::model::{Builtin, Place};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::*;
use crate::app::outline::DeskView;

pub(crate) const DROP_PAGE_SIZE: usize = 50;
pub(crate) const MAX_DIRECT_CHILDREN: usize = 1000;
pub(crate) const PDF_MAX_BYTES: u64 = 256 * 1024 * 1024;
pub(crate) const EPUB_MAX_BYTES: u64 = 128 * 1024 * 1024;
pub(crate) const AUDIO_MAX_BYTES: u64 = 256 * 1024 * 1024;
pub(crate) const FREE_SPACE_RESERVE: u64 = 512 * 1024 * 1024;

const RECEIPTS_FILE: &str = ".wros-inbox-receipts-v1.json";
const MAX_RECEIPT_FILE_BYTES: u64 = 1024 * 1024;
const MAX_RECEIPTS: usize = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum DropSource {
    Local,
    Drive,
}

impl DropSource {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Local => "This laptop · Library Drop",
            Self::Drive => "Google Drive · WrOS/Library Drop",
        }
    }

    fn key_prefix(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Drive => "drive",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DropKind {
    Pdf,
    Epub,
    Audio,
    Folder,
    Unsupported,
}

impl DropKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Pdf => "PDF",
            Self::Epub => "EPUB",
            Self::Audio => "Audio",
            Self::Folder => "folder",
            Self::Unsupported => "file",
        }
    }

    pub(crate) fn media_kind(self) -> Option<MediaKind> {
        match self {
            Self::Pdf => Some(MediaKind::Pdf),
            Self::Epub => Some(MediaKind::Epub),
            Self::Audio => Some(MediaKind::Audio),
            Self::Folder | Self::Unsupported => None,
        }
    }

    fn from_drive_str(value: &str) -> Self {
        match value {
            "pdf" => Self::Pdf,
            "epub" => Self::Epub,
            "audio" => Self::Audio,
            "folder" => Self::Folder,
            _ => Self::Unsupported,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DropStatus {
    Ready,
    AlreadyInLibrary { sha256: String },
    Ambiguous(String),
    Oversized(String),
    Unreadable(String),
    Unsupported(String),
}

impl DropStatus {
    pub(crate) fn badge(&self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::AlreadyInLibrary { .. } => "in Library",
            Self::Ambiguous(_) => "duplicate name",
            Self::Oversized(_) => "too large",
            Self::Unreadable(_) => "unreadable",
            Self::Unsupported(_) => "unsupported",
        }
    }

    pub(crate) fn reason(&self) -> Option<&str> {
        match self {
            Self::Ready | Self::AlreadyInLibrary { .. } => None,
            Self::Ambiguous(r)
            | Self::Oversized(r)
            | Self::Unreadable(r)
            | Self::Unsupported(r) => Some(r.as_str()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LocalFingerprint {
    pub(crate) size: u64,
    pub(crate) mtime_secs: i64,
    pub(crate) mtime_nanos: i64,
    pub(crate) ctime_secs: i64,
    pub(crate) ctime_nanos: i64,
    pub(crate) ino: u64,
    pub(crate) dev: u64,
}

impl LocalFingerprint {
    fn from_meta(meta: &fs::Metadata) -> Self {
        Self {
            size: meta.len(),
            mtime_secs: meta.mtime(),
            mtime_nanos: meta.mtime_nsec(),
            ctime_secs: meta.ctime(),
            ctime_nanos: meta.ctime_nsec(),
            ino: meta.ino(),
            dev: meta.dev(),
        }
    }

    fn modified_key(&self) -> String {
        format!("{}:{}", self.mtime_secs, self.mtime_nanos)
    }

    fn to_epub_pin(&self) -> grimoire_brain::library::epub::LocalPin {
        grimoire_brain::library::epub::LocalPin {
            size: self.size,
            mtime_secs: self.mtime_secs,
            mtime_nanos: self.mtime_nanos,
            ctime_secs: self.ctime_secs,
            ctime_nanos: self.ctime_nanos,
            ino: self.ino,
            dev: self.dev,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DrivePin {
    pub(crate) id: String,
    pub(crate) size: u64,
    pub(crate) modified: String,
    pub(crate) md5: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DropEntry {
    pub(crate) source: DropSource,
    pub(crate) name: String,
    pub(crate) path: PathBuf,
    pub(crate) kind: DropKind,
    pub(crate) size: u64,
    pub(crate) status: DropStatus,
    pub(crate) local: Option<LocalFingerprint>,
    pub(crate) drive: Option<DrivePin>,
}

impl DropEntry {
    pub(crate) fn receipt_key(&self) -> String {
        match self.source {
            DropSource::Local => format!("local:{}", self.name),
            DropSource::Drive => self.path.to_string_lossy().into_owned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct InboxReceipt {
    source_kind: String,
    source_key: String,
    size: u64,
    modified: String,
    #[serde(default)]
    inode: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    local_dev: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    local_ctime_secs: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    local_ctime_nanos: Option<i64>,
    #[serde(default)]
    drive_id: Option<String>,
    #[serde(default)]
    md5: Option<String>,
    sha256: String,
}

#[derive(Default, Debug, Serialize, Deserialize)]
struct ReceiptFile {
    version: u32,
    receipts: Vec<InboxReceipt>,
}

#[derive(Default, Debug)]
pub(crate) struct ReceiptStore {
    receipts: Vec<InboxReceipt>,
}

impl ReceiptStore {
    pub(crate) fn load(library: &Path) -> Self {
        let path = library.join(RECEIPTS_FILE);
        let Ok(meta) = fs::symlink_metadata(&path) else {
            return Self::default();
        };
        if !meta.is_file() || meta.len() > MAX_RECEIPT_FILE_BYTES {
            return Self::default();
        }
        let Ok(bytes) = fs::read(&path) else {
            return Self::default();
        };
        let Ok(parsed) = serde_json::from_slice::<ReceiptFile>(&bytes) else {
            return Self::default();
        };
        if parsed.version != 1 {
            return Self::default();
        }
        Self {
            receipts: parsed.receipts,
        }
    }

    pub(crate) fn save(&self, library: &Path) -> io::Result<()> {
        let mut receipts = self.receipts.clone();
        let bytes = loop {
            let file = ReceiptFile {
                version: 1,
                receipts: receipts.clone(),
            };
            let encoded = serde_json::to_vec(&file).map_err(io::Error::other)?;
            if encoded.len() as u64 <= MAX_RECEIPT_FILE_BYTES || receipts.is_empty() {
                break encoded;
            }
            // Drop oldest entries first so the newest receipts fit under the load limit.
            let drop_count = (receipts.len() / 8).max(1);
            receipts.drain(..drop_count);
        };
        let mut temp = tempfile::Builder::new()
            .prefix(".wros-inbox-receipts-tmp-")
            .tempfile_in(library)?;
        temp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))?;
        temp.write_all(&bytes)?;
        temp.as_file().sync_all()?;
        temp.persist(library.join(RECEIPTS_FILE))
            .map_err(|error| error.error)?;
        Ok(())
    }

    pub(crate) fn match_entry(&self, entry: &DropEntry, library: &Path) -> Option<String> {
        let source_kind = entry.source.key_prefix();
        let source_key = entry.receipt_key();
        let receipt = self
            .receipts
            .iter()
            .find(|item| item.source_kind == source_kind && item.source_key == source_key)?;
        if receipt.size != entry.size {
            return None;
        }
        match entry.source {
            DropSource::Local => {
                let fp = entry.local.as_ref()?;
                // Older receipts without the full local fingerprint stay unverified
                // until the next successful check.
                if receipt.modified != fp.modified_key()
                    || receipt.inode != Some(fp.ino)
                    || receipt.local_dev != Some(fp.dev)
                    || receipt.local_ctime_secs != Some(fp.ctime_secs)
                    || receipt.local_ctime_nanos != Some(fp.ctime_nanos)
                {
                    return None;
                }
            }
            DropSource::Drive => {
                let pin = entry.drive.as_ref()?;
                if receipt.modified != pin.modified {
                    return None;
                }
                if receipt.drive_id.as_deref().unwrap_or("") != pin.id {
                    return None;
                }
                if receipt.md5.as_deref().unwrap_or("") != pin.md5 {
                    return None;
                }
            }
        }
        // Receipt helps the list only: confirm the local hashed copy still exists.
        if !is_valid_sha256(&receipt.sha256) {
            return None;
        }
        let local_copy = library.join("files").join(&receipt.sha256);
        fs::symlink_metadata(&local_copy)
            .ok()
            .filter(fs::Metadata::is_file)?;
        Some(receipt.sha256.clone())
    }

    pub(crate) fn record(&mut self, entry: &DropEntry, sha256: &str) {
        let source_kind = entry.source.key_prefix().to_owned();
        let source_key = entry.receipt_key();
        self.receipts
            .retain(|item| !(item.source_kind == source_kind && item.source_key == source_key));
        let (modified, inode, local_dev, local_ctime_secs, local_ctime_nanos, drive_id, md5) =
            match entry.source {
                DropSource::Local => {
                    let fp = entry.local.as_ref();
                    (
                        fp.map(LocalFingerprint::modified_key).unwrap_or_default(),
                        fp.map(|f| f.ino),
                        fp.map(|f| f.dev),
                        fp.map(|f| f.ctime_secs),
                        fp.map(|f| f.ctime_nanos),
                        None,
                        None,
                    )
                }
                DropSource::Drive => {
                    let pin = entry.drive.as_ref();
                    (
                        pin.map(|p| p.modified.clone()).unwrap_or_default(),
                        None,
                        None,
                        None,
                        None,
                        pin.map(|p| p.id.clone()),
                        pin.map(|p| p.md5.clone()),
                    )
                }
            };
        self.receipts.push(InboxReceipt {
            source_kind,
            source_key,
            size: entry.size,
            modified,
            inode,
            local_dev,
            local_ctime_secs,
            local_ctime_nanos,
            drive_id,
            md5,
            sha256: sha256.to_owned(),
        });
        if self.receipts.len() > MAX_RECEIPTS {
            let overflow = self.receipts.len() - MAX_RECEIPTS;
            self.receipts.drain(..overflow);
        }
    }
}

fn is_valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

pub(crate) fn local_drop_dir() -> PathBuf {
    books::documents().join("Library Drop")
}

pub(crate) fn classify_extension(path: &Path) -> (DropKind, bool) {
    let ext = path
        .extension()
        .and_then(OsStr::to_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => (DropKind::Pdf, false),
        "epub" => (DropKind::Epub, false),
        "acsm" => (DropKind::Unsupported, true),
        "mp3" | "m4a" | "m4b" | "aac" | "flac" | "ogg" | "opus" | "wav" => (DropKind::Audio, false),
        _ => (DropKind::Unsupported, false),
    }
}

pub(crate) fn max_bytes_for_kind(kind: DropKind) -> u64 {
    match kind {
        DropKind::Epub => EPUB_MAX_BYTES,
        DropKind::Pdf => PDF_MAX_BYTES,
        DropKind::Audio => AUDIO_MAX_BYTES,
        DropKind::Folder | DropKind::Unsupported => 0,
    }
}

pub(crate) struct LocalScan {
    pub(crate) notice: Option<String>,
    pub(crate) entries: Vec<DropEntry>,
    pub(crate) total: usize,
    pub(crate) offset: usize,
    pub(crate) has_more: bool,
}

/// Scan only direct children of `dir` with bounded pagination. Never follows symlinks.
pub(crate) fn scan_local_inbox(
    dir: &Path,
    library: Option<&Path>,
    offset: usize,
    limit: usize,
) -> LocalScan {
    let limit = limit.clamp(1, DROP_PAGE_SIZE);
    let meta = match fs::symlink_metadata(dir) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return LocalScan {
                notice: Some(format!(
                    "No local drop folder yet at {}.",
                    books::pretty(dir)
                )),
                entries: Vec::new(),
                total: 0,
                offset: 0,
                has_more: false,
            };
        }
        Err(error) => {
            return LocalScan {
                notice: Some(format!("Cannot open {}: {error}", books::pretty(dir))),
                entries: Vec::new(),
                total: 0,
                offset: 0,
                has_more: false,
            };
        }
    };
    if meta.file_type().is_symlink() {
        return LocalScan {
            notice: Some("Local Library Drop is a symbolic link and was not scanned.".into()),
            entries: Vec::new(),
            total: 0,
            offset: 0,
            has_more: false,
        };
    }
    if !meta.is_dir() {
        return LocalScan {
            notice: Some(format!("{} is not a folder.", books::pretty(dir))),
            entries: Vec::new(),
            total: 0,
            offset: 0,
            has_more: false,
        };
    }
    let read = match fs::read_dir(dir) {
        Ok(read) => read,
        Err(error) => {
            return LocalScan {
                notice: Some(format!("Cannot read {}: {error}", books::pretty(dir))),
                entries: Vec::new(),
                total: 0,
                offset: 0,
                has_more: false,
            };
        }
    };
    let receipts = library.map(ReceiptStore::load).unwrap_or_default();
    let mut entries = Vec::new();
    let mut truncated = false;
    for (inspected, item) in read.enumerate() {
        if inspected >= MAX_DIRECT_CHILDREN {
            truncated = true;
            break;
        }
        let Ok(item) = item else {
            continue;
        };
        let name = item.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = item.path();
        entries.push(inspect_local_entry(&path, name, library, &receipts));
    }
    entries.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
    let total = entries.len();
    let offset = offset.min(total);
    let end = (offset + limit).min(total);
    let has_more = end < total;
    let page = entries.drain(offset..end).collect();
    let notice = truncated.then(|| {
        format!("Checked the first {MAX_DIRECT_CHILDREN} entries in Library Drop (hidden files count too). Move the PDF you want to a smaller drop folder or attach it by path.")
    });
    LocalScan {
        notice,
        entries: page,
        total,
        offset,
        has_more,
    }
}

fn inspect_local_entry(
    path: &Path,
    name: String,
    library: Option<&Path>,
    receipts: &ReceiptStore,
) -> DropEntry {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) => {
            return DropEntry {
                source: DropSource::Local,
                name,
                path: path.to_path_buf(),
                kind: DropKind::Unsupported,
                size: 0,
                status: DropStatus::Unreadable(format!("Cannot inspect file: {error}")),
                local: None,
                drive: None,
            };
        }
    };
    if meta.file_type().is_symlink() {
        return DropEntry {
            source: DropSource::Local,
            name,
            path: path.to_path_buf(),
            kind: DropKind::Unsupported,
            size: 0,
            status: DropStatus::Unreadable(
                "Symbolic links in Library Drop are not imported.".into(),
            ),
            local: None,
            drive: None,
        };
    }
    if meta.is_dir() {
        return DropEntry {
            source: DropSource::Local,
            name,
            path: path.to_path_buf(),
            kind: DropKind::Folder,
            size: 0,
            status: DropStatus::Unsupported(
                "Folder (only direct files in Library Drop are scanned).".into(),
            ),
            local: None,
            drive: None,
        };
    }
    if !meta.is_file() {
        return DropEntry {
            source: DropSource::Local,
            name,
            path: path.to_path_buf(),
            kind: DropKind::Unsupported,
            size: 0,
            status: DropStatus::Unreadable("Not a regular file.".into()),
            local: None,
            drive: None,
        };
    }
    let (kind, is_ticket) = classify_extension(path);
    let size = meta.len();
    if is_ticket {
        return DropEntry {
            source: DropSource::Local,
            name,
            path: path.to_path_buf(),
            kind: DropKind::Unsupported,
            size,
            status: DropStatus::Unsupported(
                "DRM download ticket. Drop the DRM-free EPUB instead.".into(),
            ),
            local: None,
            drive: None,
        };
    }
    if kind == DropKind::Unsupported {
        return DropEntry {
            source: DropSource::Local,
            name,
            path: path.to_path_buf(),
            kind,
            size,
            status: DropStatus::Unsupported(
                "Unsupported file type. Drop a PDF, EPUB, or audio file.".into(),
            ),
            local: None,
            drive: None,
        };
    }
    let limit = max_bytes_for_kind(kind);
    if size > limit {
        return DropEntry {
            source: DropSource::Local,
            name,
            path: path.to_path_buf(),
            kind,
            size,
            status: DropStatus::Oversized(format!(
                "File exceeds the {} MiB limit.",
                limit / (1024 * 1024)
            )),
            local: None,
            drive: None,
        };
    }
    if size == 0 {
        return DropEntry {
            source: DropSource::Local,
            name,
            path: path.to_path_buf(),
            kind,
            size: 0,
            status: DropStatus::Unreadable(
                "Empty or still being written. Refresh when finished.".into(),
            ),
            local: None,
            drive: None,
        };
    }
    let opened = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(_) => {
            return DropEntry {
                source: DropSource::Local,
                name,
                path: path.to_path_buf(),
                kind,
                size,
                status: DropStatus::Unreadable("File cannot be read.".into()),
                local: None,
                drive: None,
            };
        }
    };
    let Ok(fmeta) = opened.metadata() else {
        return DropEntry {
            source: DropSource::Local,
            name,
            path: path.to_path_buf(),
            kind,
            size,
            status: DropStatus::Unreadable("File cannot be read.".into()),
            local: None,
            drive: None,
        };
    };
    let before = LocalFingerprint::from_meta(&meta);
    let after = LocalFingerprint::from_meta(&fmeta);
    if !fmeta.is_file() || before != after {
        return DropEntry {
            source: DropSource::Local,
            name,
            path: path.to_path_buf(),
            kind,
            size: fmeta.len(),
            status: DropStatus::Unreadable("File is still changing. Refresh when finished.".into()),
            local: Some(after),
            drive: None,
        };
    }
    let mut entry = DropEntry {
        source: DropSource::Local,
        name,
        path: path.to_path_buf(),
        kind,
        size,
        status: DropStatus::Ready,
        local: Some(after),
        drive: None,
    };
    if let Some(lib) = library
        && let Some(sha256) = receipts.match_entry(&entry, lib)
    {
        entry.status = DropStatus::AlreadyInLibrary { sha256 };
    }
    entry
}

pub(crate) fn drive_entries_from_listing(
    listing: &service::DriveDropListing,
    library: Option<&Path>,
) -> Vec<DropEntry> {
    let receipts = library.map(ReceiptStore::load).unwrap_or_default();
    listing
        .entries
        .iter()
        .map(|row| {
            let kind = DropKind::from_drive_str(&row.kind);
            let status = match row.status.as_str() {
                "ready" => DropStatus::Ready,
                "ambiguous" => DropStatus::Ambiguous(row.reason.clone()),
                "oversized" => DropStatus::Oversized(row.reason.clone()),
                "unreadable" => DropStatus::Unreadable(row.reason.clone()),
                _ => DropStatus::Unsupported(row.reason.clone()),
            };
            let mut entry = DropEntry {
                source: DropSource::Drive,
                name: row.name.clone(),
                path: PathBuf::from(&row.path),
                kind,
                size: row.size,
                status,
                local: None,
                drive: Some(DrivePin {
                    id: row.id.clone(),
                    size: row.size,
                    modified: row.modified.clone(),
                    md5: row.md5.clone(),
                }),
            };
            if matches!(entry.status, DropStatus::Ready)
                && let Some(lib) = library
                && let Some(sha256) = receipts.match_entry(&entry, lib)
            {
                entry.status = DropStatus::AlreadyInLibrary { sha256 };
            }
            entry
        })
        .collect()
}

fn ensure_free_space_with_reserve(dir: &Path, additional: u64, reserve: u64) -> Result<(), String> {
    let file = File::open(dir).map_err(|error| format!("Cannot check free space: {error}"))?;
    let mut info = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `file` is a valid open descriptor and `fstatvfs` initializes `info` on success.
    if unsafe { libc::fstatvfs(file.as_raw_fd(), info.as_mut_ptr()) } == -1 {
        return Err(format!(
            "Cannot check free space: {}",
            io::Error::last_os_error()
        ));
    }
    // SAFETY: `fstatvfs` returned 0, so `info` is initialized.
    let info = unsafe { info.assume_init() };
    let available = u128::from(info.f_bavail) * u128::from(info.f_frsize);
    let required = u128::from(reserve) + u128::from(additional);
    if available < required {
        return Err("Keep at least 512 MiB free in Commonplace to add a file.".into());
    }
    Ok(())
}

fn verify_pdf_header(path: &Path) -> Result<(), String> {
    let mut file = File::open(path).map_err(|error| format!("Cannot read staged PDF: {error}"))?;
    let mut header = [0u8; 1024];
    let n = file
        .read(&mut header)
        .map_err(|error| format!("Cannot read staged PDF: {error}"))?;
    if !header[..n].windows(5).any(|w| w == b"%PDF-") {
        return Err("This file is not a valid PDF.".into());
    }
    Ok(())
}

pub(crate) fn title_from_filename(name: &str) -> String {
    let stem = Path::new(name)
        .file_stem()
        .and_then(OsStr::to_str)
        .unwrap_or(name);
    let cleaned: String = stem
        .chars()
        .map(|ch| if ch == '_' { ' ' } else { ch })
        .collect();
    let collapsed: String = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        name.to_owned()
    } else {
        collapsed
    }
}

#[derive(Debug)]
pub(crate) struct StagedDrop {
    pub(crate) entry: DropEntry,
    pub(crate) kind: MediaKind,
    pub(crate) sha256: String,
    pub(crate) size: u64,
    pub(crate) staged_path: PathBuf,
    pub(crate) proposed_title: String,
    _temp: Arc<tempfile::TempDir>,
}

impl Clone for StagedDrop {
    fn clone(&self) -> Self {
        Self {
            entry: self.entry.clone(),
            kind: self.kind,
            sha256: self.sha256.clone(),
            size: self.size,
            staged_path: self.staged_path.clone(),
            proposed_title: self.proposed_title.clone(),
            _temp: self._temp.clone(),
        }
    }
}

impl PartialEq for StagedDrop {
    fn eq(&self, other: &Self) -> bool {
        self.entry == other.entry
            && self.kind == other.kind
            && self.sha256 == other.sha256
            && self.size == other.size
            && self.staged_path == other.staged_path
    }
}

#[derive(Debug)]
pub(crate) enum StagedDropResult {
    Media(StagedDrop),
    ReviewMedia {
        entry: DropEntry,
        staged: Box<crate::catalogue::review::StagedMedia>,
    },
    Epub {
        entry: DropEntry,
        staged: Box<grimoire_brain::library::epub::StagedEpub>,
    },
}

/// Stage one selected drop entry into a private temporary folder inside `library`.
/// Never modifies or deletes the source file.
pub(crate) fn stage_drop_entry(
    library: &Path,
    entry: DropEntry,
    backup_state: PathBuf,
    backup_script: Option<PathBuf>,
    cancel: &AtomicBool,
    progress: service::Shared,
) -> Result<StagedDropResult, String> {
    stage_drop_entry_with_reserve(
        library,
        entry,
        backup_state,
        backup_script,
        cancel,
        progress,
        FREE_SPACE_RESERVE,
    )
}

fn stage_drop_entry_with_reserve(
    library: &Path,
    entry: DropEntry,
    backup_state: PathBuf,
    backup_script: Option<PathBuf>,
    cancel: &AtomicBool,
    progress: service::Shared,
    reserve_bytes: u64,
) -> Result<StagedDropResult, String> {
    let kind = entry
        .kind
        .media_kind()
        .ok_or_else(|| "Choose a PDF, EPUB, or audio file.".to_owned())?;
    let limit = max_bytes_for_kind(entry.kind);
    ensure_free_space_with_reserve(library, entry.size, reserve_bytes)?;
    let set_phase = |phase: &str, percent: Option<f64>| {
        if let Ok(mut shared) = progress.lock() {
            *shared = Some(Progress {
                phase: phase.into(),
                percent,
                offer: None,
            });
        }
    };

    match entry.source {
        DropSource::Local => {
            if kind == MediaKind::Epub {
                let staged = stage_local_epub(library, &entry, cancel, &progress)?;
                return Ok(StagedDropResult::Epub {
                    entry,
                    staged: Box::new(staged),
                });
            }

            let mut source = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(&entry.path)
                .map_err(|_| "This file could not be opened. Refresh and try again.".to_owned())?;
            let before_meta = source
                .metadata()
                .map_err(|_| "This file could not be inspected.".to_owned())?;
            if !before_meta.is_file() {
                return Err("Choose a regular file in Library Drop.".into());
            }
            let before = LocalFingerprint::from_meta(&before_meta);
            if let Some(pinned) = &entry.local
                && *pinned != before
            {
                return Err(
                    "This file changed since the list was loaded. Refresh and review it again."
                        .into(),
                );
            }
            if before.size == 0 || before.size > limit {
                return Err(format!(
                    "File is empty or exceeds the {} MiB limit.",
                    limit / (1024 * 1024)
                ));
            }
            ensure_free_space_with_reserve(library, before.size, reserve_bytes)?;

            let temp = tempfile::Builder::new()
                .prefix(".wros-drop-stage-")
                .tempdir_in(library)
                .map_err(|error| error.to_string())?;
            let staged_path = temp.path().join(&entry.name);
            let mut dest = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&staged_path)
                .map_err(|error| error.to_string())?;

            let mut hasher = Sha256::new();
            let mut buf = [0u8; 64 * 1024];
            let mut copied: u64 = 0;
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err("Import cancelled.".into());
                }
                let count = source
                    .read(&mut buf)
                    .map_err(|error| format!("Could not read the source file: {error}"))?;
                if count == 0 {
                    break;
                }
                copied += count as u64;
                if copied > limit {
                    return Err(format!(
                        "File exceeds the {} MiB limit.",
                        limit / (1024 * 1024)
                    ));
                }
                if copied > before.size {
                    return Err(
                        "This file changed while it was being copied. Refresh and review it again."
                            .into(),
                    );
                }
                ensure_free_space_with_reserve(library, count as u64, reserve_bytes)?;
                dest.write_all(&buf[..count])
                    .map_err(|error| error.to_string())?;
                hasher.update(&buf[..count]);
                set_phase(
                    "Checking the local copy",
                    Some((copied as f64 / before.size.max(1) as f64).min(1.0)),
                );
            }
            dest.sync_all().map_err(|error| error.to_string())?;
            drop(dest);

            let after_meta = source
                .metadata()
                .map_err(|_| "This file changed while it was being copied.".to_owned())?;
            let path_meta = fs::symlink_metadata(&entry.path)
                .map_err(|_| "This file moved or disappeared while copying.".to_owned())?;
            if copied != before.size
                || LocalFingerprint::from_meta(&after_meta) != before
                || LocalFingerprint::from_meta(&path_meta) != before
            {
                return Err(
                    "This file changed while it was being copied. Refresh and review it again."
                        .into(),
                );
            }
            if cancel.load(Ordering::Relaxed) {
                return Err("Import cancelled.".into());
            }
            if kind == MediaKind::Pdf {
                verify_pdf_header(&staged_path)?;
            }
            let sha256 = format!("{:x}", hasher.finalize());
            let proposed_title = title_from_filename(&entry.name);
            Ok(StagedDropResult::Media(StagedDrop {
                entry,
                kind,
                sha256,
                size: copied,
                staged_path,
                proposed_title,
                _temp: Arc::new(temp),
            }))
        }
        DropSource::Drive => {
            let pin = entry.drive.as_ref();
            let temp = tempfile::Builder::new()
                .prefix(".wros-drive-drop-")
                .tempdir_in(&backup_state)
                .map_err(|error| error.to_string())?;
            let output = temp.path().join(&entry.name);
            let request = Request::DriveLibraryDownload {
                remote: entry.path.to_string_lossy().into_owned(),
                destination: output.to_string_lossy().into_owned(),
                expected_id: pin.map(|p| p.id.clone()).unwrap_or_default(),
                expected_size: pin.map(|p| p.size),
                expected_modified: pin.map(|p| p.modified.clone()).unwrap_or_default(),
                expected_md5: pin.map(|p| p.md5.clone()).unwrap_or_default(),
            };
            let reply: service::DriveMediaDownload = service::execute_in(
                &request,
                cancel,
                Some(backup_state),
                Some(progress.clone()),
                backup_script,
            )?;
            let meta = fs::symlink_metadata(&output).map_err(|error| error.to_string())?;
            if !meta.is_file() || meta.len() != reply.size {
                return Err(
                    "Google Drive returned a different size for this file. Refresh and try again."
                        .into(),
                );
            }
            if cancel.load(Ordering::Relaxed) {
                return Err("Import cancelled.".into());
            }
            if kind == MediaKind::Epub {
                let staged = grimoire_brain::library::epub::stage_local(
                    library,
                    temp.path(),
                    &output,
                    cancel,
                    |copied, total| {
                        set_phase(
                            "Checking the local EPUB copy",
                            (total > 0).then(|| (copied as f64 / total as f64).min(1.0)),
                        );
                    },
                )
                .map_err(|error| error.to_string())?;
                return Ok(StagedDropResult::Epub {
                    entry,
                    staged: Box::new(staged),
                });
            }
            if kind == MediaKind::Pdf {
                verify_pdf_header(&output)?;
            }
            let proposed_title = title_from_filename(&entry.name);
            Ok(StagedDropResult::Media(StagedDrop {
                entry,
                kind,
                sha256: reply.sha256,
                size: reply.size,
                staged_path: output,
                proposed_title,
                _temp: Arc::new(temp),
            }))
        }
    }
}

fn stage_local_epub(
    library: &Path,
    entry: &DropEntry,
    cancel: &AtomicBool,
    progress: &service::Shared,
) -> Result<grimoire_brain::library::epub::StagedEpub, String> {
    let parent = entry
        .path
        .parent()
        .ok_or_else(|| "Choose an EPUB file.".to_owned())?;
    let pin = entry.local.as_ref().map(LocalFingerprint::to_epub_pin);
    grimoire_brain::library::epub::stage_local_pinned(
        library,
        parent,
        &entry.path,
        pin,
        cancel,
        |copied, total| {
            if let Ok(mut shared) = progress.lock() {
                *shared = Some(Progress {
                    phase: "Checking the local EPUB copy".into(),
                    percent: (total > 0).then(|| (copied as f64 / total as f64).min(1.0)),
                    offer: None,
                });
            }
        },
    )
    .map_err(|error| {
        let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(error.as_ref());
        while let Some(cause) = cur {
            if cause
                .downcast_ref::<io::Error>()
                .is_some_and(|io_err| io_err.kind() == io::ErrorKind::NotFound)
            {
                return "That EPUB file is no longer there. Press R to rescan.".to_owned();
            }
            cur = cause.source();
        }
        error.to_string()
    })
}

/// What the review says when the Library copy it would open has lost its
/// stored file. The kind comes from the dropped file, so a WAV is never
/// called a PDF.
fn missing_stored_file(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Pdf => "The PDF's stored file is missing.",
        MediaKind::Epub => "The EPUB's stored file is missing.",
        MediaKind::Audio => "The audio's stored file is missing.",
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DropReview {
    pub(crate) staged: StagedDrop,
    pub(crate) existing: Option<(EditionKey, String)>,
    pub(crate) choice: usize,
}

impl DropReview {
    pub(crate) fn actions(&self) -> Vec<&'static str> {
        if self.existing.is_some() {
            vec!["Open existing copy in Library", "Review details…", "Cancel"]
        } else {
            vec!["Review details…", "Cancel"]
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DropInboxState {
    pub(crate) local_dir: PathBuf,
    pub(crate) local_notice: Option<String>,
    pub(crate) local_entries: Vec<DropEntry>,
    pub(crate) local_total: usize,
    pub(crate) local_offset: usize,
    pub(crate) local_has_more: bool,
    pub(crate) drive_notice: Option<String>,
    pub(crate) drive_entries: Vec<DropEntry>,
    pub(crate) drive_total: usize,
    pub(crate) drive_offset: usize,
    pub(crate) drive_has_more: bool,
    pub(crate) prev_offsets: Vec<(usize, usize)>,
    pub(crate) drive_job: Option<Job<service::DriveDropListing>>,
    pub(crate) stage_job: Option<(DropEntry, Job<StagedDropResult>)>,
    pub(crate) review: Option<DropReview>,
    pub(crate) error: Option<(String, Option<DropEntry>)>,
    pub(crate) row_hits: std::cell::RefCell<Vec<(Rect, usize)>>,
}

impl DropInboxState {
    pub(crate) fn visible_entries(&self) -> Vec<&DropEntry> {
        self.local_entries
            .iter()
            .chain(self.drive_entries.iter())
            .collect()
    }

    pub(crate) fn has_next_page(&self) -> bool {
        self.local_has_more || self.drive_has_more
    }

    pub(crate) fn has_prev_page(&self) -> bool {
        self.local_offset > 0 || self.drive_offset > 0
    }
}

pub(crate) fn find_edition_by_hash(
    store: &mut PagedBrain,
    sha256: &str,
) -> Option<(EditionKey, String)> {
    for kind in [
        grimoire_brain::library::MediaKind::Pdf,
        grimoire_brain::library::MediaKind::Epub,
        grimoire_brain::library::MediaKind::Audio,
    ] {
        if let Ok(Some(key)) = store.edition_with_media(sha256, kind) {
            let title = store
                .work_editions(key.work)
                .ok()
                .and_then(|editions| {
                    editions
                        .into_iter()
                        .find(|(k, _)| *k == key)
                        .map(|(_, ed)| ed.title().to_owned())
                })
                .unwrap_or_else(|| "Library edition".to_owned());
            return Some((key, title));
        }
    }
    None
}

impl App {
    pub(crate) fn reviewing_drops(&self) -> bool {
        matches!(
            self.overlay,
            Overlay::Import(ImportState {
                stage: ImportStage::DropInbox(_),
                ..
            })
        )
    }

    pub(crate) fn open_library_drops(&mut self) {
        self.overlay = Overlay::None;
        self.switch_desk_view(DeskView::Read);
        if self.desk_view != DeskView::Read
            || self.commonplace.read.has_panel()
            || self.pdf_book_open()
            || self.epub_book_open()
        {
            self.msg = "Return to Library before reviewing drops.".into();
            return;
        }
        if self.commonplace.store.is_none() {
            self.msg = "Commonplace is unavailable.".into();
            return;
        }
        self.import_media.epub = None;
        self.import_media.pending = None;
        self.import_media.refresh = false;
        let state = self.scan_inboxes(0, 0);
        self.overlay = Overlay::Import(ImportState {
            stage: ImportStage::DropInbox(Box::new(state)),
            open_on_enter: None,
            sel: 0,
        });
    }

    fn scan_inboxes(&self, local_offset: usize, drive_offset: usize) -> DropInboxState {
        let library = self
            .commonplace
            .store
            .as_ref()
            .and_then(|store| store.library_root().ok())
            .map(Path::to_path_buf);
        let local_dir = local_drop_dir();
        let local = scan_local_inbox(&local_dir, library.as_deref(), local_offset, DROP_PAGE_SIZE);
        let (drive_notice, drive_job) = if !self.deck.shell.backup.status.google_connected {
            (
                Some("Google Drive is not connected. Link it in Settings to check WrOS/Library Drop.".into()),
                None,
            )
        } else {
            let request = Request::DriveLibraryDrop {
                offset: drive_offset,
                limit: DROP_PAGE_SIZE,
            };
            let backup = &self.deck.shell.backup;
            let state = backup.state.clone();
            let script = backup.script.clone();
            match service::spawn_work("drive-library-drop", move |cancel, progress| {
                service::execute_in(&request, cancel, Some(state), Some(progress), script)
            }) {
                Ok(job) => (None, Some(job)),
                Err(error) => (Some(error), None),
            }
        };
        DropInboxState {
            local_dir,
            local_notice: local.notice,
            local_entries: local.entries,
            local_total: local.total,
            local_offset: local.offset,
            local_has_more: local.has_more,
            drive_notice,
            drive_entries: Vec::new(),
            drive_total: 0,
            drive_offset,
            drive_has_more: false,
            prev_offsets: Vec::new(),
            drive_job,
            stage_job: None,
            review: None,
            error: None,
            row_hits: std::cell::RefCell::new(Vec::new()),
        }
    }

    pub(super) fn on_drop_inbox_key(&mut self, key: Key) {
        let Overlay::Import(ImportState {
            stage: ImportStage::DropInbox(inbox),
            sel,
            ..
        }) = &mut self.overlay
        else {
            return;
        };

        // 1. Active staging/download job: Esc cancels immediately.
        if let Some((_, job)) = &inbox.stage_job {
            if key == Key::Esc {
                job.cancel();
                *sel = 3;
            }
            return;
        }

        // 2. Error sub-screen: r retries, R refreshes, Esc returns to list.
        if let Some((_, retry_entry)) = inbox.error.clone() {
            match key {
                Key::Char('r') if retry_entry.is_some() => {
                    inbox.error = None;
                    if let Some(entry) = retry_entry {
                        self.start_stage_drop(entry);
                    }
                }
                Key::Char('R') | Key::Char('r') => {
                    let next = self.scan_inboxes(0, 0);
                    self.overlay = Overlay::Import(ImportState {
                        stage: ImportStage::DropInbox(Box::new(next)),
                        open_on_enter: None,
                        sel: 0,
                    });
                }
                Key::Esc | Key::Enter => {
                    inbox.error = None;
                }
                _ => {}
            }
            return;
        }

        // 3. Per-file confirmation review sub-screen.
        if let Some(review) = &mut inbox.review {
            let count = review.actions().len();
            if list_nav(key, &mut review.choice, count, RING) {
                return;
            }
            match key {
                Key::Esc => {
                    inbox.review = None;
                    self.msg = "Drop import cancelled. Source file left untouched.".into();
                }
                Key::Enter | Key::Char(' ') => {
                    let review = inbox.review.take();
                    if let Some(review) = review {
                        self.confirm_drop_review(review);
                    }
                }
                _ => {}
            }
            return;
        }

        // 4. Main inbox list. Let PageUp/PageDown page before row navigation
        // when another page exists in that direction.
        let paging = (key == Key::PageDown && inbox.has_next_page())
            || (key == Key::PageUp && inbox.has_prev_page());
        let total = inbox.visible_entries().len();
        if !paging && total > 0 && list_nav(key, sel, total, LIST) {
            return;
        }
        match key {
            Key::Esc => self.overlay = Overlay::None,
            Key::Char('r') | Key::Char('R') => {
                let lo = inbox.local_offset;
                let doff = inbox.drive_offset;
                let prev_offsets = std::mem::take(&mut inbox.prev_offsets);
                let mut next = self.scan_inboxes(lo, doff);
                next.prev_offsets = prev_offsets;
                self.overlay = Overlay::Import(ImportState {
                    stage: ImportStage::DropInbox(Box::new(next)),
                    open_on_enter: None,
                    sel: 0,
                });
            }
            Key::Char('n') | Key::PageDown if inbox.has_next_page() => {
                let mut prev_offsets = std::mem::take(&mut inbox.prev_offsets);
                prev_offsets.push((inbox.local_offset, inbox.drive_offset));
                let lo = if inbox.local_has_more {
                    inbox.local_offset + DROP_PAGE_SIZE
                } else {
                    inbox.local_offset
                };
                let doff = if inbox.drive_has_more {
                    inbox.drive_offset + DROP_PAGE_SIZE
                } else {
                    inbox.drive_offset
                };
                let mut next = self.scan_inboxes(lo, doff);
                next.prev_offsets = prev_offsets;
                self.overlay = Overlay::Import(ImportState {
                    stage: ImportStage::DropInbox(Box::new(next)),
                    open_on_enter: None,
                    sel: 0,
                });
            }
            Key::Char('p') | Key::PageUp if inbox.has_prev_page() => {
                let mut prev_offsets = std::mem::take(&mut inbox.prev_offsets);
                let (lo, doff) = prev_offsets.pop().unwrap_or((
                    inbox.local_offset.saturating_sub(DROP_PAGE_SIZE),
                    inbox.drive_offset.saturating_sub(DROP_PAGE_SIZE),
                ));
                let mut next = self.scan_inboxes(lo, doff);
                next.prev_offsets = prev_offsets;
                self.overlay = Overlay::Import(ImportState {
                    stage: ImportStage::DropInbox(Box::new(next)),
                    open_on_enter: None,
                    sel: 0,
                });
            }
            Key::Enter | Key::Char(' ') => {
                let chosen = inbox.visible_entries().get(*sel).cloned().cloned();
                if let Some(entry) = chosen {
                    if let Some(reason) = entry.status.reason() {
                        inbox.error = Some((format!("{}: {reason}", entry.name), None));
                    } else {
                        self.start_stage_drop(entry);
                    }
                }
            }
            _ => {}
        }
    }

    fn start_stage_drop(&mut self, entry: DropEntry) {
        let Some(library) = self
            .commonplace
            .store
            .as_ref()
            .and_then(|store| store.library_root().ok())
            .map(Path::to_path_buf)
        else {
            self.msg = "Commonplace is unavailable.".into();
            return;
        };
        let backup = &self.deck.shell.backup;
        let state = backup.state.clone();
        let script = backup.script.clone();
        let entry_for_worker = entry.clone();
        let job = service::spawn_work("drop-stage", move |cancel, progress| {
            stage_drop_entry(&library, entry_for_worker, state, script, cancel, progress)
        });
        let Overlay::Import(ImportState {
            stage: ImportStage::DropInbox(inbox),
            sel,
            ..
        }) = &mut self.overlay
        else {
            return;
        };
        match job {
            Ok(job) => {
                inbox.stage_job = Some((entry, job));
                inbox.error = None;
                *sel = 0;
            }
            Err(error) => {
                inbox.error = Some((error, Some(entry)));
            }
        }
    }

    pub(super) fn tick_drop_inbox(&mut self) {
        let library = self
            .commonplace
            .store
            .as_ref()
            .and_then(|store| store.library_root().ok())
            .map(Path::to_path_buf);

        let Overlay::Import(ImportState {
            stage: ImportStage::DropInbox(inbox),
            sel,
            ..
        }) = &mut self.overlay
        else {
            return;
        };

        // 1. Poll Drive listing job.
        if let Some(job) = &inbox.drive_job {
            match job.result.try_recv() {
                Ok(Ok(listing)) => {
                    inbox.drive_job = None;
                    inbox.drive_total = listing.total;
                    inbox.drive_offset = listing.offset;
                    inbox.drive_has_more = listing.has_more;
                    if listing.missing_folder {
                        inbox.drive_notice =
                            Some("WrOS/Library Drop was not found on Google Drive.".into());
                        inbox.drive_entries.clear();
                    } else {
                        inbox.drive_notice = None;
                        inbox.drive_entries =
                            drive_entries_from_listing(&listing, library.as_deref());
                    }
                }
                Ok(Err(error)) => {
                    inbox.drive_job = None;
                    inbox.drive_notice = Some(error);
                    inbox.drive_entries.clear();
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    inbox.drive_job = None;
                    inbox.drive_notice = Some("Google Drive listing stopped.".into());
                }
            }
        }

        // 2. Poll active staging/download job.
        let stage_done = if let Some((_, job)) = &inbox.stage_job {
            match job.result.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err("The staging worker stopped.".into())),
            }
        } else {
            None
        };

        let Some(result) = stage_done else {
            return;
        };
        let cancelled = *sel == 3;
        *sel = 0;
        let Some((entry, _)) = inbox.stage_job.take() else {
            return;
        };
        if cancelled {
            self.msg = "Drop import cancelled.".into();
            return;
        }
        match result {
            Ok(StagedDropResult::ReviewMedia { entry, staged }) => {
                let project = self.project.root.clone();
                self.overlay = Overlay::None;
                use crate::app::read::pdf::review::{MediaPurpose, MediaTarget};
                let target = MediaTarget {
                    project,
                    purpose: MediaPurpose::Add(None),
                };
                self.review_staged_media(target, *staged);
                self.set_pdf_drop(entry);
            }
            Ok(StagedDropResult::Epub { entry, staged }) => {
                self.overlay = Overlay::None;
                self.review_drop_epub(entry, *staged);
            }
            Ok(StagedDropResult::Media(staged)) => {
                let existing = self
                    .commonplace
                    .store
                    .as_mut()
                    .and_then(|store| find_edition_by_hash(store, &staged.sha256));
                if let Overlay::Import(ImportState {
                    stage: ImportStage::DropInbox(inbox),
                    ..
                }) = &mut self.overlay
                {
                    inbox.review = Some(DropReview {
                        staged,
                        existing,
                        choice: 0,
                    });
                }
            }
            Err(error) => {
                if let Overlay::Import(ImportState {
                    stage: ImportStage::DropInbox(inbox),
                    ..
                }) = &mut self.overlay
                {
                    inbox.error = Some((error, Some(entry)));
                }
            }
        }
    }

    fn confirm_drop_review(&mut self, review: DropReview) {
        let actions = review.actions();
        let chosen = actions.get(review.choice).copied().unwrap_or("Cancel");
        if chosen == "Cancel" {
            self.msg = "Drop import cancelled. Source file left untouched.".into();
            return;
        }
        let Some(store) = self.commonplace.store.as_mut() else {
            self.msg = "Commonplace is unavailable.".into();
            return;
        };
        let library = store.library_root().ok().map(Path::to_path_buf);

        if chosen == "Open existing copy in Library"
            && let Some((key, title)) = review.existing
        {
            self.msg = match store
                .ensure_media_available(key, &review.staged.sha256)
                .map_err(|err| {
                    if err.to_string() == grimoire_brain::bounded_store::MISSING_ATTACHMENT {
                        let stored = store.media_attachments(key).ok().and_then(|files| {
                            files
                                .into_iter()
                                .find(|f| f.media.sha256 == review.staged.sha256)
                        });
                        match stored {
                            Some(file) => anyhow::anyhow!(missing_stored_file(file.media.kind)),
                            None => anyhow::Error::msg(err),
                        }
                    } else {
                        anyhow::Error::msg(err)
                    }
                })
                .and_then(|notice| {
                    self.commonplace
                        .read
                        .select_filed_edition(store, key)
                        .map(|()| notice)
                }) {
                Ok(notice) => {
                    self.overlay = Overlay::None;
                    let status = if review
                        .staged
                        .entry
                        .try_record_saved(store, &review.staged.sha256)
                        .is_ok()
                    {
                        "Already in Library"
                    } else {
                        "Edition selected. Drop receipt not saved. The file may appear again"
                    };
                    match notice {
                        Some(note) => format!("{note} · {status} · {title}"),
                        None => format!("{status} · {title}"),
                    }
                }
                Err(e) => e.to_string(),
            };
            return;
        }
        let Some(library) = library else {
            return;
        };
        let staged = review.staged;
        let entry = staged.entry.clone();
        let job = service::spawn_work("Media import", move |cancel, _| {
            let (source_path, expected_sha, entry, held_stage) =
                if staged.entry.source == DropSource::Local {
                    let path = staged.entry.path.clone();
                    let sha = staged.sha256.clone();
                    let entry = staged.entry.clone();
                    // Release the first local staging copy before creating the review-ready
                    // copy so only one copy plus the 512 MiB reserve is required on disk.
                    drop(staged);
                    (path, sha, entry, None)
                } else {
                    (
                        staged.staged_path.clone(),
                        staged.sha256.clone(),
                        staged.entry.clone(),
                        Some(staged),
                    )
                };
            let media = if entry.source == DropSource::Local
                && source_path.file_name().and_then(|n| n.to_str()).is_none()
            {
                crate::catalogue::review::stage_local_media_named(
                    &library,
                    &source_path,
                    &entry.name,
                    cancel,
                )?
            } else {
                crate::catalogue::review::stage_local_media(&library, &source_path, cancel)?
            };
            if media.media.sha256 != expected_sha {
                return Err("The staged copy changed. Refresh and try again.".into());
            }
            drop(held_stage);
            Ok(StagedDropResult::ReviewMedia {
                entry,
                staged: Box::new(media),
            })
        });
        match job {
            Ok(job) => {
                if let Overlay::Import(ImportState {
                    stage: ImportStage::DropInbox(inbox),
                    sel,
                    ..
                }) = &mut self.overlay
                {
                    inbox.stage_job = Some((entry, job));
                    *sel = 0;
                }
            }
            Err(error) => {
                if let Overlay::Import(ImportState {
                    stage: ImportStage::DropInbox(inbox),
                    ..
                }) = &mut self.overlay
                {
                    inbox.error = Some((error, Some(entry)));
                } else {
                    self.msg = error;
                }
            }
        }
    }
}
impl DropEntry {
    pub(in crate::app) fn record_saved(&self, store: &PagedBrain, hash: &str) {
        if let Ok(lib) = store.library_root() {
            let mut receipts = ReceiptStore::load(lib);
            receipts.record(self, hash);
            let _ = receipts.save(lib);
        }
    }

    fn try_record_saved(&self, store: &PagedBrain, hash: &str) -> anyhow::Result<()> {
        let lib = store.library_root().map_err(anyhow::Error::msg)?;
        let mut receipts = ReceiptStore::load(lib);
        receipts.record(self, hash);
        // A verified read without a backup link is enough to select the
        // edition, but a subsequent scan cannot recognize that receipt.
        if receipts.match_entry(self, lib).as_deref() != Some(hash) {
            anyhow::bail!("Drop receipt cannot be matched");
        }
        receipts.save(lib)?;
        Ok(())
    }
}

impl App {
    pub(in crate::app) fn drop_inbox_click(&mut self, x: u16, y: u16) -> bool {
        let Overlay::Import(ImportState {
            stage: ImportStage::DropInbox(inbox),
            sel,
            ..
        }) = &mut self.overlay
        else {
            return false;
        };
        if inbox.stage_job.is_some() || inbox.error.is_some() {
            return true;
        }
        let hit_row = inbox
            .row_hits
            .borrow()
            .iter()
            .find(|(rect, _)| crate::app::hit(*rect, x, y))
            .map(|(_, idx)| *idx);
        if let Some(idx) = hit_row {
            if let Some(review) = &mut inbox.review {
                if idx < review.actions().len() {
                    review.choice = idx;
                }
            } else if idx < inbox.visible_entries().len() {
                *sel = idx;
            }
        }
        true
    }
}
pub(super) fn draw_drop_inbox(
    f: &mut Frame,
    inbox: &DropInboxState,
    sel: usize,
    area: Rect,
    t: &Theme,
) {
    let box_area = centred(area, 96.min(area.width.saturating_sub(4)), 22);
    f.render_widget(Clear, box_area);
    let block = pane_block("REVIEW DROPS", true, t);
    let inner = block.inner(box_area);
    f.render_widget(block, box_area);
    let width = inner.width.saturating_sub(2) as usize;
    inbox.row_hits.borrow_mut().clear();
    let mut lines = Vec::new();
    let mut rows = Vec::new();
    let mut active_sel = sel;
    let mut hint = " ↑↓ move   ↵ review   r refresh   esc close";
    let mut say = |text: String| {
        for row in wrap_words(&text, width) {
            lines.push(Line::from(Span::styled(
                format!(" {row}"),
                Style::default().fg(t.text),
            )));
        }
    };

    if let Some((entry, job)) = &inbox.stage_job {
        say(format!(
            "Staging {} from {}…",
            entry.name,
            entry.source.label()
        ));
        say(job.status_line());
        hint = if sel == 3 {
            say("Cancelling and removing the unfinished copy…".into());
            " please wait for cleanup"
        } else {
            " esc cancel"
        };
    } else if let Some((message, retry)) = &inbox.error {
        say(message.clone());
        hint = if retry.is_some() {
            " r retry   R refresh   esc back"
        } else {
            " R refresh   ↵ or esc back"
        };
    } else if let Some(review) = &inbox.review {
        say(format!("Source: {}", review.staged.entry.source.label()));
        say(format!(
            "File: {} ({} · {} bytes)",
            review.staged.entry.name,
            review.staged.entry.kind.label(),
            review.staged.size
        ));
        if let Some((_, title)) = &review.existing {
            say(format!("Already in Library: {title}"));
        } else {
            say(format!("Proposed title: {}", review.staged.proposed_title));
        }
        say("The source file stays untouched in the inbox.".into());
        rows = review.actions().into_iter().map(str::to_string).collect();
        active_sel = review.choice;
        hint = " ↑↓ choose   ↵ confirm   esc cancel";
    } else {
        say(format!(
            "Local: {} ({}) · Drive: WrOS/Library Drop ({})",
            books::pretty(&inbox.local_dir),
            inbox.local_total,
            if inbox.drive_job.is_some() {
                "checking…".to_owned()
            } else {
                inbox.drive_total.to_string()
            }
        ));
        if let Some(notice) = &inbox.local_notice {
            say(format!("Local: {notice}"));
        }
        if let Some(notice) = &inbox.drive_notice {
            say(format!("Drive: {notice}"));
        } else if let Some(job) = &inbox.drive_job {
            say(job.status_line());
        }
        for entry in inbox.visible_entries() {
            let tag = match entry.source {
                DropSource::Local => "Local",
                DropSource::Drive => "Drive",
            };
            let detail = match &entry.status {
                DropStatus::Ready => format!("{} · {}", entry.kind.label(), entry.status.badge()),
                DropStatus::AlreadyInLibrary { .. } => {
                    format!("{} · Already in Library", entry.kind.label())
                }
                _ => format!(
                    "{} · {}",
                    entry.status.badge(),
                    entry.status.reason().unwrap_or("")
                ),
            };
            rows.push(format!("[{tag}] {} · {detail}", entry.name));
        }
        if rows.is_empty() && inbox.drive_job.is_none() {
            say("No files in either drop folder.".into());
        }
        if inbox.has_next_page() || inbox.has_prev_page() {
            hint = " ↑↓ move   ↵ review   r refresh   n/p page   esc close";
        }
    }

    lines.push(Line::from(""));
    let room = (inner.height as usize)
        .saturating_sub(lines.len() + 2)
        .max(1);
    let start = (active_sel + 1).saturating_sub(room);
    let mut hits = inbox.row_hits.borrow_mut();
    for (i, row) in rows.iter().enumerate().skip(start).take(room) {
        let row_y = inner.y.saturating_add(lines.len() as u16);
        if row_y < inner.bottom() {
            hits.push((
                Rect {
                    x: inner.x,
                    y: row_y,
                    width: inner.width,
                    height: 1,
                },
                i,
            ));
        }
        let on = i == active_sel;
        let text = format!(" {} {}", if on { "▸" } else { " " }, row);
        lines.push(Line::from(Span::styled(
            truncate(&text, inner.width as usize),
            if on {
                Style::default().fg(t.accent).bg(t.sel)
            } else {
                Style::default().fg(t.text)
            },
        )));
    }
    drop(hits);
    lines.push(Line::from(""));
    lines.push(hint_line(hint, t));
    f.render_widget(Paragraph::new(lines), inner);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn sample_pdf(body: &[u8]) -> Vec<u8> {
        let mut bytes = b"%PDF-1.7\n".to_vec();
        bytes.extend_from_slice(body);
        bytes
    }

    #[test]
    fn cr262_4968535332_a_missing_stored_audio_file_is_not_called_a_pdf() {
        assert_eq!(
            missing_stored_file(MediaKind::Audio),
            "The audio's stored file is missing."
        );
        assert_eq!(
            missing_stored_file(MediaKind::Pdf),
            "The PDF's stored file is missing."
        );
        assert!(!missing_stored_file(MediaKind::Epub).contains("PDF"));
    }

    #[test]
    fn local_scan_handles_symlinks_subfolders_empty_and_unsupported_files() {
        let temp = tempfile::tempdir().unwrap();
        let drop_dir = temp.path().join("Library Drop");
        let library = temp.path().join("Commonplace");
        fs::create_dir_all(&drop_dir).unwrap();
        fs::create_dir_all(&library).unwrap();

        let outside = temp.path().join("outside.pdf");
        fs::write(&outside, sample_pdf(b"secret")).unwrap();
        symlink(&outside, drop_dir.join("linked.pdf")).unwrap();

        fs::write(drop_dir.join("paper.pdf"), sample_pdf(b"good")).unwrap();
        fs::write(drop_dir.join("talk.mp3"), b"ID3audio").unwrap();
        fs::write(drop_dir.join("empty.pdf"), b"").unwrap();
        fs::write(drop_dir.join("ticket.acsm"), b"drm").unwrap();
        fs::write(drop_dir.join("notes.txt"), b"txt").unwrap();
        fs::write(drop_dir.join(".hidden.pdf"), sample_pdf(b"hidden")).unwrap();
        fs::create_dir(drop_dir.join("nested")).unwrap();
        fs::write(drop_dir.join("nested/deep.pdf"), sample_pdf(b"deep")).unwrap();

        let scan = scan_local_inbox(&drop_dir, Some(&library), 0, 50);
        assert_eq!(scan.total, 7);
        assert!(!scan.has_more);
        let by_name: std::collections::HashMap<_, _> = scan
            .entries
            .iter()
            .map(|entry| (entry.name.as_str(), entry))
            .collect();
        assert!(!by_name.contains_key(".hidden.pdf"));
        assert!(!by_name.contains_key("deep.pdf"));
        assert_eq!(by_name["paper.pdf"].status, DropStatus::Ready);
        assert_eq!(by_name["talk.mp3"].status, DropStatus::Ready);
        assert_eq!(by_name["talk.mp3"].kind, DropKind::Audio);
        assert!(matches!(
            by_name["linked.pdf"].status,
            DropStatus::Unreadable(_)
        ));
        assert!(matches!(
            by_name["empty.pdf"].status,
            DropStatus::Unreadable(_)
        ));
        assert!(matches!(
            by_name["ticket.acsm"].status,
            DropStatus::Unsupported(_)
        ));
        assert!(matches!(
            by_name["notes.txt"].status,
            DropStatus::Unsupported(_)
        ));
        assert!(matches!(
            by_name["nested"].status,
            DropStatus::Unsupported(_)
        ));
    }

    #[test]
    fn local_scan_paginates_bounded_batches() {
        let temp = tempfile::tempdir().unwrap();
        let drop_dir = temp.path().join("Library Drop");
        fs::create_dir_all(&drop_dir).unwrap();
        for i in 0..5 {
            fs::write(drop_dir.join(format!("doc-{i}.pdf")), sample_pdf(b"x")).unwrap();
        }
        let page1 = scan_local_inbox(&drop_dir, None, 0, 2);
        assert_eq!(page1.total, 5);
        assert_eq!(page1.entries.len(), 2);
        assert!(page1.has_more);
        let page2 = scan_local_inbox(&drop_dir, None, 2, 2);
        assert_eq!(page2.entries.len(), 2);
        assert!(page2.has_more);
        let page3 = scan_local_inbox(&drop_dir, None, 4, 2);
        assert_eq!(page3.entries.len(), 1);
        assert!(!page3.has_more);
    }

    #[test]
    fn growing_file_after_scan_is_refused_and_leaves_source_untouched() {
        let temp = tempfile::tempdir().unwrap();
        let drop_dir = temp.path().join("Library Drop");
        let library = temp.path().join("Commonplace");
        fs::create_dir_all(&drop_dir).unwrap();
        fs::create_dir_all(&library).unwrap();
        let file = drop_dir.join("growing.pdf");
        fs::write(&file, sample_pdf(b"initial")).unwrap();

        let scan = scan_local_inbox(&drop_dir, Some(&library), 0, 50);
        let entry = scan.entries[0].clone();
        assert_eq!(entry.status, DropStatus::Ready);

        // Simulate file still growing before user opens it for staging.
        let mut handle = OpenOptions::new().append(true).open(&file).unwrap();
        handle.write_all(b"-more-bytes").unwrap();
        handle.sync_all().unwrap();
        drop(handle);

        let err = stage_drop_entry_with_reserve(
            &library,
            entry,
            temp.path().join("backup-state"),
            None,
            &AtomicBool::new(false),
            service::Shared::default(),
            0,
        )
        .unwrap_err();
        assert!(err.contains("changed since the list was loaded"), "{err}");
        // Source file stays untouched and no leftover staging directories remain.
        assert_eq!(fs::read(&file).unwrap(), sample_pdf(b"initial-more-bytes"));
        assert_eq!(fs::read_dir(&library).unwrap().count(), 0);
    }

    #[test]
    fn opening_a_duplicate_drop_shows_the_readable_copy_warning() {
        check_duplicate_drop(None, false);
    }

    #[test]
    fn a_verified_read_without_a_backup_does_not_confirm_a_drop_receipt() {
        check_duplicate_drop(Some(true), false);
    }

    #[test]
    fn a_backup_alone_does_not_confirm_a_drop_when_readable_repair_is_denied() {
        check_duplicate_drop(Some(false), false);
    }

    #[test]
    fn missing_duplicate_names_the_stored_pdf_even_for_an_audio_drop() {
        check_duplicate_drop(None, true);
    }

    fn check_duplicate_drop(blocked_backup: Option<bool>, missing: bool) {
        let temp = tempfile::tempdir().unwrap();
        let drop_dir = temp.path().join("Library Drop");
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        fs::create_dir_all(&drop_dir).unwrap();
        fs::create_dir_all(&library).unwrap();
        fs::create_dir_all(&cache).unwrap();

        let payload = sample_pdf(b"confirmed-paper-bytes");
        let source_file = drop_dir.join("Estuary.pdf");
        fs::write(&source_file, &payload).unwrap();

        let scan = scan_local_inbox(&drop_dir, Some(&library), 0, 50);
        let entry = scan.entries[0].clone();
        let staged = match stage_drop_entry_with_reserve(
            &library,
            entry.clone(),
            temp.path().join("backup-state"),
            None,
            &AtomicBool::new(false),
            service::Shared::default(),
            0,
        )
        .unwrap()
        {
            StagedDropResult::Media(media) => media,
            StagedDropResult::Epub { .. } | StagedDropResult::ReviewMedia { .. } => {
                panic!("expected pdf")
            }
        };

        // Confirm import into Commonplace store.
        let mut store = PagedBrain::open_library(&library, &cache).unwrap();
        let key = store
            .create_work(
                Place::default(),
                Edition::new(
                    bibliography_for_work(Builtin::Book, &staged.proposed_title, &[]),
                    1,
                ),
            )
            .unwrap();

        let pending = grimoire_brain::library::filing::stage_local_media(
            &library,
            &drop_dir,
            &source_file,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        store
            .import_media_staged(
                grimoire_brain::bounded_store::MediaDestination::Existing(key),
                &pending,
                false,
            )
            .unwrap();
        let filed = library.join(
            store.media_attachments(key).unwrap()[0]
                .filed_path
                .as_ref()
                .unwrap(),
        );
        let backup = library.join("files").join(&staged.sha256);
        let mut staged = staged;
        if missing {
            fs::remove_file(&backup).unwrap();
            fs::remove_file(&filed).unwrap();
            staged.kind = MediaKind::Audio;
        } else if let Some(remove_backup) = blocked_backup {
            let target = if remove_backup { &backup } else { &filed };
            fs::remove_file(target).unwrap();
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(target.parent().unwrap(), fs::Permissions::from_mode(0o500))
                .unwrap();
        } else {
            fs::remove_file(&filed).unwrap();
            fs::write(&filed, b"outside").unwrap();
        }
        let dir = tempfile::TempDir::new().unwrap();
        grimoire_core::project::scaffold(dir.path()).unwrap();
        let project = grimoire_core::project::Project::load(dir.path()).unwrap();
        let mut app = App::with(
            project,
            crate::app::Setup {
                music: crate::music::Config::default(),
                theme: crate::theme::default_theme(),
                settings: crate::app::Settings::default(),
                background: false,
            },
        )
        .unwrap();
        app.commonplace.store = Some(store);
        app.confirm_drop_review(DropReview {
            staged,
            existing: Some((key, "Estuary".into())),
            choice: 0,
        });
        let receipts = ReceiptStore::load(&library);
        if missing {
            assert_eq!(app.msg, missing_stored_file(MediaKind::Pdf));
            assert!(receipts.receipts.is_empty());
            return;
        }
        if let Some(remove_backup) = blocked_backup {
            let (target, survivor) = if remove_backup {
                (&backup, &filed)
            } else {
                (&filed, &backup)
            };
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(target.parent().unwrap(), fs::Permissions::from_mode(0o700))
                .unwrap();
            assert!(!app.msg.contains("Edition selected"));
            assert!(app.msg.contains("write access"));
            assert!(!app.msg.contains("Already in Library"));
            assert!(receipts.receipts.is_empty());
            assert!(!target.exists());
            assert_eq!(fs::read(survivor).unwrap(), payload);
            assert_eq!(fs::read(source_file).unwrap(), payload);
            return;
        }
        assert!(receipts.match_entry(&entry, &library).is_some());
        assert!(
            app.msg
                .contains(grimoire_brain::bounded_store::READABLE_COPY_DIFFERS),
            "{}",
            app.msg
        );
        assert!(app.msg.contains("Already in Library"));
        assert_eq!(fs::read(filed).unwrap(), b"outside");
    }

    #[test]
    fn receipts_mark_already_in_library_across_restart_and_dedup_verifies_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let drop_dir = temp.path().join("Library Drop");
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        fs::create_dir_all(&drop_dir).unwrap();
        fs::create_dir_all(&library).unwrap();
        fs::create_dir_all(&cache).unwrap();

        let payload = sample_pdf(b"confirmed-paper-bytes");
        let source_file = drop_dir.join("Estuary.pdf");
        fs::write(&source_file, &payload).unwrap();

        let scan = scan_local_inbox(&drop_dir, Some(&library), 0, 50);
        let entry = scan.entries[0].clone();
        let staged = match stage_drop_entry_with_reserve(
            &library,
            entry.clone(),
            temp.path().join("backup-state"),
            None,
            &AtomicBool::new(false),
            service::Shared::default(),
            0,
        )
        .unwrap()
        {
            StagedDropResult::Media(media) => media,
            StagedDropResult::Epub { .. } | StagedDropResult::ReviewMedia { .. } => {
                panic!("expected pdf")
            }
        };

        // Confirm import into Commonplace store.
        let mut store = PagedBrain::open_library(&library, &cache).unwrap();
        let key = store
            .create_work(
                Place::default(),
                Edition::new(
                    bibliography_for_work(Builtin::Book, &staged.proposed_title, &[]),
                    1,
                ),
            )
            .unwrap();
        let attached = store.attach_media(key, &staged.staged_path).unwrap();
        assert_eq!(attached.sha256, staged.sha256);

        // Save receipt and simulate restart (fresh ReceiptStore + fresh BoundedStore).
        let mut receipts = ReceiptStore::load(&library);
        receipts.record(&entry, &staged.sha256);
        receipts.save(&library).unwrap();
        drop(store);

        let rescan = scan_local_inbox(&drop_dir, Some(&library), 0, 50);
        assert_eq!(
            rescan.entries[0].status,
            DropStatus::AlreadyInLibrary {
                sha256: staged.sha256.clone()
            }
        );

        // Exact duplicate dropped under a different filename is still caught by byte hash.
        fs::write(drop_dir.join("Estuary_copy.pdf"), &payload).unwrap();
        let mut reopened = PagedBrain::open_library(&library, &cache).unwrap();
        let found = find_edition_by_hash(&mut reopened, &staged.sha256);
        assert_eq!(found, Some((key, "Estuary".into())));

        // Confirmed local data survives deletion of the inbox source file.
        fs::remove_file(&source_file).unwrap();
        assert!(library.join("files").join(&staged.sha256).is_file());
        assert_eq!(
            fs::read(library.join("files").join(&staged.sha256)).unwrap(),
            payload
        );
    }

    #[test]
    fn cancelling_local_stage_leaves_no_partial_files() {
        let temp = tempfile::tempdir().unwrap();
        let drop_dir = temp.path().join("Library Drop");
        let library = temp.path().join("Commonplace");
        fs::create_dir_all(&drop_dir).unwrap();
        fs::create_dir_all(&library).unwrap();
        let source = drop_dir.join("cancel.pdf");
        fs::write(&source, sample_pdf(&vec![b'A'; 128 * 1024])).unwrap();

        let scan = scan_local_inbox(&drop_dir, Some(&library), 0, 50);
        let cancel = AtomicBool::new(true);
        let err = stage_drop_entry_with_reserve(
            &library,
            scan.entries[0].clone(),
            temp.path().join("backup-state"),
            None,
            &cancel,
            service::Shared::default(),
            0,
        )
        .unwrap_err();
        assert!(err.contains("cancelled"), "{err}");
        assert_eq!(fs::read_dir(&library).unwrap().count(), 0);
        assert!(source.is_file());
    }

    #[test]
    fn free_space_reserve_check_refuses_impossible_reserve() {
        let temp = tempfile::tempdir().unwrap();
        let err = ensure_free_space_with_reserve(temp.path(), 0, u64::MAX).unwrap_err();
        assert!(err.contains("512 MiB"), "{err}");
    }

    #[test]
    fn swapped_local_epub_after_pin_check_is_rejected_before_copying() {
        let temp = tempfile::tempdir().unwrap();
        let drop_dir = temp.path().join("Library Drop");
        let library = temp.path().join("Commonplace");
        fs::create_dir_all(&drop_dir).unwrap();
        fs::create_dir_all(&library).unwrap();

        let original = drop_dir.join("book.epub");
        fs::write(&original, b"original-epub-bytes").unwrap();
        let scan = scan_local_inbox(&drop_dir, Some(&library), 0, 50);
        let entry = scan.entries[0].clone();
        assert!(entry.local.is_some());

        // After the list was scanned, another EPUB replaces the path.
        let replacement = drop_dir.join("replacement.epub");
        fs::write(&replacement, b"replacement-epub-bytes-longer").unwrap();
        fs::rename(&replacement, &original).unwrap();

        let progress = service::Shared::default();
        let err = stage_drop_entry_with_reserve(
            &library,
            entry,
            temp.path().join("backup-state"),
            None,
            &AtomicBool::new(false),
            progress.clone(),
            0,
        )
        .unwrap_err();
        assert!(
            err.contains("changed since the list was loaded"),
            "expected pin mismatch error, got: {err}"
        );
        assert!(
            progress.lock().unwrap().is_none(),
            "no bytes should be copied when the opened EPUB does not match the pinned fingerprint"
        );
    }

    #[test]
    fn rc36_cr249_066() {
        let dir = tempfile::TempDir::new().unwrap();
        let lib = dir.path().join("library");
        fs::create_dir_all(&lib).unwrap();
        let missing = dir.path().join("book.epub");
        let entry = DropEntry {
            source: DropSource::Local,
            path: missing,
            name: "book.epub".into(),
            size: 10,
            kind: DropKind::Epub,
            local: None,
            status: DropStatus::Ready,
            drive: None,
        };
        let cancel = AtomicBool::new(false);
        let shared = service::Shared::default();
        let err = stage_local_epub(&lib, &entry, &cancel, &shared).unwrap_err();
        assert!(
            err.contains("Press R to rescan"),
            "missing EPUB error must tell the writer to press R to rescan, got: {err}"
        );
    }

    #[test]
    fn rc36_cr249_055() {
        use grimoire_brain::library::{Edition, Media, MediaKind};
        use grimoire_brain::model::Place;

        let dir = tempfile::TempDir::new().unwrap();
        let mut store = PagedBrain::open(&dir.path().join("store"), 1).unwrap();
        let target_hash = "b".repeat(64);
        let mut target_key = None;

        // Seed 121 works in title order so the duplicate attachment sits past the 120-row cap.
        for i in 1..=121 {
            let rec = serde_json::json!({
                "type": "book",
                "title": format!("Book {i:03}"),
                "author": [{"family": "Author", "given": "A."}]
            })
            .as_object()
            .cloned()
            .unwrap();
            let mut edition = Edition::new(rec, 1_700_000_000 + i);
            if i == 121 {
                edition.files.push(Media {
                    kind: MediaKind::Pdf,
                    sha256: target_hash.clone(),
                    size: 123,
                    name: "book-121.pdf".into(),
                });
            }
            let key = store.create_work(Place::default(), edition).unwrap();
            if i == 121 {
                target_key = Some(key);
            }
        }

        let found = find_edition_by_hash(&mut store, &target_hash);
        assert_eq!(
            found.map(|(k, _)| k),
            target_key,
            "duplicate hash past the first 120 editions must be found"
        );
    }

    // Paging rescans the real Library Drop under HOME, so these tests run in a child
    // process with a private HOME instead of changing this process's environment.
    fn private_home(name: &str) -> bool {
        if std::env::var_os("WROS_INBOX_TEST_HOME").is_some() {
            return true;
        }
        let home = tempfile::tempdir().unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!("app::overlays::import::inbox::tests::{name}"),
                "--nocapture",
            ])
            .env("HOME", home.path())
            .env("XDG_CONFIG_HOME", home.path().join(".config"))
            .env("XDG_DATA_HOME", home.path().join(".local/share"))
            .env("WROS_INBOX_TEST_HOME", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        false
    }

    #[test]
    fn rc36_cr249_056() {
        if !private_home("rc36_cr249_056") {
            return;
        }
        let dir = tempfile::TempDir::new().unwrap();
        let inbox_dir = local_drop_dir();
        fs::create_dir_all(&inbox_dir).unwrap();
        for i in 1..=51 {
            fs::write(inbox_dir.join(format!("book-{i:02}.pdf")), b"%PDF-1.4").unwrap();
        }
        let project = {
            grimoire_core::project::scaffold(dir.path()).unwrap();
            grimoire_core::project::Project::load(dir.path()).unwrap()
        };
        let mut app = App::with(
            project,
            crate::app::Setup {
                music: crate::music::Config::default(),
                theme: crate::theme::default_theme(),
                settings: crate::app::Settings::default(),
                background: false,
            },
        )
        .unwrap();
        let state = DropInboxState {
            local_dir: inbox_dir.clone(),
            local_notice: None,
            local_entries: (0..DROP_PAGE_SIZE)
                .map(|i| DropEntry {
                    source: DropSource::Local,
                    name: format!("book-{i:02}.pdf"),
                    path: inbox_dir.join(format!("book-{i:02}.pdf")),
                    kind: DropKind::Pdf,
                    size: 8,
                    status: DropStatus::Ready,
                    local: None,
                    drive: None,
                })
                .collect(),
            local_total: 51,
            local_offset: 0,
            local_has_more: true,
            drive_notice: None,
            drive_entries: Vec::new(),
            drive_total: 0,
            drive_offset: 0,
            drive_has_more: false,
            prev_offsets: Vec::new(),
            drive_job: None,
            stage_job: None,
            review: None,
            error: None,
            row_hits: std::cell::RefCell::new(Vec::new()),
        };
        app.overlay = Overlay::Import(ImportState {
            stage: ImportStage::DropInbox(Box::new(state)),
            open_on_enter: None,
            sel: 0,
        });

        app.on_drop_inbox_key(Key::PageDown);
        let Overlay::Import(ImportState {
            stage: ImportStage::DropInbox(after),
            ..
        }) = &app.overlay
        else {
            panic!("expected DropInbox overlay");
        };
        assert_eq!(
            after.local_offset, DROP_PAGE_SIZE,
            "PageDown on a nonempty page must advance the inbox page instead of moving sel by 10"
        );
    }

    #[test]
    fn rc36_cr249_057() {
        if !private_home("rc36_cr249_057") {
            return;
        }
        let dir = tempfile::TempDir::new().unwrap();
        let inbox_dir = local_drop_dir();
        fs::create_dir_all(&inbox_dir).unwrap();
        for i in 1..=51 {
            fs::write(inbox_dir.join(format!("book-{i:02}.pdf")), b"%PDF-1.4").unwrap();
        }
        grimoire_core::project::scaffold(dir.path()).unwrap();
        let project = grimoire_core::project::Project::load(dir.path()).unwrap();
        let mut app = App::with(
            project,
            crate::app::Setup {
                music: crate::music::Config::default(),
                theme: crate::theme::default_theme(),
                settings: crate::app::Settings::default(),
                background: false,
            },
        )
        .unwrap();

        // Simulate 51 local files (offsets 0, 50) and 101 Drive files (offsets 0, 50, 100).
        let state = DropInboxState {
            local_dir: inbox_dir,
            local_notice: None,
            local_entries: Vec::new(),
            local_total: 51,
            local_offset: 0,
            local_has_more: true,
            drive_notice: None,
            drive_entries: Vec::new(),
            drive_total: 101,
            drive_offset: 0,
            drive_has_more: true,
            prev_offsets: Vec::new(),
            drive_job: None,
            stage_job: None,
            review: None,
            error: None,
            row_hits: std::cell::RefCell::new(Vec::new()),
        };
        app.overlay = Overlay::Import(ImportState {
            stage: ImportStage::DropInbox(Box::new(state)),
            open_on_enter: None,
            sel: 0,
        });

        // First n: (0, 0) -> (50, 50)
        app.on_drop_inbox_key(Key::Char('n'));
        {
            let Overlay::Import(ImportState {
                stage: ImportStage::DropInbox(mid),
                ..
            }) = &mut app.overlay
            else {
                panic!("expected DropInbox");
            };
            assert_eq!((mid.local_offset, mid.drive_offset), (50, 50));
            // Simulate Drive listing returning more rows while local is on its last page.
            mid.local_has_more = false;
            mid.drive_has_more = true;
        }

        // Second n: (50, 50) -> (50, 100)
        app.on_drop_inbox_key(Key::Char('n'));
        {
            let Overlay::Import(ImportState {
                stage: ImportStage::DropInbox(last),
                ..
            }) = &app.overlay
            else {
                panic!("expected DropInbox");
            };
            assert_eq!((last.local_offset, last.drive_offset), (50, 100));
        }

        // p must restore (50, 50), not (0, 50).
        app.on_drop_inbox_key(Key::Char('p'));
        let Overlay::Import(ImportState {
            stage: ImportStage::DropInbox(back),
            ..
        }) = &app.overlay
        else {
            panic!("expected DropInbox");
        };
        assert_eq!(
            (back.local_offset, back.drive_offset),
            (50, 50),
            "going back from (50, 100) must restore the previous combined page (50, 50)"
        );
    }

    #[test]
    fn rc36_cr249_052() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut store = ReceiptStore::default();
        let sha = "a".repeat(64);
        // 1,800 receipts with long quoted names exceed 1 MiB if saved untrimmed.
        for i in 0..1_800usize {
            let name = format!("f{i:04}-{}.pdf", "q\"".repeat(120));
            let entry = DropEntry {
                source: DropSource::Local,
                name: name.clone(),
                path: dir.path().join(&name),
                kind: DropKind::Pdf,
                size: 100,
                status: DropStatus::Ready,
                local: Some(LocalFingerprint {
                    dev: 1,
                    ino: i as u64 + 1,
                    size: 100,
                    mtime_secs: 1,
                    mtime_nanos: 0,
                    ctime_secs: 1,
                    ctime_nanos: 0,
                }),
                drive: None,
            };
            store.record(&entry, &sha);
        }
        let newest_key = store.receipts.last().unwrap().source_key.clone();
        store.save(dir.path()).unwrap();
        let size = fs::metadata(dir.path().join(RECEIPTS_FILE)).unwrap().len();
        assert!(
            size <= MAX_RECEIPT_FILE_BYTES,
            "saved receipt file ({size} bytes) must fit within load limit ({MAX_RECEIPT_FILE_BYTES})"
        );
        let reloaded = ReceiptStore::load(dir.path());
        assert!(
            !reloaded.receipts.is_empty(),
            "reloading trimmed receipts must preserve recent history"
        );
        assert_eq!(
            reloaded.receipts.last().unwrap().source_key,
            newest_key,
            "newest receipt must be kept when trimming to fit"
        );
    }

    #[test]
    fn rc36_cr249_054() {
        let dir = tempfile::TempDir::new().unwrap();
        // Create more hidden entries than MAX_DIRECT_CHILDREN.
        for i in 0..=MAX_DIRECT_CHILDREN {
            fs::write(dir.path().join(format!(".hidden-{i}")), b"").unwrap();
        }
        fs::write(dir.path().join("visible.pdf"), b"%PDF-1.4").unwrap();
        let scan = scan_local_inbox(dir.path(), None, 0, DROP_PAGE_SIZE);
        let notice = scan.notice.unwrap_or_default();
        assert!(
            !notice.is_empty(),
            "scanning more than MAX_DIRECT_CHILDREN hidden dirents must report truncation"
        );
    }

    #[test]
    fn rc36_cr249_053() {
        let dir = tempfile::TempDir::new().unwrap();
        let sha = "c".repeat(64);
        let original = DropEntry {
            source: DropSource::Local,
            name: "paper.pdf".into(),
            path: dir.path().join("paper.pdf"),
            kind: DropKind::Pdf,
            size: 100,
            status: DropStatus::Ready,
            local: Some(LocalFingerprint {
                size: 100,
                mtime_secs: 1000,
                mtime_nanos: 5,
                ctime_secs: 1000,
                ctime_nanos: 5,
                ino: 42,
                dev: 7,
            }),
            drive: None,
        };
        // A receipt only counts while its hashed Library copy still exists.
        fs::create_dir_all(dir.path().join("files")).unwrap();
        fs::write(dir.path().join("files").join(&sha), b"%PDF-1.4").unwrap();
        let mut store = ReceiptStore::default();
        store.record(&original, &sha);
        assert!(store.match_entry(&original, dir.path()).is_some());

        // Same size, inode, and mtime, but ctime advanced after in-place overwrite.
        let mut overwritten = original.clone();
        overwritten.local.as_mut().unwrap().ctime_secs = 1001;
        assert!(
            store.match_entry(&overwritten, dir.path()).is_none(),
            "in-place overwrite with preserved mtime must clear the receipt match"
        );

        // Same size, mtime, and ctime, but different device must not match.
        let mut moved_dev = original.clone();
        moved_dev.local.as_mut().unwrap().dev = 8;
        assert!(store.match_entry(&moved_dev, dir.path()).is_none());

        // Legacy receipt missing dev/ctime must be treated as unverified.
        store.receipts[0].local_dev = None;
        assert!(
            store.match_entry(&original, dir.path()).is_none(),
            "legacy receipt without full local fingerprint must be treated as unverified"
        );
    }

    #[test]
    fn rc36_cr249_051_keeps_inbox_on_second_check_cancel_and_error() {
        let dir = tempfile::TempDir::new().unwrap();
        grimoire_core::project::scaffold(dir.path()).unwrap();
        let project = grimoire_core::project::Project::load(dir.path()).unwrap();
        let mut app = App::with(
            project,
            crate::app::Setup {
                music: crate::music::Config::default(),
                theme: crate::theme::default_theme(),
                settings: crate::app::Settings::default(),
                background: false,
            },
        )
        .unwrap();
        let entry = DropEntry {
            source: DropSource::Local,
            path: dir.path().join("book.pdf"),
            name: "book.pdf".into(),
            size: 10,
            kind: DropKind::Pdf,
            local: None,
            status: DropStatus::Ready,
            drive: None,
        };
        let cancel_job = service::spawn_work("test", |_, _| Err("boom".into())).unwrap();
        let inbox = DropInboxState {
            local_dir: dir.path().to_path_buf(),
            local_notice: None,
            local_entries: vec![entry.clone()],
            local_total: 1,
            local_offset: 0,
            local_has_more: false,
            drive_notice: None,
            drive_entries: Vec::new(),
            drive_total: 0,
            drive_offset: 0,
            drive_has_more: false,
            prev_offsets: Vec::new(),
            drive_job: None,
            stage_job: Some((entry.clone(), cancel_job)),
            review: None,
            error: None,
            row_hits: std::cell::RefCell::new(Vec::new()),
        };
        app.overlay = Overlay::Import(ImportState {
            stage: ImportStage::DropInbox(Box::new(inbox)),
            open_on_enter: None,
            sel: 3, // Esc pressed while checking
        });
        for _ in 0..6_000 {
            app.tick_drop_inbox();
            if matches!(
                &app.overlay,
                Overlay::Import(ImportState {
                    stage: ImportStage::DropInbox(i),
                    ..
                }) if i.stage_job.is_none()
            ) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        match &app.overlay {
            Overlay::Import(ImportState {
                stage: ImportStage::DropInbox(inbox),
                ..
            }) => {
                assert!(inbox.stage_job.is_none());
                assert!(inbox.error.is_none());
            }
            other => panic!("cancel must stay in DropInbox, got: {other:?}"),
        }

        // Now verify error shows inbox retry screen instead of discarding inbox.
        let err_job = service::spawn_work("test", |_, _| Err("check failed".into())).unwrap();
        if let Overlay::Import(ImportState {
            stage: ImportStage::DropInbox(inbox),
            sel,
            ..
        }) = &mut app.overlay
        {
            *sel = 0;
            inbox.stage_job = Some((entry, err_job));
        }
        for _ in 0..6_000 {
            app.tick_drop_inbox();
            if matches!(
                &app.overlay,
                Overlay::Import(ImportState {
                    stage: ImportStage::DropInbox(i),
                    ..
                }) if i.stage_job.is_none()
            ) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        match &app.overlay {
            Overlay::Import(ImportState {
                stage: ImportStage::DropInbox(inbox),
                ..
            }) => {
                assert_eq!(
                    inbox.error.as_ref().map(|(msg, _)| msg.as_str()),
                    Some("check failed")
                );
            }
            other => panic!("error must show DropInbox retry screen, got: {other:?}"),
        }
    }

    #[test]
    fn rc36_rb249_004_drop_inbox_rows_are_clickable() {
        let dir = tempfile::TempDir::new().unwrap();
        grimoire_core::project::scaffold(dir.path()).unwrap();
        let project = grimoire_core::project::Project::load(dir.path()).unwrap();
        let mut app = App::with(
            project,
            crate::app::Setup {
                music: crate::music::Config::default(),
                theme: crate::theme::default_theme(),
                settings: crate::app::Settings::default(),
                background: false,
            },
        )
        .unwrap();
        let mk = |name: &str| DropEntry {
            source: DropSource::Local,
            path: dir.path().join(name),
            name: name.into(),
            size: 10,
            kind: DropKind::Pdf,
            local: None,
            status: DropStatus::Ready,
            drive: None,
        };
        let inbox = DropInboxState {
            local_dir: dir.path().to_path_buf(),
            local_notice: None,
            local_entries: vec![mk("first.pdf"), mk("second.pdf")],
            local_total: 2,
            local_offset: 0,
            local_has_more: false,
            drive_notice: None,
            drive_entries: Vec::new(),
            drive_total: 0,
            drive_offset: 0,
            drive_has_more: false,
            prev_offsets: Vec::new(),
            drive_job: None,
            stage_job: None,
            review: None,
            error: None,
            row_hits: std::cell::RefCell::new(Vec::new()),
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
        let theme = crate::theme::default_theme();
        terminal
            .draw(|f| draw_drop_inbox(f, &inbox, 0, f.area(), &theme))
            .unwrap();
        let second_rect = inbox
            .row_hits
            .borrow()
            .iter()
            .find(|(_, idx)| *idx == 1)
            .map(|(rect, _)| *rect)
            .expect("second inbox row must register a click hit rect");
        app.overlay = Overlay::Import(ImportState {
            stage: ImportStage::DropInbox(Box::new(inbox)),
            open_on_enter: None,
            sel: 0,
        });
        app.on_click(second_rect.x + 1, second_rect.y);
        match &app.overlay {
            Overlay::Import(ImportState {
                stage: ImportStage::DropInbox(_),
                sel,
                ..
            }) => assert_eq!(*sel, 1, "clicking the second row must select index 1"),
            other => panic!("click must keep DropInbox open, got: {other:?}"),
        }
    }

    #[test]
    fn rc36_cr249_058_local_review_releases_first_staged_copy_before_restaging() {
        let _serial = crate::pdf_reader::PDF_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::TempDir::new().unwrap();
        let lib = dir.path().join("library");
        let drop_dir = dir.path().join("drop");
        fs::create_dir_all(&lib).unwrap();
        fs::create_dir_all(&drop_dir).unwrap();
        let source = drop_dir.join("book.pdf");
        let pdf_bytes = b"%PDF-1.4
1 0 obj<<>>endobj
trailer<<>>
%%EOF
";
        fs::write(&source, pdf_bytes).unwrap();
        let first_temp = tempfile::Builder::new()
            .prefix(".wros-drop-stage-")
            .tempdir_in(&lib)
            .unwrap();
        let first_copy = first_temp.path().join("book.pdf");
        fs::write(&first_copy, pdf_bytes).unwrap();
        let staged_path = first_copy.clone();
        drop(first_temp);
        assert!(
            !staged_path.exists(),
            "dropping the first local staging copy frees its bytes before stage_local_media runs"
        );
        let media =
            crate::catalogue::review::stage_local_media(&lib, &source, &AtomicBool::new(false))
                .unwrap();
        assert_eq!(media.media.name, "book.pdf");
    }
}
