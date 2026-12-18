//! Shared staging, format classification, and portable path candidates for
//! readable Library filing of PDFs, audio, and EPUBs.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use grimoire_core::epub::limits::MAX_ARCHIVE_BYTES;
use grimoire_core::epub_names;

use super::epub::{Directory, RESERVE, ensure_space};
use super::{EPUB_FILING_FIELD, MEDIA_FILING_FIELD, Media, MediaKind, hash_media};
use crate::projection::Result;

/// Initial PDF file size ceiling from the RC37 design (256 MiB).
pub const MAX_PDF_BYTES: u64 = 256 * 1024 * 1024;

/// Initial audio attachment size ceiling (256 MiB).
pub const MAX_AUDIO_BYTES: u64 = 256 * 1024 * 1024;

/// Free space reserve kept in Commonplace during staging (512 MiB).
pub const RESERVE_BYTES: u64 = RESERVE;

/// Supported audio extensions (matching `library::import_media`).
pub const SUPPORTED_AUDIO_EXTENSIONS: [&str; 8] =
    ["mp3", "m4a", "m4b", "aac", "flac", "ogg", "opus", "wav"];

#[derive(Debug)]
pub struct StagedMedia {
    pub(crate) media: Media,
    pub(crate) file: File,
    _lock: File,
}

impl StagedMedia {
    pub fn media(&self) -> &Media {
        &self.media
    }

    pub fn file(&self) -> &File {
        &self.file
    }
}

pub fn is_pdf(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
}

pub fn audio_extension(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    SUPPORTED_AUDIO_EXTENSIONS
        .contains(&ext.as_str())
        .then_some(ext)
}

pub fn is_audio(path: &Path) -> bool {
    audio_extension(path).is_some()
}

pub fn is_supported_media(path: &Path) -> bool {
    is_pdf(path) || is_audio(path)
}

pub fn media_kind(path: &Path) -> Option<MediaKind> {
    if is_pdf(path) {
        Some(MediaKind::Pdf)
    } else if is_audio(path) {
        Some(MediaKind::Audio)
    } else if super::epub::is_epub(path) {
        Some(MediaKind::Epub)
    } else {
        None
    }
}

pub fn folder_for(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Epub | MediaKind::Pdf => "Books",
        MediaKind::Audio => "Audio",
    }
}

pub fn filing_field_for(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Epub => EPUB_FILING_FIELD,
        MediaKind::Pdf | MediaKind::Audio => MEDIA_FILING_FIELD,
    }
}

pub fn max_bytes_for(kind: MediaKind) -> u64 {
    match kind {
        MediaKind::Epub => MAX_ARCHIVE_BYTES,
        MediaKind::Pdf => MAX_PDF_BYTES,
        MediaKind::Audio => MAX_AUDIO_BYTES,
    }
}

pub fn extension_for(media: &Media) -> Option<String> {
    match media.kind {
        MediaKind::Epub => Some("epub".into()),
        MediaKind::Pdf => Some("pdf".into()),
        MediaKind::Audio => audio_extension(Path::new(&media.name)),
    }
}

/// Yield portable collision candidate filenames for any supported format
/// (`<Title>.<ext>`, `<Title>_<year>.<ext>`, `<Title>_<year>_<edition>.<ext>`,
/// then `_2`, `_3`, ...). Every supported extension is at most 4 ASCII bytes
/// (`<= ".epub".len()`), so every candidate obeys the 80-character stem and
/// 255-byte component limits enforced by `epub_names`.
pub fn file_candidates(
    title: &str,
    year: Option<i32>,
    edition: Option<&str>,
    extension: &str,
) -> impl Iterator<Item = String> {
    let ext = extension.to_ascii_lowercase();
    debug_assert!(ext.len() <= 4 && ext.is_ascii());
    epub_names::candidates(title, year, edition).map(move |name| {
        let stem = name.strip_suffix(".epub").unwrap_or(&name);
        format!("{stem}.{ext}")
    })
}

/// Stage a local PDF or audio file into an unlinked `O_TMPFILE` inside the
/// Commonplace library, enforcing regular-file checks, size limits, 512 MiB
/// free-space reserve, cancellation, unchanged-input verification, and basic
/// format checks.
pub fn stage_local_media(
    library: &Path,
    source_root: &Path,
    input: &Path,
    cancel: &AtomicBool,
    progress: impl FnMut(u64, u64),
) -> Result<StagedMedia> {
    stage_local_media_with_name_and_space(
        library,
        source_root,
        input,
        None,
        cancel,
        progress,
        ensure_space,
    )
}

/// Stage a local PDF or audio file while supplying a UTF-8 display name when
/// the source filename stem contains non-UTF-8 bytes.
pub fn stage_local_media_named(
    library: &Path,
    source_root: &Path,
    input: &Path,
    display_name: &str,
    cancel: &AtomicBool,
    progress: impl FnMut(u64, u64),
) -> Result<StagedMedia> {
    stage_local_media_with_name_and_space(
        library,
        source_root,
        input,
        Some(std::ffi::OsStr::new(display_name)),
        cancel,
        progress,
        ensure_space,
    )
}

