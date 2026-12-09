//! Bounded, hostile-input ZIP preflight and entry reading for EPUB archives.
//!
//! Build one index from the checked central directory and local headers. Read
//! only the ranges recorded in that index, through the same Rust Deflate and
//! CRC stack used by the workspace's ZIP library.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};

use flate2::{Crc, Decompress, FlushDecompress, Status};
use unicode_normalization::UnicodeNormalization;

use super::limits::{
    EpubError, LimitKind, MAX_ARCHIVE_BYTES, MAX_BOOK_SCAN_BYTES, MAX_CENTRAL_DIR_BYTES,
    MAX_PATH_BYTES, MAX_UNCOMPRESSED_ARCHIVE_BYTES, MAX_ZIP_ENTRIES,
};

const EOCD_SIG: u32 = 0x0605_4b50;
const ZIP64_EOCD_LOCATOR_SIG: u32 = 0x0706_4b50;
const CD_ENTRY_SIG: u32 = 0x0201_4b50;
const LOCAL_ENTRY_SIG: u32 = 0x0403_4b50;
const DESCRIPTOR_SIG: u32 = 0x0807_4b50;
const EOCD_MIN_LEN: usize = 22;
const MAX_EOCD_SCAN: u64 = 65_557; // 22 + 65,535 max ZIP comment
const EPUB_MIMETYPE: &[u8] = b"application/epub+zip";

#[derive(Clone, Copy)]
struct Entry {
    data_start: u64,
    compressed: u64,
    uncompressed: u64,
    crc: u32,
    deflated: bool,
}

pub(crate) struct SafeArchive<R: Read + Seek> {
    reader: R,
    entries: HashMap<String, Entry>,
    inflated_total: u64,
}

impl<R: Read + Seek> SafeArchive<R> {
    pub(crate) fn open(mut reader: R) -> Result<Self, EpubError> {
        let archive_len = reader.seek(SeekFrom::End(0)).map_err(archive_io)?;
        if archive_len > MAX_ARCHIVE_BYTES {
            return Err(EpubError::LimitExceeded(LimitKind::ArchiveBytes));
        }
        let entries = preflight_central_directory(&mut reader, archive_len)?;
        let mut archive = Self {
            reader,
            entries,
            inflated_total: 0,
        };

        let mimetype = archive
            .read_bounded("mimetype", EPUB_MIMETYPE.len())
            .map_err(|err| match err {
                EpubError::LimitExceeded(_) => {
                    EpubError::NotAnEpub("invalid EPUB media type".into())
                }
                err => err,
            })?;
        if mimetype != EPUB_MIMETYPE {
            return Err(EpubError::NotAnEpub(
                "`mimetype` does not equal `application/epub+zip`".into(),
            ));
        }
        Ok(archive)
    }

    pub(crate) fn contains(&self, normalized_path: &str) -> bool {
        self.entries.contains_key(normalized_path)
    }

    pub(crate) fn decoded_bytes(&self) -> u64 {
        self.inflated_total
    }

    pub(crate) fn resume_scan(&mut self, decoded: u64) {
        self.inflated_total = decoded.min(MAX_BOOK_SCAN_BYTES);
    }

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
        self.read_checked(normalized_path, max_bytes, size_limit, &|| Ok(()))
    }

    pub(crate) fn read_checked(
        &mut self,
        normalized_path: &str,
        max_bytes: usize,
        size_limit: LimitKind,
        check: &dyn Fn() -> Result<(), EpubError>,
    ) -> Result<Vec<u8>, EpubError> {
        let entry = *self.entries.get(normalized_path).ok_or_else(|| {
            EpubError::Damaged(format!("missing archive entry `{normalized_path}`"))
        })?;
        if entry.uncompressed > max_bytes as u64 {
            return Err(EpubError::LimitExceeded(size_limit));
        }

        self.reader
            .seek(SeekFrom::Start(entry.data_start))
            .map_err(archive_io)?;
        let mut input = BufReader::new((&mut self.reader).take(entry.compressed));
        let mut output = Vec::new();
        output
            .try_reserve_exact(entry.uncompressed as usize)
            .map_err(|_| EpubError::LimitExceeded(size_limit))?;
        let mut buffer = [0; 8192];
        let mut crc = Crc::new();
        let mut decoder = Decompress::new(false);
        loop {
            check()?;
            let (count, complete) = if entry.deflated {
                let supplied = input.fill_buf().map_err(archive_io)?;
                let (before_in, before_out) = (decoder.total_in(), decoder.total_out());
                let status = decoder
                    .decompress(supplied, &mut buffer, FlushDecompress::None)
                    .map_err(|_| EpubError::Damaged("invalid Deflate stream".into()))?;
                let used = (decoder.total_in() - before_in) as usize;
                let count = (decoder.total_out() - before_out) as usize;
                input.consume(used);
                if status != Status::StreamEnd && used == 0 && count == 0 {
                    return Err(EpubError::Damaged("truncated Deflate stream".into()));
                }
                (count, status == Status::StreamEnd)
            } else {
                let count = input.read(&mut buffer).map_err(archive_io)?;
                (count, count == 0)
            };

            self.inflated_total += count as u64;
            if self.inflated_total > MAX_BOOK_SCAN_BYTES {
                return Err(EpubError::LimitExceeded(LimitKind::BookScanBytes));
            }
            if output.len() + count > max_bytes {
                return Err(EpubError::LimitExceeded(size_limit));
            }
            output
                .try_reserve(count)
                .map_err(|_| EpubError::LimitExceeded(size_limit))?;
            output.extend_from_slice(&buffer[..count]);
            crc.update(&buffer[..count]);

            if complete {
                break;
            }
        }
        if (entry.deflated && decoder.total_in() != entry.compressed)
            || output.len() as u64 != entry.uncompressed
            || crc.sum() != entry.crc
        {
            return Err(EpubError::Damaged(format!(
                "ZIP entry has the wrong size or CRC: `{normalized_path}`"
            )));
        }
        Ok(output)
    }
}

