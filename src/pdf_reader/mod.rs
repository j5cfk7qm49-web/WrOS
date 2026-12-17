//! Host side of the private PDF reader. Run open and requests on the reader's job thread.

#[allow(dead_code)] // Worker and host each compile the protocol independently.
mod protocol;
pub mod text;

use std::fs::File;
use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::worker_pipe::Pipe;
use protocol::*;
#[allow(unused_imports)]
pub use protocol::{DocumentMetadata, InfoMetadata, XmpMetadata};
pub use protocol::{Failure, MAX_FILE_BYTES, Request};
#[allow(unused_imports)] // Original page uses tiles; mapped text uses geometry.
pub use protocol::{Rect, Tile};
#[allow(unused_imports)]
// Re-exported for reader views, anchor consumers, and integration tests.
pub use text::{
    AnchorGeometry, FittedText, FittedUnit, LayoutNotice, LayoutOrder, MAX_ANCHOR_RECTS,
    MAX_QUERY_CHARS, MAX_SEARCH_HITS, PageMatch, PageTextLayer, TEXT_LAYER_VERSION, UnitKind,
    crop_relative_rect,
};

const DEADLINE: Duration = Duration::from_secs(5);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static BACKGROUND_CANCEL: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);
#[cfg(test)]
pub(crate) static PDF_TEST_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Pdf(Failure),
    Busy,
    Cancelled,
    TimedOut,
    Unavailable,
    Exited,
    InvalidReply,
}

#[derive(Clone, Debug)]
pub struct PageFacts {
    pub crop: Rect,
    pub width: f32,
    pub height: f32,
    pub rotation: u32,
    pub label: Option<String>,
    pub images: bool,
    pub other_content: bool,
}

#[derive(Clone, Debug)]
pub struct Glyph {
    pub offset: u32,
    pub value: char,
    pub generated: bool,
    pub bounds: Option<Rect>,
}

