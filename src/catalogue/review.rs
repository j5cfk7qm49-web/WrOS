//! Local PDF/audio metadata extraction, provenance, and explicit catalogue lookup for Library review.

use std::fs::{self, File};

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc::Receiver};
use std::time::Instant;

use grimoire_brain::library::{Edition, Media, MediaKind};
use grimoire_core::sources;
use serde_json::{Value, json};

use super::query::{self, Query};
use super::{Fetch, Hit, Search, SearchStatus};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtractedInfo {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    pub creation_date: Option<String>,
    pub mod_date: Option<String>,
    pub subject_shortened: bool,
    pub keywords_shortened: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtractedXmp {
    pub title: Option<String>,
    pub creators: Vec<String>,
    pub publisher: Option<String>,
    pub date: Option<String>,
    pub create_date: Option<String>,
    pub doi: Option<String>,
    pub isbn: Option<String>,
    pub container: Option<String>,
    pub edition: Option<String>,
    pub identifiers: Vec<String>,
    pub doi_shortened: bool,
    pub isbn_shortened: bool,
    pub identifiers_shortened: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtractedMetadata {
    pub info: ExtractedInfo,
    pub xmp: ExtractedXmp,
    pub image_only: bool,
}

#[cfg(target_os = "linux")]
impl From<crate::pdf_reader::DocumentMetadata> for ExtractedMetadata {
    fn from(meta: crate::pdf_reader::DocumentMetadata) -> Self {
        Self {
            info: ExtractedInfo {
                title: meta.info.title,
                author: meta.info.author,
                subject: meta.info.subject,
                keywords: meta.info.keywords,
                creator: meta.info.creator,
                producer: meta.info.producer,
                creation_date: meta.info.creation_date,
                mod_date: meta.info.mod_date,
                subject_shortened: meta.shortened.info_subject,
                keywords_shortened: meta.shortened.info_keywords,
            },
            xmp: ExtractedXmp {
                title: meta.xmp.title,
                creators: meta.xmp.creators,
                publisher: meta.xmp.publisher,
                date: meta.xmp.date,
                create_date: meta.xmp.create_date,
                doi: meta.xmp.doi,
                isbn: meta.xmp.isbn,
                container: meta.xmp.container,
                edition: meta.xmp.edition,
                identifiers: meta.xmp.identifiers,
                doi_shortened: meta.shortened.xmp_doi,
                isbn_shortened: meta.shortened.xmp_isbn,
                identifiers_shortened: meta.shortened.xmp_identifiers,
            },
            image_only: meta.image_only,
        }
    }
}

/// Shared state for the background page-by-page text check after the quick 3-page scan.
#[derive(Clone, Debug)]
pub struct ImageOnlyWatch {
    found_text: Arc<AtomicBool>,
    incomplete: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
}

impl ImageOnlyWatch {
    fn new() -> Self {
        Self {
            found_text: Arc::new(AtomicBool::new(false)),
            incomplete: Arc::new(AtomicBool::new(false)),
            finished: Arc::new(AtomicBool::new(false)),
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn is_readable(&self) -> bool {
        self.found_text.load(Ordering::Acquire)
    }

    pub fn is_incomplete(&self) -> bool {
        self.incomplete.load(Ordering::Acquire)
    }

    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

impl PartialEq for ImageOnlyWatch {
    fn eq(&self, other: &Self) -> bool {
        self.is_readable() == other.is_readable()
            && self.is_incomplete() == other.is_incomplete()
            && self.is_finished() == other.is_finished()
    }
}

impl Eq for ImageOnlyWatch {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileStatus {
    Readable {
        pages: u32,
    },
    ImageOnly {
        pages: u32,
    },
    CheckingImageOnly {
        pages: u32,
        watch: ImageOnlyWatch,
    },
    PasswordProtected,
    Damaged(String),
    MetadataUnavailable {
        reason: String,
        unverified_open: bool,
    },
    Audio,
}

impl FileStatus {
    pub fn requires_keep_confirmation(&self) -> bool {
        matches!(
            self,
            Self::PasswordProtected
                | Self::Damaged(_)
                | Self::MetadataUnavailable {
                    unverified_open: true,
                    ..
                }
        )
    }

    pub fn summary(&self) -> String {
        match self {
            Self::Readable { pages } => {
                let unit = if *pages == 1 { "page" } else { "pages" };
                format!("PDF ready · {pages} {unit}")
            }
            Self::ImageOnly { pages } => {
                let unit = if *pages == 1 { "page" } else { "pages" };
                format!("Image-only PDF · {pages} {unit} · no selectable text")
            }
            Self::CheckingImageOnly { pages, watch } => {
                let unit = if *pages == 1 { "page" } else { "pages" };
                if watch.is_readable() {
                    format!("PDF ready · {pages} {unit}")
                } else if watch.is_incomplete() {
                    format!("PDF · {pages} {unit} · text check did not finish")
                } else if watch.is_finished() {
                    format!("Image-only PDF · {pages} {unit} · no selectable text")
                } else {
                    format!("Image-only so far · {pages} {unit} · checking the rest…")
                }
            }
            Self::PasswordProtected => {
                "Password-protected PDF · reading is blocked until unlocked".into()
            }
            Self::Damaged(reason) => format!("Damaged PDF · reading is blocked · {reason}"),
            Self::MetadataUnavailable { reason, .. } => {
                format!("PDF metadata unavailable · {reason}")
            }
            Self::Audio => "Audio attachment · enter details or keep filename".into(),
        }
    }
}

#[derive(Debug)]
pub struct StagedMedia {
    pub(crate) staged: Option<grimoire_brain::library::filing::StagedMedia>,
    pub media: Media,
    pub status: FileStatus,
    pub metadata: Option<ExtractedMetadata>,
    background_check: Option<std::thread::JoinHandle<()>>,
}

impl StagedMedia {
    #[cfg(test)]
    pub fn synthetic(
        media: Media,
        status: FileStatus,
        metadata: Option<ExtractedMetadata>,
    ) -> Self {
        Self {
            staged: None,
            media,
            status,
            metadata,
            background_check: None,
        }
    }

    pub fn cancel_background_check(&mut self) {
        if let FileStatus::CheckingImageOnly { watch, .. } = &self.status {
            watch.cancel();
        }
        if let Some(handle) = self.background_check.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for StagedMedia {
    fn drop(&mut self) {
        self.cancel_background_check();
    }
}

pub fn media_kind_for_path(path: &Path) -> Option<MediaKind> {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "pdf" => Some(MediaKind::Pdf),
        "mp3" | "m4a" | "m4b" | "aac" | "flac" | "ogg" | "opus" | "wav" => Some(MediaKind::Audio),
        _ => None,
    }
}

pub fn is_reviewable_media(path: &Path) -> bool {
    media_kind_for_path(path).is_some()
}

/// Stage and hash a local PDF or audio file before review, checking type, limits, and stability.
pub fn stage_local_media(
    library: &Path,
    source: &Path,
    cancel: &AtomicBool,
) -> Result<StagedMedia, String> {
    stage_local_media_inner(library, source, None, cancel)
}

pub fn stage_local_media_named(
    library: &Path,
    source: &Path,
    display_name: &str,
    cancel: &AtomicBool,
) -> Result<StagedMedia, String> {
    stage_local_media_inner(library, source, Some(display_name), cancel)
}

fn stage_local_media_inner(
    library: &Path,
    source: &Path,
    display_name: Option<&str>,
    cancel: &AtomicBool,
) -> Result<StagedMedia, String> {
    fs::create_dir_all(library).map_err(|e| e.to_string())?;
    let pending = if let Some(display_name) = display_name {
        grimoire_brain::library::filing::stage_local_media_named(
            library,
            source.parent().ok_or("Choose a file")?,
            source,
            display_name,
            cancel,
            |_, _| {},
        )
    } else {
        grimoire_brain::library::filing::stage_local_media(
            library,
            source.parent().ok_or("Choose a file")?,
            source,
            cancel,
            |_, _| {},
        )
    }
    .map_err(|e| e.to_string())?;
    let media = pending.media().clone();
    let kind = media.kind;
    let (status, metadata, background_check) = match kind {
        MediaKind::Audio => {
            validate_audio_header(pending.file(), &media.name)?;
            (FileStatus::Audio, None, None)
        }
        MediaKind::Pdf => inspect_staged_pdf(pending.file(), cancel)?,
        MediaKind::Epub => return Err("Use the EPUB flow for EPUB files".into()),
    };

    Ok(StagedMedia {
        staged: Some(pending),
        media,
        status,
        metadata,
        background_check,
    })
}

fn is_adts_sync(buf: &[u8]) -> bool {
    buf.len() >= 2 && buf[0] == 0xFF && (buf[1] & 0xF6) == 0xF0
}

fn id3v2_payload_prefix(mut file: &File, buf: &[u8]) -> Option<[u8; 4]> {
    use std::io::{Read, Seek, SeekFrom};

    if buf.len() < 10 || &buf[0..3] != b"ID3" || buf[6..10].iter().any(|&b| b >= 0x80) {
        return None;
    }
    let tag_size = ((buf[6] as u64) << 21)
        | ((buf[7] as u64) << 14)
        | ((buf[8] as u64) << 7)
        | (buf[9] as u64);
    let footer = if (buf[5] & 0x10) != 0 { 10 } else { 0 };
    let offset = 10u64.saturating_add(tag_size).saturating_add(footer);
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut out = [0u8; 4];
    let n = file.read(&mut out).ok()?;
    let _ = file.seek(SeekFrom::Start(0));
    (n >= 2).then_some(out)
}

/// What an MP4 `ftyp` box says about the file.
#[derive(Debug, PartialEq, Eq)]
enum Mp4Brand {
    /// An audio brand (M4A, M4B or M4P).
    Audio,
    /// A generic ISO brand that audio and video both use. Only the tracks
    /// can tell them apart.
    Generic,
    /// Not audio, or not MP4 at all.
    Other,
}

fn mp4_brand(buf: &[u8]) -> Mp4Brand {
    if buf.len() < 12 || &buf[4..8] != b"ftyp" {
        return Mp4Brand::Other;
    }
    let major = &buf[8..12];
    let non_audio_major = matches!(
        major,
        b"heic"
            | b"heix"
            | b"hevc"
            | b"avif"
            | b"avis"
            | b"mif1"
            | b"msf1"
            | b"jp2 "
            | b"M4V "
            | b"qt  "
    );
    if non_audio_major {
        return Mp4Brand::Other;
    }
    if matches!(major, b"M4A " | b"M4B " | b"M4P ") {
        return Mp4Brand::Audio;
    }
    let box_size = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    let end = if box_size >= 16 {
        box_size.min(buf.len())
    } else {
        buf.len()
    };
    let compatible: &[[u8; 4]] = if end >= 20 {
        buf[16..end].as_chunks::<4>().0
    } else {
        &[]
    };
    if compatible
        .iter()
        .any(|brand| matches!(brand, b"M4A " | b"M4B " | b"M4P "))
    {
        return Mp4Brand::Audio;
    }
    // A generic brand, as the major brand or only among the compatible
    // brands, says nothing about the tracks, so it goes to the track check.
    let generic = is_generic_brand(major) || compatible.iter().any(|brand| is_generic_brand(brand));
    if generic && !compatible.iter().any(is_picture_or_video_brand) {
        Mp4Brand::Generic
    } else {
        Mp4Brand::Other
    }
}

/// Brands any MP4 muxer may write, whatever the file holds.
fn is_generic_brand(brand: &[u8]) -> bool {
    matches!(
        brand,
        b"isom"
            | b"iso2"
            | b"iso3"
            | b"iso4"
            | b"iso5"
            | b"iso6"
            | b"iso7"
            | b"iso8"
            | b"iso9"
            | b"mp41"
            | b"mp42"
            | b"dash"
    )
}

fn is_picture_or_video_brand(brand: &[u8; 4]) -> bool {
    matches!(
        brand,
        b"avc1"
            | b"avc2"
            | b"avc3"
            | b"hvc1"
            | b"hev1"
            | b"av01"
            | b"M4V "
            | b"M4VH"
            | b"M4VP"
            | b"qt  "
            | b"heic"
            | b"heix"
            | b"hevc"
            | b"avif"
            | b"avis"
            | b"mif1"
            | b"msf1"
            | b"jp2 "
    )
}

/// The most MP4 boxes the track check looks at before it gives up.
const MP4_BOX_LIMIT: usize = 4096;

/// Whether the file's `moov` box holds a sound track and no video track,
/// read from each `trak/mdia/hdlr` handler type. Boxes are skipped by their
/// sizes, so a large `mdat` before `moov` costs one seek. A file whose
/// `moov` is missing, malformed or past the box limit is not audio.
fn mp4_tracks_are_audio_only(mut file: &File) -> bool {
    use std::io::{Seek, SeekFrom};

    let Ok(len) = file.seek(SeekFrom::End(0)) else {
        return false;
    };
    let mut budget = MP4_BOX_LIMIT;
    let found = mp4_handlers(file, 0, len, &mut budget);
    let _ = file.seek(SeekFrom::Start(0));
    found.is_some_and(|(sound, video)| sound && !video)
}

/// One box header at `at`: its type, where its contents start and where it ends.
fn mp4_box(mut file: &File, at: u64, end: u64) -> Option<([u8; 4], u64, u64)> {
    use std::io::{Read, Seek, SeekFrom};

    let mut header = [0u8; 16];
    file.seek(SeekFrom::Start(at)).ok()?;
    file.read_exact(&mut header[..8]).ok()?;
    let kind: [u8; 4] = header[4..8].try_into().ok()?;
    let (size, contents) = match u32::from_be_bytes(header[..4].try_into().ok()?) {
        0 => (end - at, at + 8),
        1 => {
            file.read_exact(&mut header[8..16]).ok()?;
            (u64::from_be_bytes(header[8..16].try_into().ok()?), at + 16)
        }
        size => (u64::from(size), at + 8),
    };
    let box_end = at.checked_add(size)?;
    (size >= contents - at && box_end <= end).then_some((kind, contents, box_end))
}

/// Walks `moov/trak/mdia/hdlr` below `[start, end)` and reports whether a
/// sound (`soun`) and a video (`vide`) handler were seen.
fn mp4_handlers(file: &File, start: u64, end: u64, budget: &mut usize) -> Option<(bool, bool)> {
    use std::io::{Read, Seek, SeekFrom};

    let mut at = start;
    while at < end {
        *budget = budget.checked_sub(1)?;
        let (kind, contents, box_end) = mp4_box(file, at, end)?;
        if &kind == b"moov" {
            let mut found = (false, false);
            let mut trak = contents;
            while trak < box_end {
                *budget = budget.checked_sub(1)?;
                let (kind, contents, trak_end) = mp4_box(file, trak, box_end)?;
                if &kind == b"trak" {
                    let mut mdia = contents;
                    while mdia < trak_end {
                        *budget = budget.checked_sub(1)?;
                        let (kind, contents, mdia_end) = mp4_box(file, mdia, trak_end)?;
                        if &kind == b"mdia" {
                            let mut hdlr = contents;
                            while hdlr < mdia_end {
                                *budget = budget.checked_sub(1)?;
                                let (kind, contents, hdlr_end) = mp4_box(file, hdlr, mdia_end)?;
                                if &kind == b"hdlr" && hdlr_end - contents >= 12 {
                                    let mut handler = [0u8; 12];
                                    let mut reader = file;
                                    reader.seek(SeekFrom::Start(contents)).ok()?;
                                    reader.read_exact(&mut handler).ok()?;
                                    match &handler[8..12] {
                                        b"soun" => found.0 = true,
                                        b"vide" => found.1 = true,
                                        _ => {}
                                    }
                                }
                                hdlr = hdlr_end;
                            }
                        }
                        mdia = mdia_end;
                    }
                }
                trak = trak_end;
            }
            return Some(found);
        }
        at = box_end;
    }
    None
}

fn ogg_first_page_payload(buf: &[u8]) -> Option<&[u8]> {
    if buf.len() < 28 || !buf.starts_with(b"OggS") {
        return None;
    }
    let segs = buf[26] as usize;
    let start = 27usize.checked_add(segs)?;
    (start < buf.len()).then(|| &buf[start..])
}

fn validate_audio_header(mut file: &File, filename: &str) -> Result<(), String> {
    use std::io::{Read, Seek, SeekFrom};

    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut header = [0u8; 64];
    let n = file.read(&mut header).map_err(|e| e.to_string())?;
    let _ = file.seek(SeekFrom::Start(0));
    let buf = &header[..n];
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let valid = match ext.as_str() {
        "mp3" => {
            buf.starts_with(b"ID3")
                || (buf.len() >= 2
                    && buf[0] == 0xFF
                    && (buf[1] & 0xE0) == 0xE0
                    && (buf[1] & 0x18) != 0x08
                    && (buf[1] & 0x06) != 0x00)
        }
        "m4a" | "m4b" => match mp4_brand(buf) {
            Mp4Brand::Audio => true,
            Mp4Brand::Generic => mp4_tracks_are_audio_only(file),
            Mp4Brand::Other => false,
        },
        "aac" => {
            buf.starts_with(b"ADIF")
                || is_adts_sync(buf)
                || id3v2_payload_prefix(file, buf)
                    .is_some_and(|p| p.starts_with(b"ADIF") || is_adts_sync(&p))
        }
        "flac" => buf.starts_with(b"fLaC"),
        "opus" => ogg_first_page_payload(buf).is_some_and(|p| p.starts_with(b"OpusHead")),
        "ogg" => ogg_first_page_payload(buf).is_some_and(|p| {
            p.starts_with(b"\x01vorbis")
                || p.starts_with(b"OpusHead")
                || p.starts_with(b"\x7fFLAC")
                || p.starts_with(b"Speex   ")
        }),
        "wav" => buf.len() >= 12 && &buf[0..4] == b"RIFF" && &buf[8..12] == b"WAVE",
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err("File does not look like a supported audio format".into())
    }
}

#[cfg(target_os = "linux")]
fn status_for_open_error(
    err: crate::pdf_reader::Error,
) -> Result<(FileStatus, Option<ExtractedMetadata>), String> {
    use crate::pdf_reader::{Error, Failure};

    match err {
        Error::Pdf(Failure::Password) => Ok((FileStatus::PasswordProtected, None)),
        Error::Pdf(Failure::InvalidFile) => Ok((
            FileStatus::Damaged("This PDF is damaged or unsupported.".into()),
            None,
        )),
        Error::Pdf(Failure::Limit) => Err("This PDF exceeds a reader limit.".into()),
        Error::Cancelled => Err("Import cancelled".into()),
        Error::Unavailable | Error::Pdf(Failure::Unavailable) => Ok((
            FileStatus::MetadataUnavailable {
                reason: "PDF helper is unavailable".into(),
                unverified_open: true,
            },
            None,
        )),
        Error::TimedOut => Ok((
            FileStatus::MetadataUnavailable {
                reason: "PDF helper timed out".into(),
                unverified_open: true,
            },
            None,
        )),
        Error::Busy => Ok((
            FileStatus::MetadataUnavailable {
                reason: "PDF helper is busy".into(),
                unverified_open: true,
            },
            None,
        )),
        Error::Exited | Error::InvalidReply => Ok((
            FileStatus::MetadataUnavailable {
                reason: "PDF helper stopped while reading".into(),
                unverified_open: true,
            },
            None,
        )),
        Error::Pdf(_) => Ok((FileStatus::Damaged("Could not inspect PDF.".into()), None)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PageTextProbe {
    FoundText,
    NoText,
    PageError,
    SessionLost,
}

fn spawn_image_only_scan<F>(
    start_page: u32,
    pages: u32,
    check_page: F,
) -> (FileStatus, Option<std::thread::JoinHandle<()>>)
where
    F: FnMut(u32, &ImageOnlyWatch) -> PageTextProbe + Send + 'static,
{
    spawn_image_only_scan_with(start_page, pages, check_page, |task| {
        std::thread::Builder::new()
            .name("pdf-image-check".into())
            .spawn(task)
    })
}

fn spawn_image_only_scan_with<F, S>(
    start_page: u32,
    pages: u32,
    mut check_page: F,
    spawn_thread: S,
) -> (FileStatus, Option<std::thread::JoinHandle<()>>)
where
    F: FnMut(u32, &ImageOnlyWatch) -> PageTextProbe + Send + 'static,
    S: FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<std::thread::JoinHandle<()>>,
{
    if start_page >= pages {
        return (FileStatus::ImageOnly { pages }, None);
    }
    let watch = ImageOnlyWatch::new();
    let worker_watch = watch.clone();
    let handle = spawn_thread(Box::new(move || {
        let mut had_error = false;
        for page in start_page..pages {
            if worker_watch.is_cancelled() {
                break;
            }
            match check_page(page, &worker_watch) {
                PageTextProbe::FoundText => {
                    if !worker_watch.is_cancelled() {
                        worker_watch.incomplete.store(false, Ordering::Release);
                        worker_watch.found_text.store(true, Ordering::Release);
                    }
                    return;
                }
                PageTextProbe::NoText => {}
                PageTextProbe::PageError => {
                    had_error = true;
                }
                PageTextProbe::SessionLost => {
                    had_error = true;
                    break;
                }
            }
        }
        if !worker_watch.is_cancelled() {
            if had_error {
                worker_watch.incomplete.store(true, Ordering::Release);
            } else {
                worker_watch.finished.store(true, Ordering::Release);
            }
        }
    }))
    .ok();
    match handle {
        Some(handle) => (FileStatus::CheckingImageOnly { pages, watch }, Some(handle)),
        None => {
            watch.incomplete.store(true, Ordering::Release);
            (FileStatus::CheckingImageOnly { pages, watch }, None)
        }
    }
}

/// What inspecting a staged PDF found, and the background image-only check, if one started.
type StagedPdfInspection = (
    FileStatus,
    Option<ExtractedMetadata>,
    Option<std::thread::JoinHandle<()>>,
);

#[cfg(target_os = "linux")]
fn inspect_staged_pdf(file: &File, cancel: &AtomicBool) -> Result<StagedPdfInspection, String> {
    use crate::pdf_reader::{Error, Failure, Reply, Request, Session};

    let cancelled = || cancel.load(Ordering::Relaxed);
    match Session::open(file, cancelled) {
        Ok(mut session) => {
            let pages = session.page_count();
            match session.request(Request::Metadata, cancelled) {
                Ok(Reply::Metadata(meta)) => {
                    let extracted = ExtractedMetadata::from(*meta);
                    if extracted.image_only && pages > 3 {
                        let preempted = Arc::new(AtomicBool::new(false));
                        session.mark_background(Arc::clone(&preempted));
                        let (status, handle) =
                            spawn_image_only_scan(3, pages, move |page, watch| {
                                let cancelled =
                                    || watch.is_cancelled() || preempted.load(Ordering::Acquire);
                                match session.request(Request::PageHasText(page), cancelled) {
                                    Ok(Reply::PageHasText(true)) => PageTextProbe::FoundText,
                                    Ok(Reply::PageHasText(false)) => PageTextProbe::NoText,
                                    Err(Error::Pdf(
                                        Failure::InvalidPage | Failure::Text | Failure::Render,
                                    )) => PageTextProbe::PageError,
                                    _ => PageTextProbe::SessionLost,
                                }
                            });
                        Ok((status, Some(extracted), handle))
                    } else if extracted.image_only {
                        Ok((FileStatus::ImageOnly { pages }, Some(extracted), None))
                    } else {
                        Ok((FileStatus::Readable { pages }, Some(extracted), None))
                    }
                }
                Err(Error::Cancelled) => Err("Import cancelled".into()),
                Err(Error::Pdf(Failure::Limit)) => Err("This PDF exceeds a reader limit.".into()),
                Err(Error::TimedOut) => Ok((
                    FileStatus::MetadataUnavailable {
                        reason: "PDF helper timed out".into(),
                        unverified_open: false,
                    },
                    None,
                    None,
                )),
                Err(Error::Exited | Error::InvalidReply) => Ok((
                    FileStatus::MetadataUnavailable {
                        reason: "PDF helper stopped while reading".into(),
                        unverified_open: false,
                    },
                    None,
                    None,
                )),
                Err(_) | Ok(_) => Ok((FileStatus::Readable { pages }, None, None)),
            }
        }
        Err(err) => status_for_open_error(err).map(|(s, m)| (s, m, None)),
    }
}

#[cfg(not(target_os = "linux"))]
fn inspect_staged_pdf(_file: &File, _cancel: &AtomicBool) -> Result<StagedPdfInspection, String> {
    Ok((
        FileStatus::MetadataUnavailable {
            reason: "PDF inspection is Linux-only".into(),
            unverified_open: true,
        },
        None,
        None,
    ))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    SourceType,
    Title,
    Author,
    Issued,
    Publisher,
    Edition,
    Doi,
    Isbn,
}

impl FieldKind {
    pub const ALL: [Self; 8] = [
        Self::SourceType,
        Self::Title,
        Self::Author,
        Self::Issued,
        Self::Publisher,
        Self::Edition,
        Self::Doi,
        Self::Isbn,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::SourceType => "Type",
            Self::Title => "Title",
            Self::Author => "Author",
            Self::Issued => "Issued",
            Self::Publisher => "Publisher / Container",
            Self::Edition => "Edition",
            Self::Doi => "DOI",
            Self::Isbn => "ISBN",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldSource {
    Blank,
    Default,
    Filename,
    PdfInfo,
    PdfXmp,
    PdfInfoAndXmp,
    Catalogue(&'static str),
    Edited,
}

impl FieldSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Blank => "blank",
            Self::Default => "default",
            Self::Filename => "filename (low confidence)",
            Self::PdfInfo => "PDF Info",
            Self::PdfXmp => "XMP",
            Self::PdfInfoAndXmp => "PDF Info + XMP",
            Self::Catalogue(name) => name,
            Self::Edited => "edited",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewField {
    pub value: String,
    pub source: FieldSource,
    pub alternatives: Vec<(FieldSource, String)>,
}

impl ReviewField {
    fn blank() -> Self {
        Self {
            value: String::new(),
            source: FieldSource::Blank,
            alternatives: Vec::new(),
        }
    }

    fn with_value(value: String, source: FieldSource) -> Self {
        if value.trim().is_empty() {
            Self::blank()
        } else {
            Self {
                value: value.trim().to_owned(),
                source,
                alternatives: Vec::new(),
            }
        }
    }

    pub fn has_disagreement(&self) -> bool {
        !self.alternatives.is_empty()
    }

    pub fn is_blank(&self) -> bool {
        self.value.trim().is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PublisherRole {
    Publisher,
    Container,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewForm {
    pub source_type: ReviewField,
    pub title: ReviewField,
    pub author: ReviewField,
    // Keep the original structured CSL author array from a catalogue record
    // alongside the flattened display text (and alternatives) until edited.
    author_structured_json: Option<String>,
    author_alt_structured_json: Vec<Option<String>>,
    pub issued: ReviewField,
    pub publisher: ReviewField,
    // The form shares one row for a publisher or a journal title. Keep the
    // role with the active value and with each alternative so cycling swaps both.
    publisher_role: PublisherRole,
    publisher_alt_roles: Vec<PublisherRole>,
    pub edition: ReviewField,
    pub doi: ReviewField,
    pub isbn: ReviewField,
    /// File creation date from Info/XMP (informational only; never used as publication date).
    pub file_date: Option<String>,
    /// Explicit confirmation required before saving a password-protected or damaged PDF.
    pub keep_blocked_confirmed: bool,
}

impl ReviewForm {
    pub fn from_local(filename: &str, kind: MediaKind, meta: Option<&ExtractedMetadata>) -> Self {
        let mut form = Self {
            source_type: ReviewField::with_value("book".into(), FieldSource::Default),
            title: ReviewField::blank(),
            author: ReviewField::blank(),
            author_structured_json: None,
            author_alt_structured_json: Vec::new(),
            issued: ReviewField::blank(),
            publisher: ReviewField::blank(),
            publisher_role: PublisherRole::Publisher,
            publisher_alt_roles: Vec::new(),
            edition: ReviewField::blank(),
            doi: ReviewField::blank(),
            isbn: ReviewField::blank(),
            file_date: None,
            keep_blocked_confirmed: false,
        };

        if let Some(meta) = meta {
            form.title = merge_pair(meta.info.title.as_deref(), meta.xmp.title.as_deref());
            let xmp_authors = (!meta.xmp.creators.is_empty()).then(|| meta.xmp.creators.join("; "));
            form.author = merge_pair(meta.info.author.as_deref(), xmp_authors.as_deref());
            form.author_alt_structured_json = vec![None; form.author.alternatives.len()];

            // Publication date ONLY from publication evidence (XMP dc:date).
            // Info CreationDate / ModDate and XMP CreateDate describe the file, never publication.
            if let Some(year) = meta.xmp.date.as_deref().and_then(extract_year) {
                form.issued = ReviewField::with_value(year, FieldSource::PdfXmp);
            }
            form.file_date = meta
                .xmp
                .create_date
                .clone()
                .or_else(|| meta.info.creation_date.clone());

            if let Some(container) = meta.xmp.container.as_deref() {
                form.publisher = ReviewField::with_value(container.to_owned(), FieldSource::PdfXmp);
                form.publisher_role = PublisherRole::Container;
                if let Some(pub_name) = meta.xmp.publisher.as_deref()
                    && !same_text(pub_name, container)
                {
                    form.publisher
                        .alternatives
                        .push((FieldSource::PdfXmp, pub_name.to_owned()));
                    form.publisher_alt_roles.push(PublisherRole::Publisher);
                }
                form.source_type =
                    ReviewField::with_value("article-journal".into(), FieldSource::PdfXmp);
            } else if let Some(pub_name) = meta.xmp.publisher.as_deref() {
                form.publisher = ReviewField::with_value(pub_name.to_owned(), FieldSource::PdfXmp);
                form.publisher_role = PublisherRole::Publisher;
            }

            if let Some(edition) = meta.xmp.edition.as_deref() {
                form.edition = ReviewField::with_value(edition.to_owned(), FieldSource::PdfXmp);
            }

            let info_subject = (!meta.info.subject_shortened)
                .then_some(meta.info.subject.as_deref())
                .flatten();
            let info_keywords = (!meta.info.keywords_shortened)
                .then_some(meta.info.keywords.as_deref())
                .flatten();
            let info_doi = find_doi_in_texts([info_subject, info_keywords]);
            let xmp_doi = (!meta.xmp.doi_shortened)
                .then_some(meta.xmp.doi.as_deref())
                .flatten()
                .and_then(query::doi)
                .or_else(|| {
                    (!meta.xmp.identifiers_shortened)
                        .then(|| {
                            meta.xmp
                                .identifiers
                                .iter()
                                .find_map(|id| find_doi_in_text(id))
                        })
                        .flatten()
                });
            form.doi = merge_pair(info_doi.as_deref(), xmp_doi.as_deref());

            let info_isbn = find_isbn_in_texts([info_subject, info_keywords]);
            let xmp_isbn = (!meta.xmp.isbn_shortened)
                .then_some(meta.xmp.isbn.as_deref())
                .flatten()
                .and_then(query::isbn)
                .or_else(|| {
                    (!meta.xmp.identifiers_shortened)
                        .then(|| {
                            meta.xmp
                                .identifiers
                                .iter()
                                .find_map(|id| find_isbn_in_text(id))
                        })
                        .flatten()
                });
            form.isbn = merge_pair(info_isbn.as_deref(), xmp_isbn.as_deref());

            if form.source_type.source == FieldSource::Default
                && !form.doi.is_blank()
                && form.isbn.is_blank()
            {
                form.source_type =
                    ReviewField::with_value("article-journal".into(), form.doi.source);
            }
        }

        if form.title.is_blank()
            && let Some(suggested) = filename_title_suggestion(filename)
        {
            form.title = ReviewField::with_value(suggested, FieldSource::Filename);
        }

        if kind == MediaKind::Audio && form.source_type.source == FieldSource::Default {
            form.source_type = ReviewField::with_value("book".into(), FieldSource::Default);
        }

        form
    }

    pub fn field(&self, kind: FieldKind) -> &ReviewField {
        match kind {
            FieldKind::SourceType => &self.source_type,
            FieldKind::Title => &self.title,
            FieldKind::Author => &self.author,
            FieldKind::Issued => &self.issued,
            FieldKind::Publisher => &self.publisher,
            FieldKind::Edition => &self.edition,
            FieldKind::Doi => &self.doi,
            FieldKind::Isbn => &self.isbn,
        }
    }

    pub fn field_mut(&mut self, kind: FieldKind) -> &mut ReviewField {
        match kind {
            FieldKind::SourceType => &mut self.source_type,
            FieldKind::Title => &mut self.title,
            FieldKind::Author => &mut self.author,
            FieldKind::Issued => &mut self.issued,
            FieldKind::Publisher => &mut self.publisher,
            FieldKind::Edition => &mut self.edition,
            FieldKind::Doi => &mut self.doi,
            FieldKind::Isbn => &mut self.isbn,
        }
    }

    pub fn edit_field(&mut self, kind: FieldKind, value: &str) -> Result<(), String> {
        let trimmed = value.trim();
        let normalized = match kind {
            FieldKind::SourceType => {
                if trimmed.is_empty() {
                    return Err("Enter a source type such as book or article-journal".into());
                }
                trimmed.to_owned()
            }
            FieldKind::Title => {
                if trimmed.is_empty() {
                    return Err("Enter a title".into());
                }
                trimmed.to_owned()
            }
            FieldKind::Issued => {
                if trimmed.is_empty() {
                    String::new()
                } else {
                    let year: i32 = trimmed
                        .parse()
                        .map_err(|_| "Enter a publication year as a number".to_owned())?;
                    if !(1..=9999).contains(&year) {
                        return Err("Enter a year between 1 and 9999".into());
                    }
                    year.to_string()
                }
            }
            FieldKind::Doi => {
                if trimmed.is_empty() {
                    String::new()
                } else {
                    query::doi(trimmed)
                        .ok_or_else(|| "Enter a valid DOI beginning with 10.".to_owned())?
                }
            }
            FieldKind::Isbn => {
                if trimmed.is_empty() {
                    String::new()
                } else {
                    query::isbn(trimmed)
                        .ok_or_else(|| "Enter a valid ISBN-10 or ISBN-13".to_owned())?
                }
            }
            FieldKind::Author | FieldKind::Publisher | FieldKind::Edition => trimmed.to_owned(),
        };
        let field = self.field_mut(kind);
        field.value = normalized;
        field.source = FieldSource::Edited;
        if kind == FieldKind::Author {
            self.author_structured_json = None;
        }
        Ok(())
    }

    /// Cycle a field's primary value with its next recorded alternative (e.g. PDF Info vs XMP).
    pub fn cycle_alternative(&mut self, kind: FieldKind) -> bool {
        let field = self.field_mut(kind);
        if field.alternatives.is_empty() {
            return false;
        }
        let (alt_source, alt_value) = field.alternatives.remove(0);
        let old_value = std::mem::replace(&mut field.value, alt_value);
        let old_source = std::mem::replace(&mut field.source, alt_source);
        let had_old = !old_value.is_empty();
        if had_old {
            field.alternatives.push((old_source, old_value));
        }
        if kind == FieldKind::Publisher && !self.publisher_alt_roles.is_empty() {
            let alt_role = self.publisher_alt_roles.remove(0);
            let old_role = std::mem::replace(&mut self.publisher_role, alt_role);
            if had_old {
                self.publisher_alt_roles.push(old_role);
            }
        } else if kind == FieldKind::Author && !self.author_alt_structured_json.is_empty() {
            let alt_structured = self.author_alt_structured_json.remove(0);
            let old_structured =
                std::mem::replace(&mut self.author_structured_json, alt_structured);
            if had_old {
                self.author_alt_structured_json.push(old_structured);
            }
        }
        true
    }

    /// The role `to_edition` saves the publisher under: an edited publisher
    /// follows the source type (an article's goes to `container-title`), an
    /// unedited one keeps the role it came with.
    fn saved_publisher_role(&self) -> PublisherRole {
        if self.publisher.source != FieldSource::Edited {
            return self.publisher_role;
        }
        let source_type = match self.source_type.value.trim() {
            "" => "book",
            other => other,
        };
        if source_type.starts_with("article") || source_type == "paper-conference" {
            PublisherRole::Container
        } else {
            PublisherRole::Publisher
        }
    }

    pub fn to_edition(&self, now_ts: i64) -> Result<Edition, String> {
        let title = self.title.value.trim();
        if title.is_empty() {
            return Err("Enter a title before saving".into());
        }
        let source_type = if self.source_type.value.trim().is_empty() {
            "book"
        } else {
            self.source_type.value.trim()
        };
        let mut record = serde_json::Map::new();
        record.insert("type".into(), json!(source_type));
        record.insert("title".into(), json!(title));

        if !self.author.value.trim().is_empty() {
            if self.author.source != FieldSource::Edited
                && let Some(raw) = self.author_structured_json.as_deref()
                && let Ok(Value::Array(names)) = serde_json::from_str::<Value>(raw)
                && !names.is_empty()
            {
                record.insert("author".into(), Value::Array(names));
            } else {
                let names: Vec<Value> = self
                    .author
                    .value
                    .split(';')
                    .filter_map(|name| {
                        let name = name.trim();
                        if name.is_empty() {
                            return None;
                        }
                        Some(if let Some((family, given)) = name.split_once(',') {
                            json!({"family": family.trim(), "given": given.trim()})
                        } else {
                            json!({"literal": name})
                        })
                    })
                    .collect();
                if !names.is_empty() {
                    record.insert("author".into(), json!(names));
                }
            }
        }

        if !self.issued.value.trim().is_empty() {
            let year: i32 = self
                .issued
                .value
                .trim()
                .parse()
                .map_err(|_| "Enter a publication year as a number".to_owned())?;
            record.insert("issued".into(), json!({"date-parts": [[year]]}));
        }

        if !self.publisher.value.trim().is_empty() {
            let key = match self.saved_publisher_role() {
                PublisherRole::Container => "container-title",
                PublisherRole::Publisher => "publisher",
            };
            record.insert(key.into(), json!(self.publisher.value.trim()));
        }

        if !self.edition.value.trim().is_empty() {
            record.insert("edition".into(), json!(self.edition.value.trim()));
        }

        if !self.doi.value.trim().is_empty() {
            record.insert("DOI".into(), json!(self.doi.value.trim()));
        }

        if !self.isbn.value.trim().is_empty() {
            record.insert("ISBN".into(), json!(self.isbn.value.trim()));
        }

        let mut edition = Edition::new(record, now_ts);
        if !self.edition.value.trim().is_empty() {
            edition.label = self.edition.value.trim().to_owned();
        }
        if !edition.is_valid() {
            return Err("Edition details are incomplete or invalid".into());
        }
        Ok(edition)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LookupQueryKind {
    Doi(String),
    Isbn(String),
    TitleAuthor(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LookupPlan {
    pub query: String,
    pub kind: LookupQueryKind,
    pub providers: &'static str,
    pub sent_fields: String,
    pub submitted_doi: Option<String>,
    pub submitted_isbn: Option<String>,
}

impl LookupPlan {
    /// Suggest the best explicit lookup query from local fields:
    /// validated DOI to Crossref, else validated ISBN to Open Library, else title/author.
    pub fn with_form_snapshot(mut self, form: &ReviewForm) -> Self {
        self.submitted_doi = query::doi(&form.doi.value);
        self.submitted_isbn = query::isbn(&form.isbn.value);
        self
    }

    pub fn from_form(form: &ReviewForm) -> Self {
        let submitted_doi = query::doi(&form.doi.value);
        let submitted_isbn = query::isbn(&form.isbn.value);
        if let Some(doi) = query::doi(&form.doi.value) {
            return Self {
                query: doi.clone(),
                sent_fields: format!("DOI: {doi}"),
                kind: LookupQueryKind::Doi(doi),
                providers: "Crossref",
                submitted_doi,
                submitted_isbn,
            };
        }
        if let Some(isbn) = query::isbn(&form.isbn.value) {
            return Self {
                query: isbn.clone(),
                sent_fields: format!("ISBN: {isbn}"),
                kind: LookupQueryKind::Isbn(isbn),
                providers: "Open Library",
                submitted_doi,
                submitted_isbn,
            };
        }
        let mut parts = Vec::new();
        if !form.title.is_blank() {
            parts.push(form.title.value.trim());
        }
        if !form.author.is_blank() {
            parts.push(form.author.value.trim());
        }
        let text = parts.join(" ");
        Self {
            sent_fields: if text.is_empty() {
                "Query: (enter a DOI, ISBN, title, or author)".into()
            } else {
                format!("Title/Author: {text}")
            },
            query: text.clone(),
            kind: LookupQueryKind::TitleAuthor(text),
            providers: "Open Library and Crossref",
            submitted_doi,
            submitted_isbn,
        }
    }

    pub fn from_input(raw: &str) -> Result<Self, String> {
        let Some(classified) = query::classify(raw) else {
            return Err("Enter a DOI, ISBN, or at least 3 characters to look up".into());
        };
        match classified {
            Query::Doi(doi) => Ok(Self {
                query: doi.clone(),
                sent_fields: format!("DOI: {doi}"),
                kind: LookupQueryKind::Doi(doi),
                providers: "Crossref",
                submitted_doi: None,
                submitted_isbn: None,
            }),
            Query::Isbn(isbn) => Ok(Self {
                query: isbn.clone(),
                sent_fields: format!("ISBN: {isbn}"),
                kind: LookupQueryKind::Isbn(isbn),
                providers: "Open Library",
                submitted_doi: None,
                submitted_isbn: None,
            }),
            Query::Text(text) => Ok(Self {
                query: text.clone(),
                sent_fields: format!("Title/Author: {text}"),
                kind: LookupQueryKind::TitleAuthor(text),
                providers: "Open Library and Crossref",
                submitted_doi: None,
                submitted_isbn: None,
            }),
            Query::Address(_) => {
                Err("Enter a DOI, ISBN, or title/author query (web URLs are not sent)".into())
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldDiff {
    pub field: FieldKind,
    pub current: String,
    pub suggested: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CandidateMatch {
    pub hit: Hit,
    pub provider: &'static str,
    pub differences: Vec<FieldDiff>,
    pub exact_id_match: bool,
    pub conflicting_id: bool,
}

pub struct ReviewLookup {
    search: Search,
    attachment_sha256: String,
    generation: u64,
    resolve_generation: u64,
    active: Option<(u64, LookupPlan)>,
    candidates: Vec<CandidateMatch>,
    selected: usize,
    edition_selected: usize,
    resolving: Option<(u64, u64, &'static str, Receiver<sources::Record>)>,
    #[cfg(test)]
    retired_resolving: Vec<Receiver<sources::Record>>,
    notice: Option<String>,
    auto_applied_generation: Option<u64>,
    needs_reconcile: bool,
    closed: bool,
}

impl ReviewLookup {
    pub fn new(fetch: Arc<dyn Fetch>, online: bool, attachment_sha256: String) -> Self {
        Self {
            search: Search::new(fetch, online),
            attachment_sha256,
            generation: 0,
            resolve_generation: 0,
            active: None,
            candidates: Vec::new(),
            selected: 0,
            edition_selected: 0,
            resolving: None,
            #[cfg(test)]
            retired_resolving: Vec::new(),
            notice: None,
            auto_applied_generation: None,
            needs_reconcile: false,
            closed: false,
        }
    }

    pub fn status(&self) -> &SearchStatus {
        self.search.status()
    }

    pub fn candidates(&self) -> &[CandidateMatch] {
        &self.candidates
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn editions(&self) -> Option<(&Hit, &[Hit], bool)> {
        self.search.editions()
    }

    pub fn edition_selected(&self) -> usize {
        self.edition_selected
    }

    pub fn is_resolving(&self) -> bool {
        self.resolving.is_some()
    }

    pub fn take_notice(&mut self) -> Option<String> {
        self.notice.take()
    }

    pub fn active_plan(&self) -> Option<&LookupPlan> {
        self.active.as_ref().map(|(_, plan)| plan)
    }

    pub fn start(&mut self, plan: LookupPlan, now: Instant) -> Result<(), String> {
        if self.closed {
            return Err("Review is closed".into());
        }
        if *self.search.status() == SearchStatus::Off {
            return Err("Online catalogue lookup is off · Settings › Writing › Manuscript".into());
        }
        self.generation += 1;
        self.candidates.clear();
        self.selected = 0;
        self.edition_selected = 0;
        self.search.close_editions();
        self.cancel_resolve();
        self.auto_applied_generation = None;
        self.notice = None;
        self.search.edit(&plan.query, now);
        self.search.submit(now);
        self.active = Some((self.generation, plan));
        self.needs_reconcile = true;
        Ok(())
    }

    pub fn close(&mut self) {
        self.closed = true;
        self.generation += 1;
        self.active = None;
        self.cancel_resolve();
        self.candidates.clear();
        self.needs_reconcile = false;
        self.search.close_editions();
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn set_attachment(&mut self, sha256: String) {
        if sha256 != self.attachment_sha256 {
            self.attachment_sha256 = sha256;
            self.generation += 1;
            self.active = None;
            self.cancel_resolve();
            self.candidates.clear();
            self.needs_reconcile = false;
            self.search.close_editions();
        }
    }

    pub fn move_selection(&mut self, down: bool) {
        if let Some((_, editions, _)) = self.search.editions() {
            let last = editions.len().saturating_sub(1);
            self.edition_selected = if down {
                self.edition_selected.saturating_add(1).min(last)
            } else {
                self.edition_selected.saturating_sub(1)
            };
            if down && self.edition_selected == last {
                self.search.more_editions(Instant::now());
            }
        } else {
            let last = self.candidates.len().saturating_sub(1);
            self.selected = if down {
                self.selected.saturating_add(1).min(last)
            } else {
                self.selected.saturating_sub(1)
            };
        }
    }

    pub fn open_editions(&mut self, now: Instant) -> bool {
        let Some(candidate) = self.candidates.get(self.selected) else {
            return false;
        };
        if candidate.hit.work.is_none() {
            return false;
        }
        self.edition_selected = 0;
        self.search.open_editions(self.selected, now);
        true
    }

    pub fn close_editions(&mut self) -> bool {
        if self.search.editions().is_some() {
            self.search.close_editions();
            self.edition_selected = 0;
            true
        } else {
            false
        }
    }

    pub fn begin_resolve(&mut self, provider: &'static str, receiver: Receiver<sources::Record>) {
        self.cancel_resolve();
        self.resolving = Some((self.generation, self.resolve_generation, provider, receiver));
    }

    pub fn cancel_resolve(&mut self) {
        self.resolve_generation += 1;
        #[cfg(test)]
        if let Some((_, _, _, rx)) = self.resolving.take() {
            self.retired_resolving.push(rx);
            return;
        }
        self.resolving = None;
    }

    #[cfg(test)]
    pub fn wait_retired_resolves(&mut self, timeout: std::time::Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        for rx in self.retired_resolving.drain(..) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(remaining) {
                Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    return Err("timed out waiting for cancelled resolver thread".into());
                }
            }
        }
        Ok(())
    }

    pub fn apply_ready(
        &mut self,
        form: &mut ReviewForm,
        record: &sources::Record,
        provider: &'static str,
    ) -> usize {
        self.cancel_resolve();
        apply_record(form, record, provider, true)
    }

    pub fn selected_hit(&self) -> Option<(Hit, &'static str)> {
        if let Some((_, editions, _)) = self.search.editions() {
            let hit = editions.get(self.edition_selected)?.clone();
            let provider = hit_provider(&hit);
            Some((hit, provider))
        } else {
            let candidate = self.candidates.get(self.selected)?;
            Some((candidate.hit.clone(), candidate.provider))
        }
    }

    /// Advance in-flight catalogue lookups and apply safe auto-prefill on unambiguous exact ID hits.
    /// Discards replies if the review was closed, superseded by a newer query, or the attachment changed.
    pub fn tick(
        &mut self,
        form: &mut ReviewForm,
        current_attachment_sha256: &str,
        now: Instant,
    ) -> bool {
        if self.closed || current_attachment_sha256 != self.attachment_sha256 {
            self.cancel_resolve();
            return false;
        }
        let mut changed = false;

        if let Some((generation, resolve_generation, provider, rx)) = &self.resolving {
            let generation = *generation;
            let resolve_generation = *resolve_generation;
            let provider = *provider;
            match rx.try_recv() {
                Ok(record) => {
                    self.resolving = None;
                    if generation == self.generation
                        && resolve_generation == self.resolve_generation
                        && !self.closed
                    {
                        apply_record(form, &record, provider, true);
                        self.notice =
                            Some(format!("Applied {provider} details (typed fields kept)"));
                        changed = true;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.resolving = None;
                    if generation == self.generation
                        && resolve_generation == self.resolve_generation
                        && !self.closed
                    {
                        self.notice = Some("Author name lookup stopped".into());
                        changed = true;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        let search_changed = self.search.tick(now);
        if search_changed || self.needs_reconcile {
            self.needs_reconcile = false;
            changed = true;
            self.reconcile_hits(form);
        }

        changed
    }

    fn reconcile_hits(&mut self, form: &mut ReviewForm) {
        let Some((generation, plan)) = self.active.clone() else {
            return;
        };
        if generation != self.generation || self.closed {
            return;
        }
        let hits = self.search.hits();
        let candidates: Vec<CandidateMatch> = hits
            .iter()
            .map(|hit| {
                evaluate_candidate_with_snapshot(
                    hit,
                    form,
                    &plan.kind,
                    plan.submitted_doi.as_deref(),
                    plan.submitted_isbn.as_deref(),
                )
            })
            .collect();

        let done = *self.search.status() == SearchStatus::Done;
        if done
            && self.auto_applied_generation != Some(generation)
            && candidates.len() == 1
            && candidates[0].exact_id_match
            && !candidates[0].conflicting_id
        {
            self.auto_applied_generation = Some(generation);
            let filled = apply_record(
                form,
                &candidates[0].hit.record,
                candidates[0].provider,
                false,
            );
            if filled > 0 {
                self.notice = Some(format!(
                    "Prefilled {filled} blank field{} from {}",
                    if filled == 1 { "" } else { "s" },
                    candidates[0].provider
                ));
            }
            // Recompute diffs after prefill so any remaining disagreements stay visible.
            self.candidates = hits
                .iter()
                .map(|hit| {
                    evaluate_candidate_with_snapshot(
                        hit,
                        form,
                        &plan.kind,
                        plan.submitted_doi.as_deref(),
                        plan.submitted_isbn.as_deref(),
                    )
                })
                .collect();
        } else {
            self.candidates = candidates;
        }
        self.selected = self.selected.min(self.candidates.len().saturating_sub(1));
    }
}

/// Apply a catalogue record to the review form.
/// - ALWAYS preserves fields with `FieldSource::Edited`.
/// - When `overwrite_untyped` is false (auto-prefill on exact ID match), fills ONLY blank fields.
/// - When `overwrite_untyped` is true (explicit candidate choice), fills blank and non-edited fields.
///
/// Returns the number of fields updated.
pub fn apply_record(
    form: &mut ReviewForm,
    record: &sources::Record,
    provider: &'static str,
    overwrite_untyped: bool,
) -> usize {
    let extracted = record_fields(record);
    let mut updated = 0;
    for (kind, value) in extracted {
        let Some(value) = value else {
            continue;
        };
        if value.trim().is_empty() {
            continue;
        }
        if form.field(kind).source == FieldSource::Edited {
            continue;
        }
        if kind == FieldKind::Isbn
            && let Some(local) = query::isbn(&form.isbn.value)
        {
            let matches_any = record
                .get("ISBN")
                .and_then(Value::as_array)
                .is_some_and(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .any(|item| same_isbn(item, &local))
                });
            if matches_any {
                continue;
            }
        }
        let is_blank = form.field(kind).is_blank();
        let may_fill = overwrite_untyped || is_blank;
        if !may_fill {
            continue;
        }
        let new_publisher_role = (kind == FieldKind::Publisher).then(|| {
            if record
                .get("container-title")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty())
            {
                PublisherRole::Container
            } else {
                PublisherRole::Publisher
            }
        });
        let new_author_structured = (kind == FieldKind::Author).then(|| {
            record
                .get("author")
                .filter(|v| v.as_array().is_some_and(|a| !a.is_empty()))
                .and_then(|v| serde_json::to_string(v).ok())
        });
        let text_differs = !same_text(&form.field(kind).value, &value);
        let structured_differs = overwrite_untyped
            && match kind {
                FieldKind::Publisher => {
                    new_publisher_role.is_some_and(|r| r != form.publisher_role)
                }
                FieldKind::Author => new_author_structured
                    .as_ref()
                    .is_some_and(|s| s != &form.author_structured_json),
                _ => false,
            };
        if text_differs || structured_differs {
            let prev_source = form.field(kind).source;
            let prev_value = form.field(kind).value.clone();
            let mut pushed_prev = false;
            if !is_blank && prev_source != FieldSource::Default {
                let prev = (prev_source, prev_value);
                let already_present = match kind {
                    FieldKind::Publisher => form
                        .field(kind)
                        .alternatives
                        .iter()
                        .zip(form.publisher_alt_roles.iter())
                        .any(|(alt, &role)| alt == &prev && role == form.publisher_role),
                    FieldKind::Author => form
                        .field(kind)
                        .alternatives
                        .iter()
                        .zip(form.author_alt_structured_json.iter())
                        .any(|(alt, s)| alt == &prev && s == &form.author_structured_json),
                    _ => form.field(kind).alternatives.contains(&prev),
                };
                if !already_present {
                    form.field_mut(kind).alternatives.push(prev);
                    pushed_prev = true;
                }
            }
            let field = form.field_mut(kind);
            field.value = value;
            field.source = FieldSource::Catalogue(provider);
            if let Some(new_role) = new_publisher_role {
                if pushed_prev {
                    form.publisher_alt_roles.push(form.publisher_role);
                }
                form.publisher_role = new_role;
            } else if let Some(new_structured) = new_author_structured {
                if pushed_prev {
                    form.author_alt_structured_json
                        .push(form.author_structured_json.take());
                }
                form.author_structured_json = new_structured;
            }
            updated += 1;
        }
    }
    updated
}

pub fn hit_provider(hit: &Hit) -> &'static str {
    if let Some(cat) = hit.record.get("x-wros-catalogue") {
        if cat.get("crossref_doi").is_some() || cat.get("doi").is_some() {
            return "Crossref";
        }
        if cat.get("openlibrary_work").is_some() || cat.get("openlibrary_edition").is_some() {
            return "Open Library";
        }
    }
    if hit.work.is_some() {
        "Open Library"
    } else if hit.record.get("DOI").is_some() {
        "Crossref"
    } else {
        "Open Library"
    }
}

fn canonical_isbn(raw: &str) -> String {
    let upper = raw.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    if bytes.len() == 10
        && bytes[..9].iter().all(u8::is_ascii_digit)
        && (bytes[9].is_ascii_digit() || bytes[9] == b'X')
    {
        let mut digits = [0u8; 12];
        digits[0] = 9;
        digits[1] = 7;
        digits[2] = 8;
        for i in 0..9 {
            digits[3 + i] = bytes[i] - b'0';
        }
        let sum: u32 = digits
            .iter()
            .enumerate()
            .map(|(i, &d)| u32::from(d) * if i % 2 == 0 { 1 } else { 3 })
            .sum();
        let check = ((10 - (sum % 10)) % 10) as u8;
        let mut out = String::with_capacity(13);
        out.push_str("978");
        out.push_str(&upper[..9]);
        out.push((b'0' + check) as char);
        return out;
    }
    upper
}

fn same_isbn(a: &str, b: &str) -> bool {
    canonical_isbn(a) == canonical_isbn(b)
}

#[cfg(test)]
fn evaluate_candidate(
    hit: &Hit,
    form: &ReviewForm,
    query_kind: &LookupQueryKind,
) -> CandidateMatch {
    evaluate_candidate_with_snapshot(hit, form, query_kind, None, None)
}

fn evaluate_candidate_with_snapshot(
    hit: &Hit,
    form: &ReviewForm,
    query_kind: &LookupQueryKind,
    submitted_doi: Option<&str>,
    submitted_isbn: Option<&str>,
) -> CandidateMatch {
    let provider = hit_provider(hit);
    let fields = record_fields(&hit.record);
    let mut differences = Vec::new();
    for (kind, suggested) in &fields {
        let Some(suggested) = suggested else {
            continue;
        };
        if suggested.trim().is_empty() {
            continue;
        }
        let current = form.field(*kind).value.trim();
        if !same_text(current, suggested) {
            differences.push(FieldDiff {
                field: *kind,
                current: current.to_owned(),
                suggested: suggested.clone(),
            });
        } else if *kind == FieldKind::Publisher {
            let new_role = if hit
                .record
                .get("container-title")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty())
            {
                PublisherRole::Container
            } else {
                PublisherRole::Publisher
            };
            if new_role != form.saved_publisher_role() {
                let role_label = match new_role {
                    PublisherRole::Container => "container",
                    PublisherRole::Publisher => "publisher",
                };
                differences.push(FieldDiff {
                    field: *kind,
                    current: current.to_owned(),
                    suggested: format!("{suggested} ({role_label})"),
                });
            }
        } else if *kind == FieldKind::Author {
            let new_structured = hit
                .record
                .get("author")
                .filter(|v| v.as_array().is_some_and(|a| !a.is_empty()))
                .and_then(|v| serde_json::to_string(v).ok());
            if new_structured != form.author_structured_json {
                differences.push(FieldDiff {
                    field: *kind,
                    current: current.to_owned(),
                    suggested: format!("{suggested} (structured)"),
                });
            }
        }
    }

    let rec_doi = fields
        .iter()
        .find(|(k, _)| *k == FieldKind::Doi)
        .and_then(|(_, v)| v.as_deref())
        .and_then(query::doi);
    let mut rec_isbns: Vec<String> = hit
        .record
        .get("x-wros-catalogue")
        .and_then(|v| v.get("isbns"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(query::isbn)
        .collect();
    if let Some(primary) = fields
        .iter()
        .find(|(k, _)| *k == FieldKind::Isbn)
        .and_then(|(_, v)| v.as_deref())
        .and_then(query::isbn)
        && !rec_isbns
            .iter()
            .any(|existing| same_isbn(existing, &primary))
    {
        rec_isbns.push(primary);
    }

    let form_doi = query::doi(&form.doi.value);
    let form_isbn = query::isbn(&form.isbn.value);
    let doi_conflict = form_doi.as_deref().is_some_and(|local| {
        rec_doi
            .as_deref()
            .is_some_and(|found| !found.eq_ignore_ascii_case(local))
    });
    let isbn_conflict = form_isbn.as_deref().is_some_and(|local| {
        !rec_isbns.is_empty() && !rec_isbns.iter().any(|found| same_isbn(found, local))
    });
    let (exact_id_match, queried_conflict) = match query_kind {
        LookupQueryKind::Doi(queried) => {
            let form_changed_or_cleared = (submitted_doi.is_some() && form_doi.is_none())
                || form_doi
                    .as_deref()
                    .is_some_and(|local| !local.eq_ignore_ascii_case(queried));
            match rec_doi.as_deref() {
                Some(found) if found.eq_ignore_ascii_case(queried) => {
                    (!form_changed_or_cleared, false)
                }
                Some(_) => (false, true),
                None => (false, false),
            }
        }
        LookupQueryKind::Isbn(queried) => {
            let form_changed_or_cleared = (submitted_isbn.is_some() && form_isbn.is_none())
                || form_isbn
                    .as_deref()
                    .is_some_and(|local| !same_isbn(local, queried));
            if rec_isbns.is_empty() {
                (false, false)
            } else if rec_isbns.iter().any(|found| same_isbn(found, queried)) {
                (!form_changed_or_cleared, false)
            } else {
                (false, true)
            }
        }
        LookupQueryKind::TitleAuthor(_) => (false, false),
    };
    let conflicting_id = queried_conflict || doi_conflict || isbn_conflict;

    CandidateMatch {
        hit: hit.clone(),
        provider,
        differences,
        exact_id_match,
        conflicting_id,
    }
}

fn record_fields(record: &sources::Record) -> [(FieldKind, Option<String>); 8] {
    let source_type = record
        .get("type")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let title = record
        .get("title")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let author = record
        .get("author")
        .and_then(Value::as_array)
        .and_then(|list| {
            let names: Vec<String> = list.iter().filter_map(format_csl_name).collect();
            (!names.is_empty()).then(|| names.join("; "))
        });
    let issued = record
        .get("issued")
        .and_then(|v| v.get("date-parts"))
        .and_then(|v| v.get(0))
        .and_then(|v| v.get(0))
        .and_then(Value::as_i64)
        .map(|y| y.to_string());
    let publisher = record
        .get("container-title")
        .or_else(|| record.get("publisher"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let edition = record
        .get("edition")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let doi = record
        .get("DOI")
        .and_then(Value::as_str)
        .and_then(query::doi);
    let isbn = record
        .get("ISBN")
        .and_then(Value::as_str)
        .and_then(query::isbn);

    [
        (FieldKind::SourceType, source_type),
        (FieldKind::Title, title),
        (FieldKind::Author, author),
        (FieldKind::Issued, issued),
        (FieldKind::Publisher, publisher),
        (FieldKind::Edition, edition),
        (FieldKind::Doi, doi),
        (FieldKind::Isbn, isbn),
    ]
}

fn format_csl_name(value: &Value) -> Option<String> {
    if let Some(literal) = value.get("literal").and_then(Value::as_str) {
        let trimmed = literal.trim();
        return (!trimmed.is_empty()).then(|| trimmed.to_owned());
    }
    let family = value
        .get("family")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let given = value
        .get("given")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    match (family.is_empty(), given.is_empty()) {
        (false, false) => Some(format!("{family}, {given}")),
        (false, true) => Some(family.to_owned()),
        (true, false) => Some(given.to_owned()),
        (true, true) => None,
    }
}

fn merge_pair(info: Option<&str>, xmp: Option<&str>) -> ReviewField {
    let info = info.map(str::trim).filter(|s| !s.is_empty());
    let xmp = xmp.map(str::trim).filter(|s| !s.is_empty());
    match (info, xmp) {
        (Some(i), Some(x)) if same_text(i, x) => {
            ReviewField::with_value(x.to_owned(), FieldSource::PdfInfoAndXmp)
        }
        (Some(i), Some(x)) => {
            let mut field = ReviewField::with_value(x.to_owned(), FieldSource::PdfXmp);
            field
                .alternatives
                .push((FieldSource::PdfInfo, i.to_owned()));
            field
        }
        (None, Some(x)) => ReviewField::with_value(x.to_owned(), FieldSource::PdfXmp),
        (Some(i), None) => ReviewField::with_value(i.to_owned(), FieldSource::PdfInfo),
        (None, None) => ReviewField::blank(),
    }
}

fn same_text(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    norm(a) == norm(b)
}

pub fn filename_title_suggestion(filename: &str) -> Option<String> {
    let stem = Path::new(filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(filename);
    let cleaned: String = stem
        .chars()
        .map(|ch| {
            if matches!(ch, '_' | '-') || ch.is_control() {
                ' '
            } else {
                ch
            }
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    (!collapsed.is_empty()).then_some(collapsed)
}

fn extract_year(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    for start in 0..bytes.len().saturating_sub(3) {
        if bytes[start..start + 4].iter().all(u8::is_ascii_digit) {
            let prev_ok = start == 0 || !bytes[start - 1].is_ascii_digit();
            let next_ok = start + 4 == bytes.len() || !bytes[start + 4].is_ascii_digit();
            if prev_ok && next_ok {
                let candidate = &raw[start..start + 4];
                if let Ok(year) = candidate.parse::<i32>()
                    && (1400..=2100).contains(&year)
                {
                    return Some(candidate.to_owned());
                }
            }
        }
    }
    None
}

fn find_doi_in_texts<'a>(texts: impl IntoIterator<Item = Option<&'a str>>) -> Option<String> {
    texts.into_iter().flatten().find_map(find_doi_in_text)
}

fn find_doi_in_text(text: &str) -> Option<String> {
    if let Some(d) = query::doi(text) {
        return Some(d);
    }
    for token in
        text.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')' | '[' | ']'))
    {
        let token = token.trim_end_matches('.');
        if let Some(d) = query::doi(token) {
            return Some(d);
        }
    }
    None
}

fn find_isbn_in_texts<'a>(texts: impl IntoIterator<Item = Option<&'a str>>) -> Option<String> {
    texts.into_iter().flatten().find_map(find_isbn_in_text)
}

fn find_isbn_in_text(text: &str) -> Option<String> {
    if let Some(i) = query::isbn(text) {
        return Some(i);
    }
    for token in
        text.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')' | '[' | ']'))
    {
        let stripped = token
            .strip_prefix("urn:isbn:")
            .or_else(|| token.strip_prefix("URN:ISBN:"))
            .or_else(|| token.strip_prefix("ISBN:"))
            .or_else(|| token.strip_prefix("isbn:"))
            .unwrap_or(token)
            .trim_end_matches('.');
        if let Some(i) = query::isbn(stripped) {
            return Some(i);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::fetch::FixtureFetch;
    use std::time::Duration;

    fn crossref_single_doi_body(doi: &str, title: &str, publisher: &str, year: i32) -> String {
        json!({
            "message": {
                "DOI": doi,
                "type": "journal-article",
                "title": [title],
                "author": [{"given": "Ada", "family": "Lovelace"}],
                "container-title": ["Notes on the Analytical Engine"],
                "publisher": publisher,
                "issued": {"date-parts": [[year]]}
            }
        })
        .to_string()
    }

    fn openlibrary_isbn_body(title: &str, isbn: &str, publisher: &str, date: &str) -> String {
        json!({
            format!("ISBN:{isbn}"): {
                "title": title,
                "publishers": [{"name": publisher}],
                "publish_date": date,
                "works": [{"key": "/works/OL1W"}],
                "authors": [{"name": "Octavia E. Butler", "key": "/authors/OL1A"}]
            }
        })
        .to_string()
    }

    fn openlibrary_search_body(docs: Vec<Value>) -> String {
        json!({ "docs": docs }).to_string()
    }

    fn tick_until_done(
        lookup: &mut ReviewLookup,
        form: &mut ReviewForm,
        sha: &str,
        timeout: Duration,
    ) {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            let _ = lookup.tick(form, sha, Instant::now());
            if matches!(
                lookup.status(),
                SearchStatus::Done | SearchStatus::Offline | SearchStatus::Error(_)
            ) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn missing_and_contradictory_info_and_xmp_show_provenance_and_swap() {
        let empty = ReviewForm::from_local("1979_Kindred_Scan.pdf", MediaKind::Pdf, None);
        assert_eq!(empty.field(FieldKind::Title).value, "1979 Kindred Scan");
        assert_eq!(empty.field(FieldKind::Title).source, FieldSource::Filename);
        assert!(empty.field(FieldKind::Author).value.is_empty());

        let meta = ExtractedMetadata {
            info: ExtractedInfo {
                title: Some("Info Title".into()),
                author: Some("O. E. Butler".into()),
                creation_date: Some("D:20240501120000Z".into()),
                ..Default::default()
            },
            xmp: ExtractedXmp {
                title: Some("XMP Title".into()),
                creators: vec!["Octavia Butler".into()],
                publisher: Some("Beacon Press".into()),
                date: Some("1979".into()),
                create_date: Some("2024-05-01T12:00:00Z".into()),
                doi: Some("10.1234/kindred".into()),
                isbn: Some("9780807083697".into()),
                ..Default::default()
            },
            image_only: false,
        };
        let mut form = ReviewForm::from_local("scan.pdf", MediaKind::Pdf, Some(&meta));
        assert_eq!(form.field(FieldKind::Title).value, "XMP Title");
        assert_eq!(form.field(FieldKind::Title).source, FieldSource::PdfXmp);
        assert!(form.field(FieldKind::Title).has_disagreement());
        assert_eq!(
            form.field(FieldKind::Title).alternatives,
            vec![(FieldSource::PdfInfo, "Info Title".to_owned())]
        );
        assert!(form.cycle_alternative(FieldKind::Title));
        assert_eq!(form.field(FieldKind::Title).value, "Info Title");
        assert_eq!(form.field(FieldKind::Title).source, FieldSource::PdfInfo);
        assert_eq!(
            form.field(FieldKind::Title).alternatives,
            vec![(FieldSource::PdfXmp, "XMP Title".to_owned())]
        );
        assert_eq!(form.field(FieldKind::Issued).value, "1979");
        assert_eq!(form.file_date.as_deref(), Some("2024-05-01T12:00:00Z"));
    }

    #[test]
    fn pdf_creation_date_never_populates_publication_date() {
        let meta = ExtractedMetadata {
            info: ExtractedInfo {
                title: Some("Draft".into()),
                creation_date: Some("D:20250115100000Z".into()),
                ..Default::default()
            },
            xmp: ExtractedXmp {
                create_date: Some("2025-01-15T10:00:00Z".into()),
                ..Default::default()
            },
            image_only: false,
        };
        let form = ReviewForm::from_local("draft.pdf", MediaKind::Pdf, Some(&meta));
        assert!(form.field(FieldKind::Issued).value.is_empty());
        assert_eq!(form.file_date.as_deref(), Some("2025-01-15T10:00:00Z"));
    }

    #[test]
    fn staging_validates_type_magic_bytes_symlinks_and_preserves_extension() {
        // Media staging tests share one Commonplace staging lock; take turns.
        let _serial = crate::pdf_reader::PDF_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("library");
        let cancel = AtomicBool::new(false);

        let txt = tmp.path().join("notes.txt");
        fs::write(&txt, "hello").unwrap();
        assert!(stage_local_media(&lib, &txt, &cancel).is_err());

        let fake = tmp.path().join("fake.pdf");
        fs::write(&fake, "not actually a pdf").unwrap();
        let err = stage_local_media(&lib, &fake, &cancel).unwrap_err();
        assert!(err.contains("PDF"), "unexpected err: {err}");

        let empty = tmp.path().join("empty.mp3");
        fs::write(&empty, b"").unwrap();
        assert!(stage_local_media(&lib, &empty, &cancel).is_err());

        let real_audio = tmp.path().join("lecture.mp3");
        fs::write(&real_audio, b"ID3fakeaudiobytes").unwrap();
        let link = tmp.path().join("link.mp3");
        std::os::unix::fs::symlink(&real_audio, &link).unwrap();
        assert!(stage_local_media(&lib, &link, &cancel).is_err());

        let staged = stage_local_media(&lib, &real_audio, &cancel).unwrap();
        assert_eq!(staged.media.kind, MediaKind::Audio);
        assert_eq!(staged.media.name, "lecture.mp3");
        assert_eq!(
            Path::new(&staged.staged.as_ref().unwrap().media().name)
                .extension()
                .and_then(|e| e.to_str()),
            Some("mp3")
        );
    }

    #[test]
    fn fixture_fetch_proves_opt_in_and_allowed_request_fields_only() {
        let fetch = Arc::new(FixtureFetch::new().reply(
            "https://api.crossref.org/works/10.1000%2Fxyz",
            200,
            &crossref_single_doi_body("10.1000/xyz", "Analytical Engine", "Taylor & Francis", 1843),
        ));
        let meta = ExtractedMetadata {
            info: ExtractedInfo {
                title: Some("Local Title".into()),
                ..Default::default()
            },
            xmp: ExtractedXmp {
                doi: Some("10.1000/xyz".into()),
                ..Default::default()
            },
            image_only: false,
        };
        let mut form =
            ReviewForm::from_local("/secret/path/my_file.pdf", MediaKind::Pdf, Some(&meta));
        let sha = "deadbeefcafebabe";
        let mut lookup = ReviewLookup::new(fetch.clone(), true, sha.into());

        let _ = lookup.tick(&mut form, sha, Instant::now());
        assert!(fetch.requests().is_empty());

        let plan = LookupPlan::from_form(&form);
        assert_eq!(plan.providers, "Crossref");
        assert!(matches!(
            plan.kind,
            LookupQueryKind::Doi(_) | LookupQueryKind::Isbn(_)
        ));
        lookup.start(plan, Instant::now()).unwrap();
        tick_until_done(&mut lookup, &mut form, sha, Duration::from_secs(60));

        let reqs = fetch.requests();
        assert_eq!(reqs.len(), 1);
        assert!(reqs[0].contains("10.1000"));
        assert!(!reqs[0].contains("secret"));
        assert!(!reqs[0].contains("my_file"));
        assert!(!reqs[0].contains("deadbeef"));

        assert_eq!(form.field(FieldKind::Title).value, "Local Title");
        assert_eq!(form.field(FieldKind::Title).source, FieldSource::PdfInfo);
        assert_eq!(
            form.field(FieldKind::Publisher).value,
            "Notes on the Analytical Engine"
        );
        assert_eq!(
            form.field(FieldKind::Publisher).source,
            FieldSource::Catalogue("Crossref")
        );
        assert_eq!(form.field(FieldKind::Issued).value, "1843");
    }

    #[test]
    fn exact_isbn_lookup_targets_open_library_and_prefills_blanks() {
        let fetch = Arc::new(
            FixtureFetch::new()
                .reply(
                    "https://openlibrary.org/api/books?bibkeys=ISBN%3A9780807083697",
                    200,
                    &openlibrary_isbn_body("Kindred", "9780807083697", "Beacon Press", "1979"),
                )
                .reply(
                    "https://openlibrary.org/authors/OL1A.json",
                    200,
                    r#"{"name":"Octavia E. Butler"}"#,
                ),
        );
        let mut form = ReviewForm::from_local("scan.pdf", MediaKind::Pdf, None);
        form.edit_field(FieldKind::Isbn, "9780807083697").unwrap();
        let plan = LookupPlan::from_form(&form);
        assert_eq!(plan.providers, "Open Library");
        assert!(matches!(
            plan.kind,
            LookupQueryKind::Doi(_) | LookupQueryKind::Isbn(_)
        ));

        let sha = "abc123";
        let mut lookup = ReviewLookup::new(fetch.clone(), true, sha.into());
        lookup.start(plan, Instant::now()).unwrap();
        tick_until_done(&mut lookup, &mut form, sha, Duration::from_secs(60));

        assert_eq!(form.field(FieldKind::Publisher).value, "Beacon Press");
        assert_eq!(
            form.field(FieldKind::Publisher).source,
            FieldSource::Catalogue("Open Library")
        );
        assert_eq!(form.field(FieldKind::Author).value, "Octavia E. Butler");
        assert_eq!(form.field(FieldKind::Isbn).source, FieldSource::Edited);
    }

    #[test]
    fn competing_matches_and_title_only_searches_never_auto_prefill() {
        let fetch = Arc::new(FixtureFetch::new().reply(
            "https://openlibrary.org/search.json",
            200,
            &openlibrary_search_body(vec![
                json!({"title": "Kindred", "author_name": ["Octavia Butler"], "first_publish_year": 1979, "key": "/works/OL1W", "edition_count": 12}),
                json!({"title": "Kindred Spirits", "author_name": ["Other Author"], "first_publish_year": 2001, "key": "/works/OL2W", "edition_count": 2}),
            ]),
        ));
        let mut form = ReviewForm::from_local("Kindred.pdf", MediaKind::Pdf, None);
        let plan = LookupPlan::from_form(&form);
        assert!(!matches!(
            plan.kind,
            LookupQueryKind::Doi(_) | LookupQueryKind::Isbn(_)
        ));
        let sha = "abc123";
        let mut lookup = ReviewLookup::new(fetch, true, sha.into());
        lookup.start(plan, Instant::now()).unwrap();
        tick_until_done(&mut lookup, &mut form, sha, Duration::from_secs(60));

        assert!(form.field(FieldKind::Author).value.is_empty());
        assert!(form.field(FieldKind::Issued).value.is_empty());
        assert_eq!(lookup.candidates().len(), 2);
    }

    #[test]
    fn offline_makes_zero_requests_and_delayed_replies_preserve_in_flight_edits() {
        let offline_fetch = Arc::new(FixtureFetch::new());
        let mut form = ReviewForm::from_local("Kindred.pdf", MediaKind::Pdf, None);
        let sha = "abc";
        let mut offline_lookup = ReviewLookup::new(offline_fetch.clone(), false, sha.into());
        let plan = LookupPlan::from_input("10.1000/xyz").unwrap();
        assert!(offline_lookup.start(plan, Instant::now()).is_err());
        assert!(offline_fetch.requests().is_empty());

        let slow_fetch = Arc::new(
            FixtureFetch::new()
                .reply(
                    "https://api.crossref.org/works/10.1000%2Fxyz",
                    200,
                    &crossref_single_doi_body("10.1000/xyz", "Remote Title", "Remote Press", 1843),
                )
                .slow(
                    "https://api.crossref.org/works/10.1000%2Fxyz",
                    Duration::from_millis(120),
                ),
        );
        let mut lookup = ReviewLookup::new(slow_fetch, true, sha.into());
        let plan = LookupPlan::from_input("10.1000/xyz").unwrap();
        lookup.start(plan, Instant::now()).unwrap();

        form.edit_field(FieldKind::Publisher, "My Custom Press")
            .unwrap();
        form.edit_field(FieldKind::Issued, "1844").unwrap();

        tick_until_done(&mut lookup, &mut form, sha, Duration::from_secs(60));
        assert_eq!(form.field(FieldKind::Publisher).value, "My Custom Press");
        assert_eq!(form.field(FieldKind::Publisher).source, FieldSource::Edited);
        assert_eq!(form.field(FieldKind::Issued).value, "1844");
        assert_eq!(form.field(FieldKind::Issued).source, FieldSource::Edited);
        assert_eq!(form.field(FieldKind::Title).value, "Kindred");
        assert_eq!(form.field(FieldKind::Author).value, "Lovelace, Ada");
    }

    #[test]
    fn closing_or_changing_attachment_discards_in_flight_replies() {
        let slow_fetch = Arc::new(
            FixtureFetch::new()
                .reply(
                    "https://api.crossref.org/works/10.1000%2Fxyz",
                    200,
                    &crossref_single_doi_body("10.1000/xyz", "Stale Title", "Stale Press", 1900),
                )
                .slow(
                    "https://api.crossref.org/works/10.1000%2Fxyz",
                    Duration::from_millis(80),
                ),
        );
        let mut form = ReviewForm::from_local("file_a.pdf", MediaKind::Pdf, None);
        let mut lookup = ReviewLookup::new(slow_fetch.clone(), true, "sha_a".into());
        lookup
            .start(
                LookupPlan::from_input("10.1000/xyz").unwrap(),
                Instant::now(),
            )
            .unwrap();
        lookup.set_attachment("sha_b".into());
        std::thread::sleep(Duration::from_millis(120));
        let _ = lookup.tick(&mut form, "sha_b", Instant::now());
        assert!(form.field(FieldKind::Publisher).value.is_empty());

        let mut lookup2 = ReviewLookup::new(slow_fetch, true, "sha_b".into());
        lookup2
            .start(
                LookupPlan::from_input("10.1000/xyz").unwrap(),
                Instant::now(),
            )
            .unwrap();
        lookup2.close();
        std::thread::sleep(Duration::from_millis(120));
        let _ = lookup2.tick(&mut form, "sha_b", Instant::now());
        assert!(form.field(FieldKind::Publisher).value.is_empty());
    }

    #[test]
    fn apply_ready_cancels_in_flight_resolve_and_keeps_typed_fields() {
        let mut form = ReviewForm::from_local("paper.pdf", MediaKind::Pdf, None);
        form.edit_field(FieldKind::Publisher, "Typed Press")
            .unwrap();
        let mut lookup = ReviewLookup::new(Arc::new(FixtureFetch::new()), true, "sha_a".into());

        let (tx, rx) = std::sync::mpsc::channel();
        lookup.begin_resolve("Open Library", rx);
        assert!(lookup.is_resolving());

        let crossref: sources::Record = serde_json::json!({
            "type": "book",
            "title": "Crossref Latest Title",
            "author": [{"family": "Lovelace", "given": "Ada"}],
            "issued": {"date-parts": [[2024]]},
            "publisher": "Crossref Press",
            "DOI": "10.1000/latest",
        })
        .as_object()
        .unwrap()
        .clone();
        lookup.apply_ready(&mut form, &crossref, "Crossref");
        assert!(!lookup.is_resolving());

        let stale: sources::Record = serde_json::json!({
            "type": "book",
            "title": "Open Library Stale Title",
            "author": [{"family": "Stale", "given": "Author"}],
            "issued": {"date-parts": [[1999]]},
            "publisher": "Stale Press",
            "ISBN": "9780140449136",
        })
        .as_object()
        .unwrap()
        .clone();
        let _ = tx.send(stale);
        let _ = lookup.tick(&mut form, "sha_a", Instant::now());

        assert_eq!(form.field(FieldKind::Title).value, "Crossref Latest Title");
        assert_eq!(form.field(FieldKind::Author).value, "Lovelace, Ada");
        assert_eq!(form.field(FieldKind::Publisher).value, "Typed Press");
        assert_eq!(form.field(FieldKind::Publisher).source, FieldSource::Edited);
        assert!(form.field(FieldKind::Isbn).value.is_empty());
    }

    #[test]
    fn rc36_cr249_043_auto_prefill_does_not_replace_preset_source_type() {
        let mut form = ReviewForm::from_local("chapter.pdf", MediaKind::Pdf, None);
        assert_eq!(form.field(FieldKind::SourceType).value, "book");
        assert_eq!(
            form.field(FieldKind::SourceType).source,
            FieldSource::Default
        );

        let record: sources::Record = json!({
            "type": "article-journal",
            "title": "Some Article",
            "DOI": "10.1000/abc",
        })
        .as_object()
        .unwrap()
        .clone();

        // Automatic prefill (overwrite_untyped = false) must keep nonblank Type as "book".
        apply_record(&mut form, &record, "Crossref", false);
        assert_eq!(form.field(FieldKind::SourceType).value, "book");
        assert_eq!(
            form.field(FieldKind::SourceType).source,
            FieldSource::Default
        );

        // Explicit choice (overwrite_untyped = true) may update it.
        apply_record(&mut form, &record, "Crossref", true);
        assert_eq!(form.field(FieldKind::SourceType).value, "article-journal");
    }

    #[test]
    fn rc36_cr249_044_cycling_publisher_alternative_preserves_container_title_role() {
        let meta = ExtractedMetadata {
            xmp: ExtractedXmp {
                title: Some("Paper".into()),
                container: Some("Journal A".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut form = ReviewForm::from_local("paper.pdf", MediaKind::Pdf, Some(&meta));
        let record: sources::Record = json!({
            "type": "article-journal",
            "title": "Paper",
            "container-title": "Journal B",
        })
        .as_object()
        .unwrap()
        .clone();
        apply_record(&mut form, &record, "Crossref", true);
        assert_eq!(form.field(FieldKind::Publisher).value, "Journal B");

        // Pressing Tab restores Journal A; saving must still write it as container-title.
        assert!(form.cycle_alternative(FieldKind::Publisher));
        assert_eq!(form.field(FieldKind::Publisher).value, "Journal A");
        let edition = form.to_edition(0).expect("valid edition");
        assert_eq!(
            edition
                .bibliography
                .get("container-title")
                .and_then(Value::as_str),
            Some("Journal A")
        );
        assert!(edition.bibliography.get("publisher").is_none());
    }

    #[test]
    fn rc36_cr249_061_matching_doi_with_conflicting_isbn_requires_choice() {
        let mut form = ReviewForm::from_local("book.pdf", MediaKind::Pdf, None);
        form.edit_field(FieldKind::Doi, "10.1000/book").unwrap();
        form.edit_field(FieldKind::Isbn, "9780807083697").unwrap();

        let body = json!({
            "message": {
                "DOI": "10.1000/book",
                "ISBN": ["9780140328721"],
                "type": "book",
                "title": ["Different Edition"],
                "publisher": "Other Press",
                "issued": {"date-parts": [[1995]]}
            }
        })
        .to_string();
        let fetch = Arc::new(FixtureFetch::new().reply(
            "https://api.crossref.org/works/10.1000%2Fbook",
            200,
            &body,
        ));
        let mut lookup = ReviewLookup::new(fetch, true, "sha".into());
        let plan = LookupPlan::from_form(&form);
        lookup.start(plan, Instant::now()).unwrap();
        tick_until_done(&mut lookup, &mut form, "sha", Duration::from_secs(60));

        assert_eq!(lookup.candidates().len(), 1);
        assert!(lookup.candidates()[0].conflicting_id);
        assert!(form.field(FieldKind::Publisher).value.is_empty());
        assert!(form.field(FieldKind::Issued).value.is_empty());
    }

    #[test]
    fn rc36_cr249_060_changing_or_clearing_doi_in_flight_prevents_auto_prefill() {
        let slow_fetch = Arc::new(
            FixtureFetch::new()
                .reply(
                    "https://api.crossref.org/works/10.1000%2Ffirst",
                    200,
                    &crossref_single_doi_body("10.1000/first", "First Paper", "First Press", 1990),
                )
                .slow(
                    "https://api.crossref.org/works/10.1000%2Ffirst",
                    Duration::from_millis(80),
                ),
        );

        // Case 1: writer changes DOI A -> DOI B while lookup A is in flight.
        let mut form = ReviewForm::from_local("paper.pdf", MediaKind::Pdf, None);
        form.edit_field(FieldKind::Doi, "10.1000/first").unwrap();
        let mut lookup = ReviewLookup::new(slow_fetch.clone(), true, "sha".into());
        lookup
            .start(LookupPlan::from_form(&form), Instant::now())
            .unwrap();
        form.edit_field(FieldKind::Doi, "10.1000/second").unwrap();
        tick_until_done(&mut lookup, &mut form, "sha", Duration::from_secs(60));
        assert_eq!(lookup.candidates().len(), 1);
        assert!(!lookup.candidates()[0].exact_id_match);
        assert!(form.field(FieldKind::Author).value.is_empty());

        // Case 2: writer clears DOI A while lookup A is in flight.
        let mut form2 = ReviewForm::from_local("paper.pdf", MediaKind::Pdf, None);
        form2.edit_field(FieldKind::Doi, "10.1000/first").unwrap();
        let mut lookup2 = ReviewLookup::new(slow_fetch, true, "sha".into());
        lookup2
            .start(LookupPlan::from_form(&form2), Instant::now())
            .unwrap();
        form2.edit_field(FieldKind::Doi, "").unwrap();
        tick_until_done(&mut lookup2, &mut form2, "sha", Duration::from_secs(60));
        assert_eq!(lookup2.candidates().len(), 1);
        assert!(!lookup2.candidates()[0].exact_id_match);
        assert!(form2.field(FieldKind::Author).value.is_empty());
    }

    #[test]
    fn rc36_cr249_062_catalogue_family_only_author_is_preserved_when_unchanged() {
        let mut form = ReviewForm::from_local("dialogues.pdf", MediaKind::Pdf, None);
        let record: sources::Record = json!({
            "type": "article-journal",
            "title": "On Forms",
            "author": [{"family": "Plato"}],
            "DOI": "10.1000/plato",
        })
        .as_object()
        .unwrap()
        .clone();

        apply_record(&mut form, &record, "Crossref", true);
        assert_eq!(form.field(FieldKind::Author).value, "Plato");
        let edition = form.to_edition(1).unwrap();
        assert_eq!(
            edition.bibliography.get("author"),
            Some(&json!([{"family": "Plato"}]))
        );

        // Once the writer edits Author, to_edition uses the edited text instead.
        form.edit_field(FieldKind::Author, "Aristotle").unwrap();
        let edited = form.to_edition(2).unwrap();
        assert_eq!(
            edited.bibliography.get("author"),
            Some(&json!([{"literal": "Aristotle"}]))
        );
    }

    #[test]
    fn rc36_cr249_059_rejects_text_file_renamed_to_mp3() {
        // Media staging tests share one Commonplace staging lock; take turns.
        let _serial = crate::pdf_reader::PDF_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("library");
        let cancel = AtomicBool::new(false);

        let fake_mp3 = tmp.path().join("notes.mp3");
        fs::write(&fake_mp3, b"plain text pretending to be audio").unwrap();
        let err = stage_local_media(&lib, &fake_mp3, &cancel).unwrap_err();
        assert!(
            err.to_lowercase().contains("audio"),
            "unexpected err: {err}"
        );

        let fake_wav = tmp.path().join("notes.wav");
        fs::write(&fake_wav, b"RIFF\x00\x00\x00\x00AVI ").unwrap();
        assert!(stage_local_media(&lib, &fake_wav, &cancel).is_err());

        let valid_wav = tmp.path().join("clip.wav");
        fs::write(&valid_wav, b"RIFF\x24\x00\x00\x00WAVEfmt ").unwrap();
        let staged = stage_local_media(&lib, &valid_wav, &cancel).unwrap();
        assert_eq!(staged.status, FileStatus::Audio);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rc36_cr249_042_helper_timeout_and_exit_are_metadata_unavailable_not_damaged() {
        use crate::pdf_reader::{Error, Failure};

        let (timed_out, _) = status_for_open_error(Error::TimedOut).unwrap();
        assert!(matches!(
            timed_out,
            FileStatus::MetadataUnavailable {
                unverified_open: true,
                ..
            }
        ));
        assert!(timed_out.requires_keep_confirmation());

        let (exited, _) = status_for_open_error(Error::Exited).unwrap();
        assert!(matches!(
            exited,
            FileStatus::MetadataUnavailable {
                unverified_open: true,
                ..
            }
        ));
        assert!(exited.requires_keep_confirmation());

        let (invalid, _) = status_for_open_error(Error::Pdf(Failure::InvalidFile)).unwrap();
        assert!(matches!(invalid, FileStatus::Damaged(_)));
        assert!(invalid.requires_keep_confirmation());
    }

    #[test]
    fn rc36_cr249_016_background_image_only_scan_updates_or_cancels_cleanly() {
        // 1. First 3 pages image-only, 5th page (index 4) has text -> flips to readable.
        let (status, handle) = spawn_image_only_scan(3, 6, |page, _watch| {
            if page == 4 {
                PageTextProbe::FoundText
            } else {
                PageTextProbe::NoText
            }
        });
        if let Some(handle) = handle {
            handle.join().unwrap();
        }
        assert_eq!(status.summary(), "PDF ready · 6 pages");

        // 2. All-image PDF -> stays labelled image-only after scanning all remaining pages.
        let (status, handle) = spawn_image_only_scan(3, 6, |_page, _watch| PageTextProbe::NoText);
        if let Some(handle) = handle {
            handle.join().unwrap();
        }
        assert_eq!(
            status.summary(),
            "Image-only PDF · 6 pages · no selectable text"
        );

        // 3. Cancel stops the background check with no label change after cancel.
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (status, handle) = spawn_image_only_scan(3, 6, move |page, _watch| {
            if page == 3 {
                let _ = started_tx.send(());
                let _ = release_rx.recv();
                return PageTextProbe::FoundText;
            }
            PageTextProbe::FoundText
        });
        let _ = started_rx.recv();
        let FileStatus::CheckingImageOnly { ref watch, .. } = status else {
            panic!("expected CheckingImageOnly");
        };
        watch.cancel();
        let _ = release_tx.send(());
        if let Some(handle) = handle {
            handle.join().unwrap();
        }
        assert_eq!(
            status.summary(),
            "Image-only so far · 6 pages · checking the rest…"
        );
    }

    #[test]
    fn rc36_r151c_image_only_label_distinguishes_checking_finished_and_incomplete() {
        // 1. While the background scan is still running, say checking the rest.
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (status, handle) = spawn_image_only_scan(3, 6, move |page, _watch| {
            if page == 3 {
                let _ = started_tx.send(());
                let _ = release_rx.recv();
            }
            PageTextProbe::NoText
        });
        let _ = started_rx.recv();
        assert_eq!(
            status.summary(),
            "Image-only so far · 6 pages · checking the rest…"
        );
        // 2. Once all remaining pages finish with no text, show the final image-only label.
        let _ = release_tx.send(());
        handle.expect("thread").join().unwrap();
        assert_eq!(
            status.summary(),
            "Image-only PDF · 6 pages · no selectable text"
        );
        // 3. When the scan stops early, keep the text check did not finish label.
        let (status, handle) = spawn_image_only_scan(3, 6, |page, _watch| {
            if page == 4 {
                PageTextProbe::SessionLost
            } else {
                PageTextProbe::NoText
            }
        });
        handle.expect("thread").join().unwrap();
        assert_eq!(
            status.summary(),
            "PDF · 6 pages · text check did not finish"
        );
    }

    #[test]
    fn rc36_cr256_4952765869_incomplete_background_scan_does_not_claim_no_selectable_text() {
        // 1. Session loss on page 4 stops scan and reports incomplete rather than image-only.
        let (status, handle) = spawn_image_only_scan(3, 6, |page, _watch| {
            if page == 4 {
                PageTextProbe::SessionLost
            } else {
                PageTextProbe::NoText
            }
        });
        handle.expect("thread").join().unwrap();
        assert_eq!(
            status.summary(),
            "PDF · 6 pages · text check did not finish"
        );

        // 2. Local page error on page 4 continues to page 5 and flips to PDF ready if text is found.
        let (status, handle) = spawn_image_only_scan(3, 6, |page, _watch| match page {
            4 => PageTextProbe::PageError,
            5 => PageTextProbe::FoundText,
            _ => PageTextProbe::NoText,
        });
        handle.expect("thread").join().unwrap();
        assert_eq!(status.summary(), "PDF ready · 6 pages");

        // 3. Local page error with no text found on other pages reports incomplete, not no selectable text.
        let (status, handle) = spawn_image_only_scan(3, 6, |page, _watch| {
            if page == 4 {
                PageTextProbe::PageError
            } else {
                PageTextProbe::NoText
            }
        });
        handle.expect("thread").join().unwrap();
        assert_eq!(
            status.summary(),
            "PDF · 6 pages · text check did not finish"
        );
    }

    #[test]
    fn rc36_cr256_4952765883_explicit_apply_updates_author_structure_and_publisher_role_when_text_matches()
     {
        let mut meta = ExtractedMetadata::default();
        meta.info.title = Some("Republic".into());
        meta.info.author = Some("Plato".into());
        meta.xmp.publisher = Some("Classical Quarterly".into());
        let mut form = ReviewForm::from_local("sample.pdf", MediaKind::Pdf, Some(&meta));
        assert_eq!(form.field(FieldKind::Author).value, "Plato");
        assert_eq!(
            form.field(FieldKind::Publisher).value,
            "Classical Quarterly"
        );
        assert_eq!(form.publisher_role, PublisherRole::Publisher);

        let record = json!({
            "title": "Republic",
            "author": [{"family": "Plato"}],
            "container-title": "Classical Quarterly",
        })
        .as_object()
        .unwrap()
        .clone();

        // Auto-prefill (overwrite_untyped = false) leaves nonblank fields alone.
        assert_eq!(apply_record(&mut form, &record, "Crossref", false), 0);
        assert_eq!(form.publisher_role, PublisherRole::Publisher);
        assert!(form.author_structured_json.is_none());

        // Explicit apply updates structured author and publisher role even though text matches.
        assert_eq!(apply_record(&mut form, &record, "Crossref", true), 2);
        assert_eq!(form.publisher_role, PublisherRole::Container);
        let edition = form.to_edition(1).unwrap();
        assert_eq!(
            edition.bibliography.get("author"),
            Some(&json!([{"family": "Plato"}]))
        );
        assert_eq!(
            edition.bibliography.get("container-title"),
            Some(&json!("Classical Quarterly"))
        );
        assert!(edition.bibliography.get("publisher").is_none());
        assert_eq!(form.field(FieldKind::Author).alternatives.len(), 1);
        assert_eq!(form.field(FieldKind::Publisher).alternatives.len(), 1);
    }

    #[test]
    fn rc36_cr256_4952765898_equivalent_isbn10_and_isbn13_match_without_conflict() {
        let mut meta = ExtractedMetadata::default();
        meta.xmp.doi = Some("10.1000/test".into());
        meta.xmp.isbn = Some("0807083690".into());
        let form = ReviewForm::from_local("sample.pdf", MediaKind::Pdf, Some(&meta));
        let hit = Hit {
            record: json!({
                "title": "Sample Title",
                "DOI": "10.1000/test",
                "ISBN": "9780807083697",
            })
            .as_object()
            .unwrap()
            .clone(),
            work: None,
            editions: None,
            authors: Vec::new(),
        };

        // DOI lookup with local ISBN-10 and remote ISBN-13 must NOT conflict.
        let doi_eval =
            evaluate_candidate(&hit, &form, &LookupQueryKind::Doi("10.1000/test".into()));
        assert!(!doi_eval.conflicting_id);
        assert!(doi_eval.exact_id_match);

        // ISBN-10 lookup returning equivalent ISBN-13 is an exact match without conflict.
        let isbn_eval =
            evaluate_candidate(&hit, &form, &LookupQueryKind::Isbn("0807083690".into()));
        assert!(!isbn_eval.conflicting_id);
        assert!(isbn_eval.exact_id_match);

        // A genuinely different ISBN still conflicts.
        let other_hit = Hit {
            record: json!({
                "title": "Other Book",
                "DOI": "10.1000/test",
                "ISBN": "9780140449136",
            })
            .as_object()
            .unwrap()
            .clone(),
            work: None,
            editions: None,
            authors: Vec::new(),
        };
        let conflict_eval = evaluate_candidate(
            &other_hit,
            &form,
            &LookupQueryKind::Doi("10.1000/test".into()),
        );
        assert!(conflict_eval.conflicting_id);
    }

    #[test]
    fn rc36_cr256_arch_1_skips_identifiers_from_shortened_metadata_fields() {
        let mut meta = ExtractedMetadata::default();
        meta.info.title = Some("Paper".into());
        meta.info.subject = Some("See 10.1000/clipped-sub".into());
        meta.info.subject_shortened = true;
        meta.info.keywords = Some("doi:10.1000/clipped-kw ISBN 978-0-14-312774-1".into());
        meta.info.keywords_shortened = true;
        meta.xmp.doi = Some("10.1000/clipped-doi".into());
        meta.xmp.doi_shortened = true;
        meta.xmp.isbn = Some("9780143127741".into());
        meta.xmp.isbn_shortened = true;
        meta.xmp.identifiers = vec!["10.1000/clipped-id".into(), "ISBN 978-0-14-312774-1".into()];
        meta.xmp.identifiers_shortened = true;

        let form = ReviewForm::from_local("paper.pdf", MediaKind::Pdf, Some(&meta));
        assert!(form.doi.is_blank(), "clipped DOI must not populate form");
        assert!(form.isbn.is_blank(), "clipped ISBN must not populate form");

        // An unshortened field in the same compacted reply still supplies its identifier.
        meta.xmp.doi = Some("10.1000/intact".into());
        meta.xmp.doi_shortened = false;
        let form = ReviewForm::from_local("paper.pdf", MediaKind::Pdf, Some(&meta));
        assert_eq!(form.doi.value, "10.1000/intact");
        assert!(form.isbn.is_blank());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn nrev_141_004_overlong_xmp_identifier_does_not_populate_clipped_doi_in_review_form() {
        use crate::pdf_reader::{Error, Failure, Reply, Request, Session};
        use std::fmt::Write as _;

        let _serial = crate::pdf_reader::PDF_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        // Build a minimal valid 1-page PDF with an XMP stream containing an overlong
        // dc:identifier (4084 'x' + " 10.1000/abc-rest") and a separate intact DOI.
        let build_pdf = |xmp: &str| -> Vec<u8> {
            let objects: Vec<String> = vec![
                "<< /Type /Catalog /Pages 2 0 R /Metadata 4 0 R >>".into(),
                "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".into(),
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>".into(),
                format!(
                    "<< /Type /Metadata /Subtype /XML /Length {} >>\nstream\n{xmp}\nendstream",
                    xmp.len()
                ),
            ];
            let mut pdf = String::from("%PDF-1.4\n");
            let mut offsets = vec![0usize];
            for (idx, body) in objects.iter().enumerate() {
                offsets.push(pdf.len());
                let _ = writeln!(pdf, "{} 0 obj\n{body}\nendobj", idx + 1);
            }
            let xref_pos = pdf.len();
            let _ = writeln!(pdf, "xref\n0 {}", objects.len() + 1);
            pdf.push_str("0000000000 65535 f \n");
            for off in &offsets[1..] {
                let _ = writeln!(pdf, "{off:010} 00000 n ");
            }
            let _ = write!(
                pdf,
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
                objects.len() + 1
            );
            pdf.into_bytes()
        };

        let pad = "x".repeat(4084);
        let dir = tempfile::tempdir().unwrap();

        // Case 1: Only the overlong dc:identifier -> no clipped DOI may appear.
        let xmp_clipped_only = format!(
            "<x:xmpmeta><rdf:RDF><dc:identifier><rdf:Bag><rdf:li>{pad} 10.1000/abc-rest</rdf:li></rdf:Bag></dc:identifier></rdf:RDF></x:xmpmeta>"
        );
        let path1 = dir.path().join("clipped-only.pdf");
        std::fs::write(&path1, build_pdf(&xmp_clipped_only)).unwrap();
        let file1 = File::open(&path1).unwrap();
        let mut session1 = match Session::open(&file1, || false) {
            Ok(session) => session,
            Err(Error::Unavailable | Error::Pdf(Failure::Unavailable)) => return,
            Err(err) => panic!("unexpected PDF helper open error on first fixture: {err:?}"),
        };
        let Reply::Metadata(meta1) = session1.request(Request::Metadata, || false).unwrap() else {
            panic!("expected metadata reply");
        };
        drop(session1);
        let extracted1 = ExtractedMetadata::from(*meta1);
        let form1 = ReviewForm::from_local("paper.pdf", MediaKind::Pdf, Some(&extracted1));
        assert!(
            form1.doi.is_blank(),
            "clipped DOI must not appear in ReviewForm, got {:?}",
            form1.doi.value
        );

        // Case 2: Overlong dc:identifier plus a separate intact DOI -> intact DOI works.
        let xmp_with_intact = format!(
            "<x:xmpmeta><rdf:RDF><dc:identifier><rdf:Bag><rdf:li>{pad} 10.1000/abc-rest</rdf:li><rdf:li>10.1000/intact</rdf:li></rdf:Bag></dc:identifier></rdf:RDF></x:xmpmeta>"
        );
        let path2 = dir.path().join("with-intact.pdf");
        std::fs::write(&path2, build_pdf(&xmp_with_intact)).unwrap();
        let file2 = File::open(&path2).unwrap();
        let mut session2 = Session::open(&file2, || false).unwrap();
        let Reply::Metadata(meta2) = session2.request(Request::Metadata, || false).unwrap() else {
            panic!("expected metadata reply");
        };
        drop(session2);
        let extracted2 = ExtractedMetadata::from(*meta2);
        let form2 = ReviewForm::from_local("paper.pdf", MediaKind::Pdf, Some(&extracted2));
        assert_eq!(form2.doi.value, "10.1000/intact");
    }

    #[test]
    fn nrev_141_006_spawn_failure_reports_unfinished_check_not_image_only() {
        let (status, handle) = spawn_image_only_scan_with(
            3,
            6,
            |_page, _watch| PageTextProbe::NoText,
            |_task| Err(std::io::Error::other("simulated thread launch failure")),
        );
        assert!(handle.is_none());
        assert_eq!(
            status.summary(),
            "PDF · 6 pages · text check did not finish"
        );
    }

    #[test]
    fn nrev_141_009_repeating_same_isbn_lookup_keeps_selectable_candidate_without_refetch() {
        let isbn = "9780807083697";
        let expected_url = crate::catalogue::openlibrary::isbn_url(isbn);
        let fetch = Arc::new(FixtureFetch::new().reply(
            &expected_url,
            200,
            &openlibrary_isbn_body("Kindred", isbn, "Beacon Press", "1979"),
        ));
        let meta = ExtractedMetadata {
            xmp: ExtractedXmp {
                isbn: Some(isbn.into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut form = ReviewForm::from_local("kindred.pdf", MediaKind::Pdf, Some(&meta));
        let mut lookup = ReviewLookup::new(fetch.clone(), true, "sha-repeat".into());

        // First lookup settles with 1 candidate and 1 request.
        let plan = LookupPlan::from_form(&form);
        lookup.start(plan.clone(), Instant::now()).unwrap();
        tick_until_done(
            &mut lookup,
            &mut form,
            "sha-repeat",
            Duration::from_secs(60),
        );
        assert_eq!(lookup.candidates().len(), 1);
        assert!(lookup.selected_hit().is_some());
        assert_eq!(fetch.requests().len(), 1);

        // Repeating the exact same lookup must still yield 1 selectable candidate and 1 request total.
        lookup.start(plan, Instant::now()).unwrap();
        tick_until_done(
            &mut lookup,
            &mut form,
            "sha-repeat",
            Duration::from_secs(60),
        );
        assert_eq!(
            lookup.candidates().len(),
            1,
            "repeating a cached ISBN lookup must reconcile candidates"
        );
        assert!(lookup.selected_hit().is_some());
        assert_eq!(
            fetch.requests().len(),
            1,
            "cached repeat lookup must not issue a second fixture request"
        );
    }

    #[test]
    fn nrev_141_010_contradictory_crossref_doi_is_rejected_while_case_only_match_prefills() {
        let req_a = "10.1000/a";
        let url_a = crate::catalogue::crossref::doi_url(req_a);
        // Server answers 10.1000/a with metadata whose message.DOI is 10.1000/b.
        let fetch_mismatch = Arc::new(FixtureFetch::new().reply(
            &url_a,
            200,
            &crossref_single_doi_body("10.1000/b", "Wrong Paper", "Wrong Press", 1999),
        ));
        let meta = ExtractedMetadata {
            xmp: ExtractedXmp {
                doi: Some(req_a.into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut form = ReviewForm::from_local("paper.pdf", MediaKind::Pdf, Some(&meta));
        let mut lookup = ReviewLookup::new(fetch_mismatch, true, "sha-mismatch".into());
        let plan = LookupPlan::from_form(&form);
        lookup.start(plan, Instant::now()).unwrap();
        tick_until_done(
            &mut lookup,
            &mut form,
            "sha-mismatch",
            Duration::from_secs(60),
        );
        assert!(
            form.field(FieldKind::Author).is_blank(),
            "mismatched DOI must not auto-prefill author, got {:?}",
            form.field(FieldKind::Author).value
        );
        assert!(
            form.field(FieldKind::Issued).is_blank(),
            "mismatched DOI must not auto-prefill year, got {:?}",
            form.field(FieldKind::Issued).value
        );
        assert!(
            !lookup.candidates().iter().any(|c| {
                c.hit
                    .record
                    .get("DOI")
                    .and_then(Value::as_str)
                    .is_some_and(|d| d.eq_ignore_ascii_case(req_a))
            }),
            "contradictory reply must not produce a hit labelled {req_a}"
        );

        // Positive control: case-only difference (10.1000/A) still matches and prefills.
        let fetch_case = Arc::new(FixtureFetch::new().reply(
            &url_a,
            200,
            &crossref_single_doi_body("10.1000/A", "Right Paper", "Right Press", 1843),
        ));
        let mut form_ok = ReviewForm::from_local("paper.pdf", MediaKind::Pdf, Some(&meta));
        let mut lookup_ok = ReviewLookup::new(fetch_case, true, "sha-case".into());
        let plan_ok = LookupPlan::from_form(&form_ok);
        lookup_ok.start(plan_ok, Instant::now()).unwrap();
        tick_until_done(
            &mut lookup_ok,
            &mut form_ok,
            "sha-case",
            Duration::from_secs(60),
        );
        assert_eq!(form_ok.field(FieldKind::Author).value, "Lovelace, Ada");
        assert_eq!(form_ok.field(FieldKind::Issued).value, "1843");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cr258_arch_2_unverified_open_requires_keep_confirmation_with_metadata_unavailable_label() {
        use crate::pdf_reader::Error;
        for err in [
            Error::Unavailable,
            Error::TimedOut,
            Error::Busy,
            Error::Exited,
        ] {
            let (status, _) = status_for_open_error(err).unwrap();
            assert!(
                status.summary().starts_with("PDF metadata unavailable"),
                "summary must keep metadata unavailable wording, got: {}",
                status.summary()
            );
            assert!(
                status.requires_keep_confirmation(),
                "unverified open {err:?} must require Keep file confirmation"
            );
        }
        let post_open = FileStatus::MetadataUnavailable {
            reason: "PDF helper timed out".into(),
            unverified_open: false,
        };
        assert!(!post_open.requires_keep_confirmation());
    }

    #[test]
    fn cr261_4967621038_generic_brand_m4a_imports_but_video_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let check = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            validate_audio_header(&File::open(&path).unwrap(), name)
        };
        // What an mp4 muxer writes for AAC audio: generic major, no audio
        // brand, one sound track, with media data before the movie box.
        let generic = b"\x00\x00\x00\x1cftypisom\x00\x00\x02\x00isomiso2mp41";
        let talk = mp4(generic, &[b"soun"], true);
        assert!(check("talk.m4a", &talk).is_ok());
        let book = mp4(
            b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00mp42isom",
            &[b"soun"],
            false,
        );
        assert!(check("book.m4b", &book).is_ok());
        // The same brands with a video track, renamed .m4a, fail.
        assert!(check("movie.m4a", &mp4(generic, &[b"vide", b"soun"], true)).is_err());
        assert!(check("silent.m4a", &mp4(generic, &[b"vide"], false)).is_err());
        // Generic brands with no movie box, or no sound track, fail.
        assert!(check("bare.m4a", generic).is_err());
        assert!(check("text.m4a", &mp4(generic, &[b"text"], false)).is_err());
        // A movie box past the box limit fails.
        let mut far = generic.to_vec();
        for _ in 0..MP4_BOX_LIMIT {
            far.extend_from_slice(b"\x00\x00\x00\x08free");
        }
        far.extend_from_slice(&mp4(b"", &[b"soun"], false));
        assert!(check("far.m4a", &far).is_err());
        // A video brand named .m4a still fails before any track check.
        assert!(
            check(
                "clip.m4a",
                &mp4(
                    b"\x00\x00\x00\x20ftypisom\x00\x00\x02\x00isomiso2avc1mp41",
                    &[b"soun"],
                    false
                )
            )
            .is_err()
        );
        assert!(
            check(
                "clip.m4b",
                b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00M4V mp42"
            )
            .is_err()
        );
        // An unknown major brand with a generic compatible brand gets the
        // same track check: sound only passes, video fails.
        let compatible_only = b"\x00\x00\x00\x18ftypXYZ1\x00\x00\x00\x00XYZ1isom";
        assert!(check("compat.m4a", &mp4(compatible_only, &[b"soun"], true)).is_ok());
        assert!(
            check(
                "compat.m4b",
                &mp4(compatible_only, &[b"vide", b"soun"], false)
            )
            .is_err()
        );
        // Picture majors still fail, whatever the compatible brands say.
        assert!(
            check(
                "photo.m4a",
                b"\x00\x00\x00\x18ftypmif1\x00\x00\x00\x00isommp41"
            )
            .is_err()
        );
    }

    /// An MP4 file: `ftyp`, an optional `mdat`, then a `moov` holding one
    /// `trak/mdia/hdlr` per handler type.
    fn mp4(ftyp: &[u8], handlers: &[&[u8; 4]], media_first: bool) -> Vec<u8> {
        fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
            let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
            out.extend_from_slice(kind);
            out.extend_from_slice(body);
            out
        }
        let mut moov = boxed(b"mvhd", &[0; 100]);
        for handler in handlers {
            let mut hdlr = vec![0; 8];
            hdlr.extend_from_slice(*handler);
            hdlr.extend_from_slice(&[0; 13]);
            let mut mdia = boxed(b"mdhd", &[0; 24]);
            mdia.extend(boxed(b"hdlr", &hdlr));
            let mut trak = boxed(b"tkhd", &[0; 84]);
            trak.extend(boxed(b"mdia", &mdia));
            moov.extend(boxed(b"trak", &trak));
        }
        let mut out = ftyp.to_vec();
        if media_first {
            out.extend(boxed(b"mdat", &[7; 4096]));
        }
        out.extend(boxed(b"moov", &moov));
        out
    }

    #[test]
    fn cr258_4964284261_validate_audio_header_rejects_mismatched_containers() {
        let dir = tempfile::tempdir().unwrap();

        let heic_as_m4a = dir.path().join("photo.m4a");
        std::fs::write(
            &heic_as_m4a,
            b"\x00\x00\x00\x18ftypheic\x00\x00\x00\x00mif1heic",
        )
        .unwrap();
        assert!(validate_audio_header(&File::open(&heic_as_m4a).unwrap(), "photo.m4a").is_err());

        let valid_m4a = dir.path().join("book.m4b");
        std::fs::write(
            &valid_m4a,
            b"\x00\x00\x00\x18ftypM4B \x00\x00\x00\x00M4B isom",
        )
        .unwrap();
        assert!(validate_audio_header(&File::open(&valid_m4a).unwrap(), "book.m4b").is_ok());

        let mut ogg_vorbis = vec![0u8; 36];
        ogg_vorbis[0..4].copy_from_slice(b"OggS");
        ogg_vorbis[26] = 1;
        ogg_vorbis[27] = 8;
        ogg_vorbis[28..35].copy_from_slice(b"\x01vorbis");
        let vorbis_as_opus = dir.path().join("track.opus");
        std::fs::write(&vorbis_as_opus, &ogg_vorbis).unwrap();
        assert!(
            validate_audio_header(&File::open(&vorbis_as_opus).unwrap(), "track.opus").is_err()
        );
        assert!(validate_audio_header(&File::open(&vorbis_as_opus).unwrap(), "track.ogg").is_ok());

        let mut ogg_opus = vec![0u8; 36];
        ogg_opus[0..4].copy_from_slice(b"OggS");
        ogg_opus[26] = 1;
        ogg_opus[27] = 8;
        ogg_opus[28..36].copy_from_slice(b"OpusHead");
        let valid_opus = dir.path().join("valid.opus");
        std::fs::write(&valid_opus, &ogg_opus).unwrap();
        assert!(validate_audio_header(&File::open(&valid_opus).unwrap(), "valid.opus").is_ok());

        let mut id3_mp3 = Vec::new();
        id3_mp3.extend_from_slice(b"ID3\x03\x00\x00\x00\x00\x00\x00");
        id3_mp3.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
        let mp3_as_aac = dir.path().join("song.aac");
        std::fs::write(&mp3_as_aac, &id3_mp3).unwrap();
        assert!(validate_audio_header(&File::open(&mp3_as_aac).unwrap(), "song.aac").is_err());

        let mut id3_aac = Vec::new();
        id3_aac.extend_from_slice(b"ID3\x03\x00\x00\x00\x00\x00\x00");
        id3_aac.extend_from_slice(&[0xFF, 0xF1, 0x50, 0x80]);
        let valid_aac = dir.path().join("valid.aac");
        std::fs::write(&valid_aac, &id3_aac).unwrap();
        assert!(validate_audio_header(&File::open(&valid_aac).unwrap(), "valid.aac").is_ok());
    }

    #[test]
    fn cr261_4985410607_an_edited_article_publisher_compares_as_the_container_it_saves() {
        let hit_with = |key: &str| {
            let mut rec = sources::Record::new();
            rec.insert("title".into(), serde_json::json!("Paper"));
            rec.insert(key.into(), serde_json::json!("Nature"));
            Hit {
                record: rec,
                work: None,
                authors: Vec::new(),
                editions: None,
            }
        };
        let query = LookupQueryKind::TitleAuthor("Paper".into());
        let publisher_diff = |form: &ReviewForm, key: &str| {
            evaluate_candidate(&hit_with(key), form, &query)
                .differences
                .iter()
                .any(|d| d.field == FieldKind::Publisher)
        };
        let mut article = ReviewForm::from_local("paper.pdf", MediaKind::Pdf, None);
        article.source_type.value = "article-journal".into();
        article.title.value = "Paper".into();
        article.publisher_role = PublisherRole::Publisher;
        article.edit_field(FieldKind::Publisher, "Nature").unwrap();
        // Saved as container-title, so a container-title candidate matches.
        assert!(!publisher_diff(&article, "container-title"));
        assert!(publisher_diff(&article, "publisher"));
        // An edited book publisher stays a publisher.
        let mut book = ReviewForm::from_local("book.pdf", MediaKind::Pdf, None);
        book.source_type.value = "book".into();
        book.title.value = "Paper".into();
        book.publisher_role = PublisherRole::Container;
        book.edit_field(FieldKind::Publisher, "Nature").unwrap();
        assert!(!publisher_diff(&book, "publisher"));
        assert!(publisher_diff(&book, "container-title"));
    }

    #[test]
    fn cr258_4964284279_candidate_diff_detects_container_role_and_author_structure_changes() {
        let mut form = ReviewForm::from_local("paper.pdf", MediaKind::Pdf, None);
        form.source_type.value = "article-journal".into();
        form.title.value = "Paper".into();
        form.publisher.value = "Nature".into();
        form.publisher_role = PublisherRole::Publisher;
        form.author.value = "Lovelace, Ada".into();
        form.author_structured_json = None;

        let mut rec = sources::Record::new();
        rec.insert("title".into(), serde_json::json!("Paper"));
        rec.insert("type".into(), serde_json::json!("article-journal"));
        rec.insert("container-title".into(), serde_json::json!("Nature"));
        rec.insert(
            "author".into(),
            serde_json::json!([{"given": "Ada", "family": "Lovelace"}]),
        );
        let hit = Hit {
            record: rec,
            work: None,
            authors: Vec::new(),
            editions: None,
        };
        let eval = evaluate_candidate(&hit, &form, &LookupQueryKind::TitleAuthor("Paper".into()));
        assert!(
            eval.differences
                .iter()
                .any(|d| d.field == FieldKind::Publisher),
            "changing publisher->container-title role must show as a Publisher diff: {:?}",
            eval.differences
        );
        assert!(
            eval.differences
                .iter()
                .any(|d| d.field == FieldKind::Author),
            "replacing flat author text with structured authors must show as an Author diff: {:?}",
            eval.differences
        );
    }

    #[test]
    fn cr258_4964284294_crossref_multi_isbn_matches_non_first_isbn() {
        let work = serde_json::json!({
            "title": ["Two Editions Book"],
            "type": "book",
            "ISBN": ["978-0-306-40615-7", "978-0-14-044913-6"]
        });
        let resp = serde_json::json!({"message": {"items": [work]}});
        let hits = crate::catalogue::crossref::parse_search(&resp);
        assert_eq!(hits.len(), 1);

        let mut form = ReviewForm::from_local("book.pdf", MediaKind::Pdf, None);
        form.isbn.value = "978-0-14-044913-6".into();
        let eval = evaluate_candidate(
            &hits[0],
            &form,
            &LookupQueryKind::Isbn("9780140449136".into()),
        );
        assert!(
            eval.exact_id_match && !eval.conflicting_id,
            "second ISBN in Crossref work must count as an exact match, not a conflict: exact={} conflict={}",
            eval.exact_id_match,
            eval.conflicting_id
        );
    }

    #[test]
    fn cr258_4964284314_clearing_doi_before_manual_lookup_does_not_block_exact_id_match() {
        let mut form = ReviewForm::from_local("paper.pdf", MediaKind::Pdf, None);
        form.edit_field(FieldKind::Doi, "").unwrap();
        let mut rec = sources::Record::new();
        rec.insert("title".into(), serde_json::json!("Right Paper"));
        rec.insert("DOI".into(), serde_json::json!("10.1000/right"));
        rec.insert(
            "author".into(),
            serde_json::json!([{"given": "Grace", "family": "Hopper"}]),
        );
        let hit = Hit {
            record: rec,
            work: None,
            authors: Vec::new(),
            editions: None,
        };
        let plan = LookupPlan::from_input("10.1000/right")
            .unwrap()
            .with_form_snapshot(&form);
        let eval = evaluate_candidate_with_snapshot(
            &hit,
            &form,
            &plan.kind,
            plan.submitted_doi.as_deref(),
            plan.submitted_isbn.as_deref(),
        );
        assert!(
            eval.exact_id_match,
            "a DOI cleared before submitting a fresh lookup must not disable exact_id_match"
        );
    }
}