fn archive_io(error: io::Error) -> EpubError {
    EpubError::Damaged(format!("cannot read ZIP archive: {error}"))
}

/// Parse the ZIP End of Central Directory and walk raw Central Directory headers
/// before allocating the entry index or decoding any member.
fn preflight_central_directory<R: Read + Seek>(
    reader: &mut R,
    archive_len: u64,
) -> Result<HashMap<String, Entry>, EpubError> {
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
    if cd_end != eocd_pos {
        return Err(EpubError::Damaged(
            "central directory does not reach EOCD".into(),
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
    let mut entries = HashMap::new();
    entries
        .try_reserve(usize::from(total_entries))
        .map_err(|_| EpubError::LimitExceeded(LimitKind::ZipEntries))?;
    let mut ranges = Vec::with_capacity(usize::from(total_entries));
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
        let crc = u32_le(&hdr[16..20]);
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
        if flags & 0x2041 != 0 {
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
        check_extra(extra)?;

        let name_bytes = &cd[pos + 46..pos + 46 + name_len];
        let raw_name = std::str::from_utf8(name_bytes)
            .map_err(|_| EpubError::Damaged("non-UTF-8 archive entry name".into()))?;
        let normalized = normalize_archive_path(raw_name)?;

        if entries.contains_key(&normalized) {
            return Err(EpubError::Damaged(format!(
                "duplicate archive path `{normalized}`"
            )));
        }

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

        let info = CentralEntry {
            local_offset: u64::from(local_offset),
            flags,
            method,
            crc,
            compressed: comp_size,
            uncompressed: uncomp_size,
        };
        let (entry, local_end) = check_local(reader, u64::from(cd_offset), &info, name_bytes)?;
        if normalized == "mimetype"
            && (info.local_offset != 0
                || raw_name != "mimetype"
                || flags & 8 != 0
                || entry.deflated
                || entry.data_start != 38)
        {
            return Err(EpubError::NotAnEpub(
                "first ZIP entry must be the stored EPUB media type".into(),
            ));
        }
        ranges.push((info.local_offset, local_end));
        entries.insert(normalized, entry);

        pos = var_end;
    }

    if pos != cd.len() {
        return Err(EpubError::Damaged(
            "trailing bytes in ZIP central directory".into(),
        ));
    }

    if !entries.contains_key("mimetype") {
        return Err(EpubError::NotAnEpub("missing EPUB media type".into()));
    }
    ranges.sort_unstable();
    if ranges.windows(2).any(|pair| pair[0].1 > pair[1].0) {
        return Err(EpubError::Damaged("overlapping ZIP entries".into()));
    }
    Ok(entries)
}

struct CentralEntry {
    local_offset: u64,
    flags: u16,
    method: u16,
    crc: u32,
    compressed: u32,
    uncompressed: u32,
}

fn check_local<R: Read + Seek>(
    reader: &mut R,
    directory: u64,
    entry: &CentralEntry,
    name: &[u8],
) -> Result<(Entry, u64), EpubError> {
    let bad_header = || EpubError::Damaged("inconsistent ZIP local header".into());
    if entry.local_offset + 30 > directory {
        return Err(bad_header());
    }
    reader
        .seek(SeekFrom::Start(entry.local_offset))
        .map_err(archive_io)?;
    let mut header = [0; 30];
    reader.read_exact(&mut header).map_err(archive_io)?;
    let flags = u16_le(&header[6..8]);
    if flags & 0x2041 != 0 {
        return Err(EpubError::DrmProtected("encrypted ZIP local entry".into()));
    }
    if u32_le(&header[..4]) != LOCAL_ENTRY_SIG
        || flags != entry.flags
        || u16_le(&header[8..10]) != entry.method
        || usize::from(u16_le(&header[26..28])) != name.len()
        || (entry.method == 0 && entry.compressed != entry.uncompressed)
    {
        return Err(bad_header());
    }

    let has_descriptor = flags & 8 != 0;
    for (local, central) in [
        (u32_le(&header[14..18]), entry.crc),
        (u32_le(&header[18..22]), entry.compressed),
        (u32_le(&header[22..26]), entry.uncompressed),
    ] {
        if local != central && !(has_descriptor && local == 0) {
            return Err(bad_header());
        }
    }

    let extra_len = usize::from(u16_le(&header[28..30]));
    let data_start = entry.local_offset + 30 + (name.len() + extra_len) as u64;
    let mut end = data_start + u64::from(entry.compressed);
    if end > directory {
        return Err(bad_header());
    }
    let mut local_name = vec![0; name.len()];
    reader.read_exact(&mut local_name).map_err(archive_io)?;
    if local_name != name {
        return Err(bad_header());
    }
    let mut extra = vec![0; extra_len];
    reader.read_exact(&mut extra).map_err(archive_io)?;
    check_extra(&extra)?;

    if has_descriptor {
        if end + 12 > directory {
            return Err(bad_header());
        }
        reader.seek(SeekFrom::Start(end)).map_err(archive_io)?;
        let mut descriptor = [0; 12];
        reader.read_exact(&mut descriptor).map_err(archive_io)?;
        let fields = |data: &[u8]| {
            [
                u32_le(&data[0..4]),
                u32_le(&data[4..8]),
                u32_le(&data[8..12]),
            ]
        };
        let expected = [entry.crc, entry.compressed, entry.uncompressed];
        if fields(&descriptor) != expected {
            if u32_le(&descriptor[..4]) != DESCRIPTOR_SIG || end + 16 > directory {
                return Err(bad_header());
            }
            descriptor.copy_within(4.., 0);
            reader
                .read_exact(&mut descriptor[8..])
                .map_err(archive_io)?;
            if fields(&descriptor) != expected {
                return Err(bad_header());
            }
            end += 4;
        }
        end += 12;
    }

    Ok((
        Entry {
            data_start,
            compressed: u64::from(entry.compressed),
            uncompressed: u64::from(entry.uncompressed),
            crc: entry.crc,
            deflated: entry.method == 8,
        },
        end,
    ))
}

fn check_extra(mut extra: &[u8]) -> Result<(), EpubError> {
    while !extra.is_empty() {
        let Some((header, data)) = extra.split_at_checked(4) else {
            return Err(EpubError::Damaged("truncated ZIP extra field".into()));
        };
        match u16_le(&header[..2]) {
            0x0001 => {
                return Err(EpubError::Damaged(
                    "ZIP64 extra field is not supported".into(),
                ));
            }
            0x0017 | 0x9901 => {
                return Err(EpubError::DrmProtected("encrypted ZIP extra field".into()));
            }
            _ => {}
        }
        let len = usize::from(u16_le(&header[2..]));
        extra = data
            .get(len..)
            .ok_or_else(|| EpubError::Damaged("truncated ZIP extra field".into()))?;
    }
    Ok(())
}

/// Validate and normalize an archive entry path (rejects absolute paths, backslashes,
/// `..` traversal, control characters, empty segments, and paths over 512 UTF-8 bytes).
pub(crate) fn normalize_archive_path(raw: &str) -> Result<String, EpubError> {
    if raw.is_empty() {
        return Err(EpubError::Damaged("empty archive entry path".into()));
    }
    if raw.starts_with('/')
        || raw
            .split('/')
            .next()
            .is_some_and(|component| component.contains(':'))
    {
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

    let mut normalized: String = parts.join("/").nfc().collect();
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
                Some(percent_decode_once(f)?)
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
    if fragment
        .as_deref()
        .is_some_and(|s| s.chars().any(char::is_control))
        || decoded
            .split('/')
            .next()
            .is_some_and(|component| component.contains(':'))
        || decoded.starts_with('/')
        || decoded.contains('\\')
        || decoded.chars().any(char::is_control)
    {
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
    let resolved: String = stack.join("/").nfc().collect();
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
