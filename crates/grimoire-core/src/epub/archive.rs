//! Bounded, hostile-input ZIP preflight and entry reading for EPUB archives.
//!
//! Validates stream length, End of Central Directory (EOCD), central directory size,
//! entry count, split-archive flags, ZIP64 absence, encryption flags, compression
//! methods, symlinks, declared uncompressed total, and normalized entry paths
//! *before* `zip::ZipArchive::new` allocates its index.

use std::collections::HashSet;
use std::io::{self, Read, Seek, SeekFrom};

use unicode_normalization::UnicodeNormalization;
use zip::{CompressionMethod, ZipArchive};

use super::limits::{
    EpubError, LimitKind, MAX_ARCHIVE_BYTES, MAX_BOOK_SCAN_BYTES, MAX_CENTRAL_DIR_BYTES,
    MAX_PATH_BYTES, MAX_UNCOMPRESSED_ARCHIVE_BYTES, MAX_ZIP_ENTRIES,
};

const EOCD_SIG: u32 = 0x0605_4b50;
const ZIP64_EOCD_LOCATOR_SIG: u32 = 0x0706_4b50;
const CD_ENTRY_SIG: u32 = 0x0201_4b50;
const EOCD_MIN_LEN: usize = 22;
const MAX_EOCD_SCAN: u64 = 65_557; // 22 + 65,535 max ZIP comment
const EPUB_MIMETYPE: &[u8] = b"application/epub+zip";

/// A reader wrapper that refuses to read or seek past a hard byte ceiling.
struct BoundedReader<R> {
    inner: R,
    max_bytes: u64,
    pos: u64,
}

impl<R: Read + Seek> BoundedReader<R> {
    fn new(mut inner: R, max_bytes: u64) -> Result<(Self, u64), EpubError> {
        let len = inner
            .seek(SeekFrom::End(0))
            .map_err(|e| EpubError::Damaged(format!("failed to measure stream: {e}")))?;
        if len > max_bytes {
            return Err(EpubError::LimitExceeded(LimitKind::ArchiveBytes));
        }
        inner
            .seek(SeekFrom::Start(0))
            .map_err(|e| EpubError::Damaged(format!("failed to rewind stream: {e}")))?;
        Ok((
            Self {
                inner,
                max_bytes,
                pos: 0,
            },
            len,
        ))
    }
}

impl<R: Read> Read for BoundedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let remaining = self.max_bytes.saturating_sub(self.pos);
        if remaining == 0 {
            // Probe 1 byte to detect a stream that lied about its SeekFrom::End length.
            let mut probe = [0u8; 1];
            match self.inner.read(&mut probe)? {
                0 => return Ok(0),
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::FileTooLarge,
                        "archive stream exceeded 128 MiB ceiling",
                    ));
                }
            }
        }
        let capped = buf
            .len()
            .min(usize::try_from(remaining).unwrap_or(usize::MAX));
        let n = self.inner.read(&mut buf[..capped])?;
        self.pos = self.pos.saturating_add(n as u64);
        Ok(n)
    }
}

impl<R: Seek> Seek for BoundedReader<R> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let new_pos = self.inner.seek(pos)?;
        if new_pos > self.max_bytes {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                "archive seek exceeded 128 MiB ceiling",
            ));
        }
        self.pos = new_pos;
        Ok(new_pos)
    }
}

/// A preflighted EPUB ZIP archive backed by an in-memory or file `Read + Seek` stream.
pub(crate) struct SafeArchive<R: Read + Seek> {
    zip: ZipArchive<BoundedReader<R>>,
    /// Normalized entry paths present in the archive.
    entries: HashSet<String>,
    /// Cumulative inflated bytes read so far across entries.
    inflated_total: u64,
}

impl<R: Read + Seek> SafeArchive<R> {
    pub(crate) fn open(reader: R) -> Result<Self, EpubError> {
        let (mut bounded, archive_len) = BoundedReader::new(reader, MAX_ARCHIVE_BYTES)?;
        let entries = preflight_central_directory(&mut bounded, archive_len)?;

        bounded
            .seek(SeekFrom::Start(0))
            .map_err(|e| EpubError::Damaged(format!("failed to rewind archive: {e}")))?;

        let mut zip = ZipArchive::new(bounded).map_err(|e| match e {
            zip::result::ZipError::InvalidArchive(_) => {
                EpubError::Damaged(format!("invalid ZIP archive: {e}"))
            }
            zip::result::ZipError::UnsupportedArchive(_) => {
                EpubError::Damaged(format!("unsupported ZIP feature: {e}"))
            }
            _ => EpubError::Damaged(format!("failed to open ZIP archive: {e}")),
        })?;

        if zip.len() > MAX_ZIP_ENTRIES {
            return Err(EpubError::LimitExceeded(LimitKind::ZipEntries));
        }

        verify_mimetype(&mut zip)?;

        Ok(Self {
            zip,
            entries,
            inflated_total: EPUB_MIMETYPE.len() as u64,
        })
    }