#[derive(Debug)]
pub enum Reply {
    Page(PageFacts),
    Text(Vec<Glyph>),
    Tile(#[allow(dead_code)] Vec<u8>),
    Metadata(Box<DocumentMetadata>),
    PageHasText(#[allow(dead_code)] bool),
}

pub struct Session {
    worker: Option<Worker>,
    page_count: u32,
    timeout: Duration,
}

impl Session {
    pub fn open(file: &File, cancelled: impl Fn() -> bool) -> Result<Self, Error> {
        let exe = std::env::current_exe().map_err(|_| Error::Unavailable)?;
        let dir = exe.parent().ok_or(Error::Unavailable)?;
        #[cfg(test)]
        let dir = dir
            .ancestors()
            .find(|dir| dir.join("wros-pdf-reader").is_file())
            .ok_or(Error::Unavailable)?;
        let mut command = Command::new(dir.join("wros-pdf-reader"));
        Self::open_with(file, &mut command, DEADLINE, cancelled)
    }

    pub(crate) fn open_with(
        file: &File,
        command: &mut Command,
        timeout: Duration,
        cancelled: impl Fn() -> bool,
    ) -> Result<Self, Error> {
        let check = deadline(timeout, &cancelled);
        check().map_err(transport_error)?;
        file_len(file).map_err(Error::Pdf)?;
        let permit = Permit::take(&cancelled)?;
        let (host, worker) = UnixStream::pair().map_err(|_| Error::Unavailable)?;
        let child = command
            .env_clear()
            .current_dir("/")
            .stdin(file.try_clone().map_err(|_| Error::Unavailable)?)
            .stdout(OwnedFd::from(worker))
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| Error::Unavailable)?;
        let mut worker = Worker {
            child,
            pipe: host,
            _permit: permit,
        };
        let mut pipe = Pipe::new(&worker.pipe, &check).map_err(transport_error)?;
        write_words(&mut pipe, &[VERSION, std::process::id()]).map_err(transport_error)?;
        if reply_len(&mut pipe, OPEN)? != 4 {
            return Err(Error::InvalidReply);
        }
        let [page_count] = read_words(&mut pipe).map_err(transport_error)?;
        if !(1..=MAX_PAGES).contains(&page_count) {
            return Err(Error::InvalidReply);
        }
        worker.check_alive(&check)?;
        Ok(Self {
            worker: Some(worker),
            page_count,
            timeout,
        })
    }

    pub fn page_count(&self) -> u32 {
        self.page_count
    }

    pub fn mark_background(&mut self, cancel: Arc<AtomicBool>) {
        if let Some(worker) = self.worker.as_mut() {
            worker._permit.mark_background(cancel);
        }
    }

    /// A worker/protocol failure retires the session. A document error can be local to a page.
    pub fn request(
        &mut self,
        request: Request,
        cancelled: impl Fn() -> bool,
    ) -> Result<Reply, Error> {
        let result = self.request_inner(request, cancelled);
        if matches!(result, Err(error) if !matches!(error, Error::Pdf(_))) {
            self.worker = None;
        }
        result
    }

    fn request_inner(
        &mut self,
        request: Request,
        cancelled: impl Fn() -> bool,
    ) -> Result<Reply, Error> {
        let worker = self.worker.as_mut().ok_or(Error::Exited)?;
        let check = deadline(self.timeout, &cancelled);
        worker.check_alive(&check)?;
        let words = request.words();
        let [_, op, page, ..] = words;
        if !matches!(request, Request::Metadata) && page >= self.page_count {
            return Err(Error::Pdf(Failure::InvalidPage));
        }
        let tile_len = if let Request::Tile(_, tile) = request {
            tile.byte_len().ok_or(Error::Pdf(Failure::Limit))?
        } else {
            0
        };
        let mut pipe = Pipe::new(&worker.pipe, &check).map_err(transport_error)?;
        write_words(&mut pipe, &words).map_err(transport_error)?;
        let reply = (|| {
            let len = reply_len(&mut pipe, op)?;
            match request {
                Request::Page(_) => read_page(&mut pipe, len).map(Reply::Page),
                Request::Text(_) => read_text(&mut pipe, len).map(Reply::Text),
                Request::Tile(_, _) if len == tile_len => {
                    read_data(&mut pipe, len).map(Reply::Tile)
                }
                Request::Tile(_, _) => Err(Error::InvalidReply),
                Request::Metadata => read_metadata(&mut pipe, len)
                    .map(Box::new)
                    .map(Reply::Metadata),
                Request::PageHasText(_) if len == 1 => {
                    let data = read_data(&mut pipe, 1)?;
                    match data[0] {
                        0 => Ok(Reply::PageHasText(false)),
                        1 => Ok(Reply::PageHasText(true)),
                        _ => Err(Error::InvalidReply),
                    }
                }
                Request::PageHasText(_) => Err(Error::InvalidReply),
            }
        })();
        worker.check_alive(&check)?;
        reply
    }
}

struct Permit {
    background: Option<Arc<AtomicBool>>,
}

impl Permit {
    fn take(cancelled: &dyn Fn() -> bool) -> Result<Self, Error> {
        if ACTIVE
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
        {
            return Ok(Self { background: None });
        }
        let bg = BACKGROUND_CANCEL
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let Some(bg_cancel) = bg else {
            return Err(Error::Busy);
        };
        bg_cancel.store(true, Ordering::Release);
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            if ACTIVE
                .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
            {
                return Ok(Self { background: None });
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Err(Error::Busy)
    }

    fn mark_background(&mut self, cancel: Arc<AtomicBool>) {
        self.background = Some(Arc::clone(&cancel));
        *BACKGROUND_CANCEL
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(cancel);
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        if let Some(mine) = self.background.take() {
            let mut slot = BACKGROUND_CANCEL.lock().unwrap_or_else(|e| e.into_inner());
            if slot.as_ref().is_some_and(|cur| Arc::ptr_eq(cur, &mine)) {
                *slot = None;
            }
        }
        ACTIVE.store(false, Ordering::Release);
    }
}

struct Worker {
    child: Child,
    pipe: UnixStream,
    _permit: Permit,
}

impl Worker {
    fn check_alive(&mut self, check: &dyn Fn() -> io::Result<()>) -> Result<(), Error> {
        check().map_err(transport_error)?;
        match self.child.try_wait() {
            Ok(None) => Ok(()),
            _ => Err(Error::Exited),
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Always reap, including errors during the initial handshake or a partially read reply.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn deadline(timeout: Duration, cancelled: &dyn Fn() -> bool) -> impl Fn() -> io::Result<()> + '_ {
    let until = Instant::now() + timeout;
    move || {
        if cancelled() {
            // Pipe retries Interrupted I/O, so use a separate kind for cancellation.
            Err(io::ErrorKind::ConnectionAborted.into())
        } else if Instant::now() >= until {
            Err(io::ErrorKind::TimedOut.into())
        } else {
            Ok(())
        }
    }
}

fn transport_error(error: io::Error) -> Error {
    match error.kind() {
        io::ErrorKind::ConnectionAborted => Error::Cancelled,
        io::ErrorKind::TimedOut => Error::TimedOut,
        _ => Error::Exited,
    }
}

fn reply_len(pipe: &mut impl Read, op: u32) -> Result<usize, Error> {
    let [version, reply_op, status, len] = read_words(pipe).map_err(transport_error)?;
    if version != VERSION || reply_op != op || (status != 0 && len != 0) {
        return Err(Error::InvalidReply);
    }
    let failure = match status {
        0 => return Ok(len as usize),
        1 => Failure::Unavailable,
        2 => Failure::InvalidFile,
        3 => Failure::Password,
        4 => Failure::Limit,
        5 => Failure::InvalidPage,
        6 => Failure::Text,
        7 => Failure::Render,
        _ => return Err(Error::InvalidReply),
    };
    Err(Error::Pdf(failure))
}

fn read_data(pipe: &mut impl Read, len: usize) -> Result<Vec<u8>, Error> {
    let mut data = Vec::new();
    data.try_reserve_exact(len)
        .map_err(|_| Error::InvalidReply)?;
    data.resize(len, 0);
    pipe.read_exact(&mut data).map_err(transport_error)?;
    Ok(data)
}

fn read_metadata(pipe: &mut impl Read, len: usize) -> Result<DocumentMetadata, Error> {
    if len == 0 || len > MAX_METADATA_BYTES {
        return Err(Error::InvalidReply);
    }
    let data = read_data(pipe, len)?;
    let meta: DocumentMetadata = serde_json::from_slice(&data).map_err(|_| Error::InvalidReply)?;
    if !meta.valid() {
        return Err(Error::InvalidReply);
    }
    Ok(meta)
}

fn read_page(pipe: &mut impl Read, len: usize) -> Result<PageFacts, Error> {
    const FIXED: usize = 8 * 4;
    if !(FIXED..=FIXED + MAX_LABEL_BYTES).contains(&len) {
        return Err(Error::InvalidReply);
    }
    let crop = Rect::from_words(read_words(pipe).map_err(transport_error)?);
    let [width, height, rotation, content] = read_words(pipe).map_err(transport_error)?;
    let [width, height] = [width, height].map(f32::from_bits);
    let expected = [crop.right - crop.left, crop.top - crop.bottom];
    let expected = if rotation.is_multiple_of(2) {
        expected
    } else {
        [expected[1], expected[0]]
    };
    if !crop.has_area()
        || content & !(PAGE_IMAGES | PAGE_OTHER_CONTENT) != 0
        || rotation > 3
        || !valid_dimension(width)
        || !valid_dimension(height)
        || (width - expected[0]).abs() > 1.0
        || (height - expected[1]).abs() > 1.0
    {
        return Err(Error::InvalidReply);
    }
    let label =
        String::from_utf8(read_data(pipe, len - FIXED)?).map_err(|_| Error::InvalidReply)?;
    if label.chars().any(is_forbidden_metadata_char) {
        return Err(Error::InvalidReply);
    }
    Ok(PageFacts {
        crop,
        width,
        height,
        rotation,
        label: (!label.is_empty()).then_some(label),
        images: content & PAGE_IMAGES != 0,
        other_content: content & PAGE_OTHER_CONTENT != 0,
    })
}

fn read_text(pipe: &mut impl Read, len: usize) -> Result<Vec<Glyph>, Error> {
    let count = len / GLYPH_BYTES;
    if count > MAX_CHARS || !len.is_multiple_of(GLYPH_BYTES) {
        return Err(Error::InvalidReply);
    }
    let mut chars = Vec::new();
    chars
        .try_reserve_exact(count)
        .map_err(|_| Error::InvalidReply)?;
    let mut next_offset = 0;
    for _ in 0..count {
        let mut record = [0; GLYPH_BYTES];
        pipe.read_exact(&mut record).map_err(transport_error)?;
        let [offset, scalar, flags, left, bottom, right, top] =
            read_words(&mut record.as_slice()).map_err(transport_error)?;
        let raw_bounds = [left, bottom, right, top];
        let generated = flags & GENERATED != 0;
        let bounds = (flags & HAS_BOUNDS != 0).then(|| Rect::from_words(raw_bounds));
        let value = char::from_u32(scalar)
            .filter(|c| retained_char(*c, generated))
            .ok_or(Error::InvalidReply)?;
        if flags & !(GENERATED | HAS_BOUNDS) != 0
            || offset < next_offset
            || offset as usize >= MAX_CHARS
            || bounds.is_some_and(|r| !r.valid())
            || (bounds.is_none() && (raw_bounds != [0; 4] || !generated && value != '\u{2}'))
        {
            return Err(Error::InvalidReply);
        }
        chars.push(Glyph {
            offset,
            value,
            generated,
            bounds,
        });
        next_offset = offset + 1;
    }
    Ok(chars)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cr258_arch_3_foreground_permit_preempts_background_scan() {
        let _guard = PDF_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut bg_permit = Permit::take(&|| false).expect("background permit");
        let bg_cancel = Arc::new(AtomicBool::new(false));
        bg_permit.mark_background(Arc::clone(&bg_cancel));
        let bg_cancel_thread = Arc::clone(&bg_cancel);
        let bg_thread = std::thread::spawn(move || {
            let _permit = bg_permit;
            let deadline = Instant::now() + Duration::from_millis(500);
            while !bg_cancel_thread.load(Ordering::Acquire) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let fg = Permit::take(&|| false);
        assert!(
            fg.is_ok(),
            "foreground open must preempt background scan instead of failing with {:?}",
            fg.err()
        );
        assert!(bg_cancel.load(Ordering::Acquire));
        // A foreground permit must NOT be preempted by a second foreground open.
        assert_eq!(Permit::take(&|| false).err(), Some(Error::Busy));
        drop(fg);
        bg_thread.join().unwrap();
    }
}
