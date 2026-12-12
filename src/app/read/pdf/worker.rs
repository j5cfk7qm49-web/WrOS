use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use grimoire_brain::library::{Media, open_hashed_media};

use crate::pdf_reader::{
    Error, Failure, Glyph, MAX_FILE_BYTES, PageFacts, Reply, Request, Session, Tile,
};

const LABEL_SCAN_LIMIT: Duration = Duration::from_secs(30);

pub(super) enum Job {
    Page(u32),
    Label(String, Arc<AtomicBool>),
    Tile(u32, Tile, u64, Arc<AtomicBool>),
}

pub(super) enum Event {
    Opened(u32),
    Page(u32, Result<PageData, Error>),
    Labels(Result<Vec<u32>, String>),
    Tile(u32, Tile, u64, Result<Vec<u8>, Error>),
    Failed(String),
}

pub(super) struct Worker {
    pub jobs: mpsc::SyncSender<Job>,
    pub events: mpsc::Receiver<Event>,
    closed: Arc<AtomicBool>,
}

impl Worker {
    pub fn start(root: PathBuf, media: Media) -> std::io::Result<Self> {
        let (jobs, requests) = mpsc::sync_channel(1);
        let (replies, events) = mpsc::sync_channel(1);
        let closed = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&closed);
        std::thread::Builder::new()
            .name("PDF reader".into())
            .spawn(move || {
                let cancelled = || stop.load(Ordering::Relaxed);
                let mut session = match open(root, &media, cancelled) {
                    Ok(session) => session,
                    Err(message) => {
                        let _ = replies.send(Event::Failed(message));
                        return;
                    }
                };
                if replies.send(Event::Opened(session.page_count())).is_err() {
                    return;
                }
                while let Ok(job) = requests.recv() {
                    if cancelled() {
                        return;
                    }
                    let event = match job {
                        Job::Page(index) => {
                            Event::Page(index, page(&mut session, index, cancelled))
                        }
                        Job::Label(label, skip) => {
                            Event::Labels(labels(&mut session, &label, cancelled, || {
                                skip.load(Ordering::Relaxed)
                            }))
                        }
                        Job::Tile(index, tile, generation, skip) => {
                            let result = if skip.load(Ordering::Relaxed) {
                                Err(Error::Cancelled)
                            } else {
                                session
                                    .request(Request::Tile(index, tile), cancelled)
                                    .and_then(|reply| match reply {
                                        Reply::Tile(bytes) => Ok(bytes),
                                        _ => Err(Error::InvalidReply),
                                    })
                            };
                            Event::Tile(index, tile, generation, result)
                        }
                    };
                    if replies.send(event).is_err() {
                        return;
                    }
                }
            })?;
        Ok(Self {
            jobs,
            events,
            closed,
        })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Relaxed);
    }
}

fn open(root: PathBuf, media: &Media, cancelled: impl Fn() -> bool) -> Result<Session, String> {
    if media.size > MAX_FILE_BYTES {
        return Err(message(Error::Pdf(Failure::Limit)).into());
    }
    let source = open_hashed_media(&root, media, MAX_FILE_BYTES, &cancelled).map_err(|error| {
        if error
            .downcast_ref::<std::io::Error>()
            .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            "The stored PDF is missing".into()
        } else {
            format!("Could not read the stored PDF · {error}")
        }
    })?;
    // A just-closed reader may still be reaping its helper.
    let until = Instant::now() + Duration::from_secs(1);
    loop {
        match Session::open(&source, &cancelled) {
            Err(Error::Busy) if Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(10));
            }
            result => return result.map_err(|error| message(error).into()),
        }
    }
}

fn facts(
    session: &mut Session,
    index: u32,
    cancelled: impl Fn() -> bool,
) -> Result<PageFacts, Error> {
    match session.request(Request::Page(index), cancelled)? {
        Reply::Page(facts) => Ok(facts),
        _ => Err(Error::InvalidReply),
    }
}

type PageData = (PageFacts, Result<Vec<Glyph>, Error>);

fn page(
    session: &mut Session,
    index: u32,
    cancelled: impl Fn() -> bool,
) -> Result<PageData, Error> {
    let facts = facts(session, index, &cancelled)?;
    let text = session
        .request(Request::Text(index), cancelled)
        .and_then(|reply| match reply {
            Reply::Text(text) => Ok(text),
            _ => Err(Error::InvalidReply),
        });
    Ok((facts, text))
}

fn labels(
    session: &mut Session,
    label: &str,
    closed: impl Fn() -> bool,
    skip: impl Fn() -> bool,
) -> Result<Vec<u32>, String> {
    let end = Instant::now() + LABEL_SCAN_LIMIT;
    let mut matches = Vec::new();
    for index in 0..session.page_count() {
        if skip() {
            return Ok(Vec::new());
        }
        if Instant::now() >= end {
            return Err("PDF label lookup timed out. Try a file page number.".into());
        }
        // Cancel a lookup between pages so Esc can keep the open document.
        // A close cancels the in-flight helper request as well.
        match facts(session, index, &closed) {
            Ok(page) if page.label.as_deref() == Some(label) => matches.push(index),
            Ok(_) => {}
            Err(error) => {
                return Err(format!(
                    "Could not check all PDF labels · {}",
                    message(error)
                ));
            }
        }
    }
    Ok(matches)
}

pub(super) fn message(error: Error) -> &'static str {
    match error {
        Error::Pdf(Failure::Password) => "This PDF is encrypted and requires a password.",
        Error::Pdf(Failure::InvalidFile) => "This PDF is damaged or unsupported.",
        Error::Pdf(Failure::Limit) => "This PDF exceeds a reader limit.",
        Error::Pdf(Failure::InvalidPage) => "This PDF page is unsupported.",
        Error::Pdf(Failure::Text) => "Text extraction failed on this page.",
        Error::Pdf(Failure::Render) => "This PDF page could not be drawn.",
        Error::Pdf(Failure::Unavailable) | Error::Unavailable => "The PDF helper is unavailable.",
        Error::Busy => "The PDF helper is busy. Close and reopen the PDF.",
        Error::Cancelled => "The PDF request was cancelled.",
        Error::TimedOut => "The PDF helper timed out. Close and reopen the PDF.",
        Error::Exited | Error::InvalidReply => "The PDF helper stopped. Close and reopen the PDF.",
    }
}