    pub(crate) fn contains(&self, normalized_path: &str) -> bool {
        self.entries.contains(normalized_path)
    }

    pub(crate) fn entries(&self) -> &HashSet<String> {
        &self.entries
    }

    pub(crate) fn decoded_bytes(&self) -> u64 {
        self.inflated_total
    }

    /// Read a single entry by normalized path with hard declared and actual byte caps.
    ///
    /// Reads up to `max_bytes + 1` bytes so a lying declared size or zip bomb is
    /// rejected before allocating unbounded memory, while reading valid entries to
    /// EOF so `zip` checks the CRC32.
    pub(crate) fn read_bounded(
        &mut self,
        normalized_path: &str,
        max_bytes: usize,
    ) -> Result<Vec<u8>, EpubError> {
        self.read_bounded_as(normalized_path, max_bytes, LimitKind::PackageFileBytes)
    }

    pub(crate) fn read_bounded_as(
        &mut self,
        normalized_path: &str,
        max_bytes: usize,
        size_limit: LimitKind,
    ) -> Result<Vec<u8>, EpubError> {
        let file = self.zip.by_name(normalized_path).map_err(|e| {
            EpubError::Damaged(format!("missing archive entry `{normalized_path}`: {e}"))
        })?;

        if file.encrypted() {
            return Err(EpubError::DrmProtected(format!(
                "encrypted ZIP entry `{normalized_path}`"
            )));
        }
        if !matches!(
            file.compression(),
            CompressionMethod::Stored | CompressionMethod::Deflated
        ) {
            return Err(EpubError::Damaged(format!(
                "unsupported compression method on `{normalized_path}`"
            )));
        }
        if file.size() > max_bytes as u64 {
            return Err(EpubError::LimitExceeded(size_limit));
        }

        let cap = (max_bytes as u64).saturating_add(1);
        let mut buf = Vec::with_capacity(usize::try_from(file.size()).unwrap_or(0).min(max_bytes));
        file.take(cap).read_to_end(&mut buf).map_err(|e| {
            if e.kind() == io::ErrorKind::FileTooLarge {
                EpubError::LimitExceeded(LimitKind::ArchiveBytes)
            } else {
                EpubError::Damaged(format!("failed to read `{normalized_path}`: {e}"))
            }
        })?;

        if buf.len() > max_bytes {
            return Err(EpubError::LimitExceeded(size_limit));
        }

        self.inflated_total = self
            .inflated_total
            .checked_add(buf.len() as u64)
            .ok_or(EpubError::LimitExceeded(LimitKind::BookScanBytes))?;
        if self.inflated_total > MAX_BOOK_SCAN_BYTES {
            return Err(EpubError::LimitExceeded(LimitKind::BookScanBytes));
        }

        Ok(buf)
    }
}

fn verify_mimetype<R: Read + Seek>(zip: &mut ZipArchive<R>) -> Result<(), EpubError> {
    if zip.is_empty() {
        return Err(EpubError::NotAnEpub("archive is empty".into()));
    }
    let first = zip
        .by_index(0)
        .map_err(|e| EpubError::Damaged(format!("cannot read first ZIP entry: {e}")))?;
    if first.name() != "mimetype" {
        return Err(EpubError::NotAnEpub(
            "first ZIP entry must be `mimetype`".into(),
        ));
    }
    if first.compression() != CompressionMethod::Stored {
        return Err(EpubError::NotAnEpub(
            "`mimetype` entry must be stored uncompressed".into(),
        ));
    }
    if first.encrypted() {
        return Err(EpubError::DrmProtected("encrypted `mimetype` entry".into()));
    }
    let mut buf = Vec::with_capacity(32);
    first
        .take(64)
        .read_to_end(&mut buf)
        .map_err(|e| EpubError::Damaged(format!("failed to read `mimetype`: {e}")))?;
    if buf != EPUB_MIMETYPE {
        return Err(EpubError::NotAnEpub(
            "`mimetype` does not equal `application/epub+zip`".into(),
        ));
    }
    Ok(())
}