#[cfg(test)]
pub(crate) fn stage_local_media_with_space(
    library: &Path,
    source_root: &Path,
    input: &Path,
    cancel: &AtomicBool,
    progress: impl FnMut(u64, u64),
    check_space: impl Fn(&File, u64) -> io::Result<()>,
) -> Result<StagedMedia> {
    stage_local_media_with_name_and_space(
        library,
        source_root,
        input,
        None,
        cancel,
        progress,
        check_space,
    )
}

fn stage_local_media_with_name_and_space(
    library: &Path,
    source_root: &Path,
    input: &Path,
    display_name: Option<&std::ffi::OsStr>,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, u64),
    check_space: impl Fn(&File, u64) -> io::Result<()>,
) -> Result<StagedMedia> {
    let source_root = Directory::open(source_root)?;
    let path = input
        .strip_prefix(source_root.original)
        .map_err(|_| "The selected file is outside the import folder")?;
    let parent = source_root.walk(path.parent().ok_or("Choose a PDF or audio file")?)?;
    let name = path.file_name().ok_or("Choose a PDF or audio file")?;
    let kind = match media_kind(path) {
        Some(MediaKind::Pdf) => MediaKind::Pdf,
        Some(MediaKind::Audio) => MediaKind::Audio,
        _ => return Err("Choose a PDF or supported audio file".into()),
    };
    let max_bytes = max_bytes_for(kind);
    let mut source = parent.open_file(name)?;
    let before = source.metadata()?;
    if before.len() == 0 {
        return Err("The selected file is empty".into());
    }
    stage_media_stream(
        library,
        display_name.unwrap_or(name),
        kind,
        before.len(),
        max_bytes,
        cancel,
        &mut progress,
        &check_space,
        |writer| {
            let input = &mut (&mut source).take(max_bytes.saturating_add(1));
            let (hash, size) = hash_media(input, writer)?;
            let after = source.metadata()?;
            let selected = parent.open_file(name)?.metadata()?;
            if before.len() != size
                || before.modified()? != after.modified()?
                || before.ctime() != after.ctime()
                || before.ctime_nsec() != after.ctime_nsec()
                || before.ino() != selected.ino()
                || before.dev() != selected.dev()
            {
                return Err(io::Error::other(
                    "The file changed while it was being copied",
                ));
            }
            Ok((hash, size))
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn stage_media_stream(
    library: &Path,
    name: &OsStr,
    kind: MediaKind,
    expected_len: u64,
    max_bytes: u64,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(u64, u64),
    check_space: &impl Fn(&File, u64) -> io::Result<()>,
    copy: impl FnOnce(&mut dyn Write) -> io::Result<(String, u64)>,
) -> Result<StagedMedia> {
    let library = Directory::open(library)?;
    let display = name.to_str().ok_or("Choose a file with a readable name")?;
    if expected_len > max_bytes {
        return Err(limit_message(kind).into());
    }
    check_space(&library.file, expected_len)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(library.fd_path().join(".wros-media-stage-lock"))?;
    if !lock.metadata()?.is_file() {
        return Err("The Commonplace media staging lock is unavailable".into());
    }
    lock.try_lock().map_err(|error| match error {
        fs::TryLockError::WouldBlock => io::Error::other("A file is already being added"),
        fs::TryLockError::Error(error) => error,
    })?;

    // O_TMPFILE leaves a linkable inode without a directory entry after an
    // interruption. Only the guarded publication can give it a durable name.
    let mut stage = OpenOptions::new()
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_TMPFILE)
        .open(library.fd_path())?;
    let mut copied = 0_u64;
    let mut write = |data: &[u8]| {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("Media import cancelled"));
        }
        copied = copied.saturating_add(data.len() as u64);
        if copied > max_bytes {
            return Err(io::Error::other(limit_message(kind)));
        }
        check_space(&stage, data.len() as u64)?;
        stage.write_all(data)?;
        progress(copied, expected_len);
        Ok(())
    };
    let (sha256, size) = copy(&mut WriteChunk(&mut write))?;
    if size == 0 {
        return Err("The selected file is empty".into());
    }
    let media = Media {
        sha256,
        size,
        name: display.to_owned(),
        kind,
    };
    if !media.is_valid() {
        return Err("The file has an unsupported filename".into());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("Media import cancelled".into());
    }
    stage.rewind()?;
    if kind == MediaKind::Pdf {
        verify_pdf_header(&mut stage)?;
    }
    stage.set_permissions(fs::Permissions::from_mode(0o444))?;
    stage.sync_all()?;
    let file = File::open(Path::new("/proc/self/fd").join(stage.as_raw_fd().to_string()))?;
    if cancel.load(Ordering::Relaxed) {
        return Err("Media import cancelled".into());
    }
    Ok(StagedMedia {
        media,
        file,
        _lock: lock,
    })
}

fn verify_pdf_header(file: &mut File) -> Result<()> {
    let mut header = [0_u8; 1024];
    let read = file.read(&mut header)?;
    file.rewind()?;
    if !header[..read].windows(5).any(|window| window == b"%PDF-") {
        return Err("This file does not look like a PDF".into());
    }
    Ok(())
}

fn limit_message(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Pdf => "This PDF is larger than the 256 MiB limit",
        MediaKind::Audio => "This audio file is larger than the 256 MiB limit",
        MediaKind::Epub => "This EPUB is larger than the reader limit",
    }
}

struct WriteChunk<F>(F);

impl<F: FnMut(&[u8]) -> io::Result<()>> Write for WriteChunk<F> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        (self.0)(data)?;
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