/// Parse the ZIP End of Central Directory and walk raw Central Directory headers
/// *before* `zip::ZipArchive::new` runs.
fn preflight_central_directory<R: Read + Seek>(
    reader: &mut R,
    archive_len: u64,
) -> Result<HashSet<String>, EpubError> {
    if archive_len < EOCD_MIN_LEN as u64 {
        return Err(EpubError::NotAnEpub("file is too short to be a ZIP".into()));
    }

    let scan_len = archive_len.min(MAX_EOCD_SCAN);
    let scan_start = archive_len - scan_len;
    reader
        .seek(SeekFrom::Start(scan_start))
        .map_err(|e| EpubError::Damaged(format!("failed to seek to ZIP tail: {e}")))?;
    let mut tail = vec![0u8; usize::try_from(scan_len).unwrap_or(0)];
    reader
        .read_exact(&mut tail)
        .map_err(|e| EpubError::Damaged(format!("failed to read ZIP tail: {e}")))?;

    let mut eocd_rel = None;
    let max_idx = tail.len() - EOCD_MIN_LEN;
    for i in (0..=max_idx).rev() {
        if u32_le(&tail[i..i + 4]) == EOCD_SIG {
            let comment_len = usize::from(u16_le(&tail[i + 20..i + 22]));
            if i + EOCD_MIN_LEN + comment_len == tail.len() {
                eocd_rel = Some(i);
                break;
            }
        }
    }
    let Some(eocd_rel) = eocd_rel else {
        return Err(EpubError::NotAnEpub(
            "missing ZIP end-of-central-directory record".into(),
        ));
    };

    let eocd_pos = scan_start + eocd_rel as u64;
    let eocd = &tail[eocd_rel..eocd_rel + EOCD_MIN_LEN];

    // Check for ZIP64 EOCD locator immediately before EOCD (20 bytes).
    if eocd_rel >= 20 && u32_le(&tail[eocd_rel - 20..eocd_rel - 16]) == ZIP64_EOCD_LOCATOR_SIG {
        return Err(EpubError::Damaged(
            "ZIP64 archives are not supported".into(),
        ));
    }

    let disk_num = u16_le(&eocd[4..6]);
    let cd_start_disk = u16_le(&eocd[6..8]);
    let entries_on_disk = u16_le(&eocd[8..10]);
    let total_entries = u16_le(&eocd[10..12]);
    let cd_size = u32_le(&eocd[12..16]);
    let cd_offset = u32_le(&eocd[16..20]);

    // Check ZIP64 sentinels first so 0xFFFF / 0xFFFFFFFF are clearly reported.
    if disk_num == 0xFFFF
        || cd_start_disk == 0xFFFF
        || entries_on_disk == 0xFFFF
        || total_entries == 0xFFFF
        || cd_size == 0xFFFF_FFFF
        || cd_offset == 0xFFFF_FFFF
    {
        return Err(EpubError::Damaged(
            "ZIP64 archives are not supported".into(),
        ));
    }

    // Reject split / multi-disk archives.
    if disk_num != 0 || cd_start_disk != 0 || entries_on_disk != total_entries {
        return Err(EpubError::Damaged(
            "split ZIP archives are not supported".into(),
        ));
    }

    // Enforce central directory byte limit BEFORE allocating or handing to `zip`.
    if u64::from(cd_size) > MAX_CENTRAL_DIR_BYTES {
        return Err(EpubError::LimitExceeded(LimitKind::CentralDirectoryBytes));
    }
    if usize::from(total_entries) > MAX_ZIP_ENTRIES {
        return Err(EpubError::LimitExceeded(LimitKind::ZipEntries));
    }

    let cd_end = u64::from(cd_offset)
        .checked_add(u64::from(cd_size))
        .ok_or_else(|| EpubError::Damaged("central directory offset overflow".into()))?;
    if cd_end > eocd_pos {
        return Err(EpubError::Damaged(
            "central directory extends past EOCD".into(),
        ));
    }

    // Read the bounded central directory (guaranteed <= 4 MiB).
    reader
        .seek(SeekFrom::Start(u64::from(cd_offset)))
        .map_err(|e| EpubError::Damaged(format!("failed to seek to central directory: {e}")))?;
    let mut cd = vec![0u8; usize::try_from(cd_size).unwrap_or(0)];
    reader
        .read_exact(&mut cd)
        .map_err(|e| EpubError::Damaged(format!("failed to read central directory: {e}")))?;

    let mut pos = 0usize;
    let mut seen_exact = HashSet::with_capacity(usize::from(total_entries));
    let mut seen_nfc = HashSet::with_capacity(usize::from(total_entries));
    let mut total_uncompressed: u64 = 0;

    for idx in 0..usize::from(total_entries) {
        if pos + 46 > cd.len() {
            return Err(EpubError::Damaged(
                "truncated central directory header".into(),
            ));
        }
        let hdr = &cd[pos..pos + 46];
        if u32_le(&hdr[0..4]) != CD_ENTRY_SIG {
            return Err(EpubError::Damaged(format!(
                "invalid central directory signature at entry {idx}"
            )));
        }

        let version_made_by = u16_le(&hdr[4..6]);
        let flags = u16_le(&hdr[8..10]);
        let method = u16_le(&hdr[10..12]);
        let comp_size = u32_le(&hdr[20..24]);
        let uncomp_size = u32_le(&hdr[24..28]);
        let name_len = usize::from(u16_le(&hdr[28..30]));
        let extra_len = usize::from(u16_le(&hdr[30..32]));
        let comment_len = usize::from(u16_le(&hdr[32..34]));
        let disk_start = u16_le(&hdr[34..36]);
        let ext_attr = u32_le(&hdr[38..42]);
        let local_offset = u32_le(&hdr[42..46]);

        if disk_start != 0 {
            return Err(EpubError::Damaged(
                "split ZIP archives are not supported".into(),
            ));
        }
        if flags & 0x0001 != 0 {
            return Err(EpubError::DrmProtected(format!(
                "encrypted ZIP entry at index {idx}"
            )));
        }
        if method != 0 && method != 8 {
            return Err(EpubError::Damaged(format!(
                "unsupported ZIP compression method {method}"
            )));
        }
        if comp_size == 0xFFFF_FFFF || uncomp_size == 0xFFFF_FFFF || local_offset == 0xFFFF_FFFF {
            return Err(EpubError::Damaged("ZIP64 entries are not supported".into()));
        }
        if local_offset >= cd_offset {
            return Err(EpubError::Damaged(
                "ZIP local header offset out of bounds".into(),
            ));
        }
        // Reject Unix symlinks (mode S_IFLNK = 0o120000 in upper 16 bits of external attrs).
        if (version_made_by >> 8) == 3 && ((ext_attr >> 16) & 0o17_0000) == 0o12_0000 {
            return Err(EpubError::Damaged(
                "symlink entries are not allowed in EPUB archives".into(),
            ));
        }

        let var_end = pos + 46 + name_len + extra_len + comment_len;
        if var_end > cd.len() {
            return Err(EpubError::Damaged(
                "central directory entry extends past directory end".into(),
            ));
        }

        let extra = &cd[pos + 46 + name_len..pos + 46 + name_len + extra_len];
        if has_zip64_extra(extra) {
            return Err(EpubError::Damaged(
                "ZIP64 extra field is not supported".into(),
            ));
        }

        let name_bytes = &cd[pos + 46..pos + 46 + name_len];
        let raw_name = std::str::from_utf8(name_bytes)
            .map_err(|_| EpubError::Damaged("non-UTF-8 archive entry name".into()))?;
        let normalized = normalize_archive_path(raw_name)?;

        let nfc_key: String = normalized.nfc().collect();
        if !seen_nfc.insert(nfc_key) {
            return Err(EpubError::Damaged(format!(
                "duplicate archive path `{normalized}`"
            )));
        }
        seen_exact.insert(normalized);

        total_uncompressed = total_uncompressed
            .checked_add(u64::from(uncomp_size))
            .ok_or(EpubError::LimitExceeded(
                LimitKind::UncompressedArchiveBytes,
            ))?;
        if total_uncompressed > MAX_UNCOMPRESSED_ARCHIVE_BYTES {
            return Err(EpubError::LimitExceeded(
                LimitKind::UncompressedArchiveBytes,
            ));
        }

        pos = var_end;
    }

    if pos != cd.len() {
        return Err(EpubError::Damaged(
            "trailing bytes in ZIP central directory".into(),
        ));
    }

    Ok(seen_exact)
}

fn has_zip64_extra(extra: &[u8]) -> bool {
    let mut i = 0;
    while i + 4 <= extra.len() {
        let header_id = u16_le(&extra[i..i + 2]);
        let data_size = usize::from(u16_le(&extra[i + 2..i + 4]));
        if header_id == 0x0001 {
            return true;
        }
        i = match i.checked_add(4 + data_size) {
            Some(next) if next <= extra.len() => next,
            _ => break,
        };
    }
    false
}

/// Validate and normalize an archive entry path (rejects absolute paths, backslashes,
/// `..` traversal, control characters, empty segments, and paths over 512 UTF-8 bytes).
pub(crate) fn normalize_archive_path(raw: &str) -> Result<String, EpubError> {
    if raw.is_empty() {
        return Err(EpubError::Damaged("empty archive entry path".into()));
    }
    if raw.starts_with('/') {
        return Err(EpubError::Damaged(format!(
            "absolute path not allowed: `{raw}`"
        )));
    }
    if raw.contains('\\') {
        return Err(EpubError::Damaged(format!(
            "backslash path not allowed: `{raw}`"
        )));
    }
    if raw.chars().any(char::is_control) {
        return Err(EpubError::Damaged(
            "control character in archive path".into(),
        ));
    }

    let is_dir = raw.ends_with('/');
    let trimmed = raw.trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(EpubError::Damaged(format!("invalid path `{raw}`")));
    }

    let mut parts = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(EpubError::Damaged(format!(
                "path traversal not allowed: `{raw}`"
            )));
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return Err(EpubError::Damaged(format!("empty normalized path `{raw}`")));
    }

    let mut normalized = parts.join("/");
    if is_dir {
        normalized.push('/');
    }
    if normalized.len() > MAX_PATH_BYTES {
        return Err(EpubError::LimitExceeded(LimitKind::PathBytes));
    }
    Ok(normalized)
}

/// Resolve a relative URI reference from `base_file` (an archive path like `OEBPS/content.opf`)
/// with a single percent-decode and EPUB-root containment check.
///
/// Returns `(normalized_path, optional_fragment)`. Rejects external schemes, absolute paths,
/// backslashes, control characters, and traversal above the archive root.
pub(crate) fn resolve_relative_href(
    base_file: &str,
    href: &str,
) -> Result<(String, Option<String>), EpubError> {
    let href = href.trim();
    if href.is_empty() {
        return Err(EpubError::Damaged("empty href in EPUB package".into()));
    }

    let (path_part, fragment) = match href.split_once('#') {
        Some((p, f)) => (
            p,
            if f.is_empty() {
                None
            } else {
                Some(f.to_owned())
            },
        ),
        None => (href, None),
    };

    // Reject external URI schemes (e.g. http:, https:, file:, data:, javascript:).
    if let Some((scheme, _)) = path_part.split_once(':')
        && !scheme.contains('/')
        && !scheme.is_empty()
    {
        return Err(EpubError::Damaged(format!(
            "external URI scheme not allowed in EPUB: `{href}`"
        )));
    }

    let decoded = percent_decode_once(path_part)?;
    if decoded.starts_with('/') || decoded.contains('\\') || decoded.chars().any(char::is_control) {
        return Err(EpubError::Damaged(format!("unsafe EPUB href `{href}`")));
    }

    // Start from base_file's parent directory.
    let mut stack: Vec<String> = match base_file.rsplit_once('/') {
        Some((dir, _)) if !dir.is_empty() => dir.split('/').map(str::to_owned).collect(),
        _ => Vec::new(),
    };

    if decoded.is_empty() {
        // Pure fragment link (`#sec1`) refers to base_file itself.
        return Ok((base_file.to_owned(), fragment));
    }

    for seg in decoded.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if stack.pop().is_none() {
                    return Err(EpubError::Damaged(format!(
                        "EPUB href escapes archive root: `{href}`"
                    )));
                }
            }
            other => stack.push(other.to_owned()),
        }
    }

    if stack.is_empty() {
        return Err(EpubError::Damaged(format!(
            "EPUB href resolves to empty path: `{href}`"
        )));
    }
    let resolved = stack.join("/");
    if resolved.len() > MAX_PATH_BYTES {
        return Err(EpubError::LimitExceeded(LimitKind::PathBytes));
    }
    Ok((resolved, fragment))
}

fn percent_decode_once(input: &str) -> Result<String, EpubError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(EpubError::Damaged(format!(
                    "truncated percent-encoding in `{input}`"
                )));
            }
            let hi = hex_val(bytes[i + 1])
                .ok_or_else(|| EpubError::Damaged(format!("bad percent-encoding in `{input}`")))?;
            let lo = hex_val(bytes[i + 2])
                .ok_or_else(|| EpubError::Damaged(format!("bad percent-encoding in `{input}`")))?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out)
        .map_err(|_| EpubError::Damaged(format!("non-UTF-8 percent-decoded path `{input}`")))
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn u16_le(bytes: &[u8]) -> u16 {
    u16::from_le_bytes([bytes[0], bytes[1]])
}

fn u32_le(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}
