use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use grimoire_brain::library::{Media, open_media_for_read, readable_copy_matches};

use crate::pdf_reader::{
    Error, Failure, FittedText, Glyph, MAX_FILE_BYTES, MAX_SEARCH_HITS, PageFacts, PageTextLayer,
    Reply, Request, Session, Tile,
};

use super::text::{SearchHit, SearchStatus};

pub(super) const JOB_QUEUE_CAPACITY: usize = 8;
const LABEL_SCAN_LIMIT: Duration = Duration::from_secs(30);
const SEARCH_SCAN_LIMIT: Duration = Duration::from_secs(30);

pub(super) enum Job {
    Page(u32),
    Label(u64, String, Arc<AtomicBool>),
    Tile(u32, Tile, u64, Arc<AtomicBool>),
    Search {
        id: u64,
        query: String,
        start_page: u32,
        cancel: Arc<AtomicBool>,
    },
}

pub(super) enum Event {
    Opened(u32),
    Page(u32, Result<PageData, Error>),
    Labels(u64, Result<Vec<u32>, String>),
    Tile(u32, Tile, u64, Result<Vec<u8>, Error>),
    SearchHits {
        id: u64,
        hits: Vec<SearchHit>,
        skipped_no_text: u32,
        failed_pages: u32,
    },
    SearchDone {
        id: u64,
        status: SearchStatus,
        skipped_no_text: u32,
        failed_pages: u32,
    },
    Failed(String),
    /// Something to tell the reader that does not stop the PDF opening.
    Notice(&'static str),
}

pub(super) struct Worker {
    pub jobs: mpsc::SyncSender<Job>,
    pub events: mpsc::Receiver<Event>,
    closed: Arc<AtomicBool>,
}

struct ActiveSearch {
    id: u64,
    query: String,
    order: VecDeque<u32>,
    cancel: Arc<AtomicBool>,
    active_time: Duration,
    hits_found: usize,
    skipped_no_text: u32,
    failed_pages: u32,
}

impl ActiveSearch {
    fn new(id: u64, query: String, start_page: u32, count: u32, cancel: Arc<AtomicBool>) -> Self {
        let mut order = VecDeque::with_capacity(count as usize);
        if start_page < count {
            order.push_back(start_page);
        }
        for page in 0..count {
            if page != start_page {
                order.push_back(page);
            }
        }
        Self {
            id,
            query,
            order,
            cancel,
            active_time: Duration::ZERO,
            hits_found: 0,
            skipped_no_text: 0,
            failed_pages: 0,
        }
    }

    fn remaining_budget(&self) -> Duration {
        SEARCH_SCAN_LIMIT.saturating_sub(self.active_time)
    }

    fn budget_exhausted(&self, page_elapsed: Duration) -> bool {
        self.active_time.saturating_add(page_elapsed) >= SEARCH_SCAN_LIMIT
    }
}

impl Worker {
    /// Opens the verified fallback or the backup under `root`. When `readable` names a
    /// separate readable copy of the right size, a second background thread
    /// hashes it and sends [`Event::Notice`] if its bytes differ, so a damaged
    /// copy is reported without hashing on the desk thread or delaying pages.
    pub fn start(
        root: PathBuf,
        media: Media,
        readable: Option<String>,
        verified: Option<std::fs::File>,
    ) -> std::io::Result<Self> {
        let (jobs, requests) = mpsc::sync_channel(JOB_QUEUE_CAPACITY);
        let (replies, events) = mpsc::sync_channel(32);
        let closed = Arc::new(AtomicBool::new(false));
        let comparison = readable.map(|path| (path, root.clone(), media.clone(), replies.clone()));
        let stop = Arc::clone(&closed);
        std::thread::Builder::new()
            .name("PDF reader".into())
            .spawn(move || {
                let cancelled = || stop.load(Ordering::Relaxed);
                let mut session = match open(root, &media, verified, cancelled) {
                    Ok(session) => session,
                    Err(message) => {
                        let _ = replies.send(Event::Failed(message));
                        return;
                    }
                };
                if replies.send(Event::Opened(session.page_count())).is_err() {
                    return;
                }
                run_loop(&mut session, &requests, &replies, &cancelled);
            })?;
        // A resource limit may leave room for only the reader thread.
        if let Some((path, root, media, replies)) = comparison {
            let stop = Arc::clone(&closed);
            let _ = std::thread::Builder::new()
                .name("PDF readable copy check".into())
                .spawn(move || {
                    let cancelled = || stop.load(Ordering::Relaxed);
                    if let Ok(false) = readable_copy_matches(&root, &path, &media, cancelled)
                        && !stop.load(Ordering::Relaxed)
                    {
                        let _ = replies.send(Event::Notice(
                            grimoire_brain::bounded_store::READABLE_COPY_DIFFERS,
                        ));
                    }
                });
        }
        Ok(Self {
            jobs,
            events,
            closed,
        })
    }

    #[cfg(test)]
    pub(super) fn from_channels(
        jobs: mpsc::SyncSender<Job>,
        events: mpsc::Receiver<Event>,
    ) -> Self {
        Self {
            jobs,
            events,
            closed: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Relaxed);
    }
}

fn run_loop(
    session: &mut Session,
    requests: &mpsc::Receiver<Job>,
    replies: &mpsc::SyncSender<Event>,
    cancelled: &impl Fn() -> bool,
) {
    let mut active_search: Option<ActiveSearch> = None;
    let mut pending_tile = None;
    let mut pending_page: Option<u32> = None;
    let mut pending_label: Option<(u64, String, Arc<AtomicBool>)> = None;

    loop {
        if cancelled() {
            return;
        }

        // Drain any queued jobs so visible page requests coalesce and preempt search.
        let mut disconnected = false;
        loop {
            match requests.try_recv() {
                Ok(job) => ingest_job(
                    job,
                    session.page_count(),
                    &mut pending_tile,
                    &mut pending_page,
                    &mut pending_label,
                    &mut active_search,
                ),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if disconnected {
            return;
        }

        if let Some(index) = pending_page.take() {
            let reply = page(session, index, cancelled);
            if replies.send(Event::Page(index, reply)).is_err() {
                return;
            }
            continue;
        }

        if let Some(Job::Tile(index, tile, generation, skip)) = pending_tile.take() {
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
            if replies
                .send(Event::Tile(index, tile, generation, result))
                .is_err()
            {
                return;
            }
            continue;
        }
        if let Some((id, label, skip)) = pending_label.take() {
            let reply = labels(session, &label, cancelled, || skip.load(Ordering::Relaxed));
            if replies.send(Event::Labels(id, reply)).is_err() {
                return;
            }
            continue;
        }

        if let Some(mut search) = active_search.take() {
            if search.cancel.load(Ordering::Relaxed) {
                let _ = replies.send(Event::SearchDone {
                    id: search.id,
                    status: SearchStatus::Cancelled,
                    skipped_no_text: search.skipped_no_text,
                    failed_pages: search.failed_pages,
                });
                continue;
            }
            if search.active_time >= SEARCH_SCAN_LIMIT {
                let _ = replies.send(Event::SearchDone {
                    id: search.id,
                    status: SearchStatus::TimedOut,
                    skipped_no_text: search.skipped_no_text,
                    failed_pages: search.failed_pages,
                });
                continue;
            }
            if search.hits_found >= MAX_SEARCH_HITS {
                let _ = replies.send(Event::SearchDone {
                    id: search.id,
                    status: SearchStatus::Capped,
                    skipped_no_text: search.skipped_no_text,
                    failed_pages: search.failed_pages,
                });
                continue;
            }
            let Some(index) = search.order.pop_front() else {
                let _ = replies.send(Event::SearchDone {
                    id: search.id,
                    status: SearchStatus::Finished,
                    skipped_no_text: search.skipped_no_text,
                    failed_pages: search.failed_pages,
                });
                continue;
            };

            let remaining = search.remaining_budget();
            let started = Instant::now();
            let deadline = started + remaining;
            let stop_page = || {
                cancelled() || search.cancel.load(Ordering::Relaxed) || Instant::now() >= deadline
            };
            // Only closing the reader may interrupt the helper mid-reply: an interrupted
            // request retires the session, and the next page would then fail. Search
            // cancel and the deadline are checked between pages and while matching.
            let result = page_for_search(session, index, cancelled, || {
                search.cancel.load(Ordering::Relaxed) || search.budget_exhausted(started.elapsed())
            });

            if cancelled() {
                return;
            }
            match search_page_outcome(&result, &search, started.elapsed()) {
                SearchPageOutcome::Fatal(error) => {
                    let _ = replies.send(Event::Failed(message(error).into()));
                    return;
                }
                SearchPageOutcome::Cancelled => {
                    let _ = replies.send(Event::SearchDone {
                        id: search.id,
                        status: SearchStatus::Cancelled,
                        skipped_no_text: search.skipped_no_text,
                        failed_pages: search.failed_pages,
                    });
                    continue;
                }
                SearchPageOutcome::TimedOut => {
                    let _ = replies.send(Event::SearchDone {
                        id: search.id,
                        status: SearchStatus::TimedOut,
                        skipped_no_text: search.skipped_no_text,
                        failed_pages: search.failed_pages,
                    });
                    continue;
                }
                SearchPageOutcome::Continue => {}
            }

            match result {
                Ok((facts, Ok(glyphs))) => {
                    let layer = PageTextLayer::from_page(&facts, glyphs);
                    let fitted = FittedText::project(&layer);
                    if !fitted.is_usable() {
                        search.skipped_no_text = search.skipped_no_text.saturating_add(1);
                    } else {
                        let room = MAX_SEARCH_HITS.saturating_sub(search.hits_found);
                        let (found, completed) =
                            fitted.search_with_cancel(&search.query, room, stop_page);
                        if cancelled() {
                            return;
                        }
                        match finish_page_matches(
                            &mut search,
                            index,
                            &facts,
                            found,
                            completed,
                            started.elapsed(),
                            replies,
                        ) {
                            PageSearchStep::Continue => {}
                            PageSearchStep::Done => continue,
                            PageSearchStep::Disconnected => return,
                        }
                    }
                }
                Ok((_, Err(Error::Pdf(_)))) | Err(Error::Pdf(_)) => {
                    search.failed_pages = search.failed_pages.saturating_add(1);
                }
                Ok((_, Err(error))) | Err(error) => {
                    let _ = replies.send(Event::Failed(message(error).into()));
                    return;
                }
            }
            search.active_time += started.elapsed();
            active_search = Some(search);
            continue;
        }

        // Idle: wait for the next job.
        match requests.recv() {
            Ok(job) => ingest_job(
                job,
                session.page_count(),
                &mut pending_tile,
                &mut pending_page,
                &mut pending_label,
                &mut active_search,
            ),
            Err(_) => return,
        }
    }
}

fn ingest_job(
    job: Job,
    page_count: u32,
    pending_tile: &mut Option<Job>,
    pending_page: &mut Option<u32>,
    pending_label: &mut Option<(u64, String, Arc<AtomicBool>)>,
    active_search: &mut Option<ActiveSearch>,
) {
    match job {
        Job::Tile(..) => *pending_tile = Some(job),
        Job::Page(index) => *pending_page = Some(index),
        Job::Label(id, label, skip) => *pending_label = Some((id, label, skip)),
        Job::Search {
            id,
            query,
            start_page,
            cancel,
        } => {
            *active_search = Some(ActiveSearch::new(id, query, start_page, page_count, cancel));
        }
    }
}

fn open(
    root: PathBuf,
    media: &Media,
    verified: Option<std::fs::File>,
    cancelled: impl Fn() -> bool,
) -> Result<Session, String> {
    if media.size > MAX_FILE_BYTES {
        return Err(message(Error::Pdf(Failure::Limit)).into());
    }
    let source = open_media_for_read(&root, media, verified, MAX_FILE_BYTES, &cancelled).map_err(
        |error| {
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            {
                "The stored PDF is missing".into()
            } else {
                format!("Could not read the stored PDF · {error}")
            }
        },
    )?;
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

pub(super) type PageData = (PageFacts, Result<Vec<Glyph>, Error>);

#[derive(Debug, PartialEq, Eq)]
enum SearchPageOutcome {
    Fatal(Error),
    Cancelled,
    TimedOut,
    Continue,
}

fn search_page_outcome(
    result: &Result<PageData, Error>,
    search: &ActiveSearch,
    elapsed: Duration,
) -> SearchPageOutcome {
    match result {
        Ok((_, Err(error))) | Err(error) if !matches!(error, Error::Pdf(_) | Error::Cancelled) => {
            return SearchPageOutcome::Fatal(*error);
        }
        _ => {}
    }
    if search.cancel.load(Ordering::Relaxed) {
        return SearchPageOutcome::Cancelled;
    }
    if matches!(
        result,
        Err(Error::Cancelled) | Ok((_, Err(Error::Cancelled)))
    ) || search.budget_exhausted(elapsed)
    {
        return SearchPageOutcome::TimedOut;
    }
    SearchPageOutcome::Continue
}

enum PageSearchStep {
    Continue,
    Done,
    Disconnected,
}

fn finish_page_matches(
    search: &mut ActiveSearch,
    index: u32,
    facts: &PageFacts,
    found: Vec<crate::pdf_reader::PageMatch>,
    completed: bool,
    elapsed: Duration,
    replies: &mpsc::SyncSender<Event>,
) -> PageSearchStep {
    if search.cancel.load(Ordering::Relaxed) {
        let _ = replies.send(Event::SearchDone {
            id: search.id,
            status: SearchStatus::Cancelled,
            skipped_no_text: search.skipped_no_text,
            failed_pages: search.failed_pages,
        });
        return PageSearchStep::Done;
    }
    if !completed {
        let _ = replies.send(Event::SearchDone {
            id: search.id,
            status: SearchStatus::TimedOut,
            skipped_no_text: search.skipped_no_text,
            failed_pages: search.failed_pages,
        });
        return PageSearchStep::Done;
    }
    if !found.is_empty() {
        search.hits_found += found.len();
        let hits: Vec<SearchHit> = found
            .into_iter()
            .map(|m| SearchHit {
                page: index,
                label: facts.label.clone(),
                fitted_start: m.fitted_start,
                fitted_end: m.fitted_end,
                source_start: m.source_start,
                source_end: m.source_end,
                snippet: m.snippet,
            })
            .collect();
        if replies
            .send(Event::SearchHits {
                id: search.id,
                hits,
                skipped_no_text: search.skipped_no_text,
                failed_pages: search.failed_pages,
            })
            .is_err()
        {
            return PageSearchStep::Disconnected;
        }
    }
    if search.hits_found < MAX_SEARCH_HITS && search.budget_exhausted(elapsed) {
        let _ = replies.send(Event::SearchDone {
            id: search.id,
            status: SearchStatus::TimedOut,
            skipped_no_text: search.skipped_no_text,
            failed_pages: search.failed_pages,
        });
        return PageSearchStep::Done;
    }
    PageSearchStep::Continue
}

fn page_steps<S>(
    state: &mut S,
    fetch_facts: impl FnOnce(&mut S) -> Result<PageFacts, Error>,
    stop_before_text: impl FnOnce() -> bool,
    fetch_text: impl FnOnce(&mut S) -> Result<Vec<Glyph>, Error>,
) -> Result<PageData, Error> {
    let facts = fetch_facts(state)?;
    if stop_before_text() {
        return Ok((facts, Err(Error::Cancelled)));
    }
    let text = fetch_text(state);
    Ok((facts, text))
}

fn page(
    session: &mut Session,
    index: u32,
    cancelled: impl Fn() -> bool,
) -> Result<PageData, Error> {
    page_for_search(session, index, cancelled, || false)
}

fn page_for_search(
    session: &mut Session,
    index: u32,
    cancelled: impl Fn() -> bool,
    stop_before_text: impl FnOnce() -> bool,
) -> Result<PageData, Error> {
    page_steps(
        session,
        |s| facts(s, index, &cancelled),
        stop_before_text,
        |s| {
            s.request(Request::Text(index), &cancelled)
                .and_then(|reply| match reply {
                    Reply::Text(text) => Ok(text),
                    _ => Err(Error::InvalidReply),
                })
        },
    )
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_rechecks_a_fallback_changed_in_place_before_startup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.pdf");
        std::fs::write(&path, b"abc").unwrap();
        let media = Media {
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
            size: 3,
            name: "book.pdf".into(),
            kind: grimoire_brain::library::MediaKind::Pdf,
        };
        let checked = std::fs::File::open(&path).unwrap();
        let mut snapshot = open_media_for_read(
            dir.path(),
            &media,
            Some(std::fs::File::open(&path).unwrap()),
            MAX_FILE_BYTES,
            || false,
        )
        .unwrap();
        std::fs::write(&path, b"abd").unwrap();
        use std::io::{Read, Write};
        let mut bytes = Vec::new();
        snapshot.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"abc");
        assert!(snapshot.write_all(b"x").is_err());
        let error = open(dir.path().to_owned(), &media, Some(checked), || false)
            .err()
            .expect("reject the modified file before starting a PDF session");
        assert!(error.contains("differs from its fingerprint"), "{error}");
    }

    #[test]
    fn rc36_cr249_039_ingest_job_preserves_label_lookup_id() {
        let mut pending_tile = None;
        let mut pending_page = None;
        let mut pending_label = None;
        let mut active_search = None;
        let cancel_a = Arc::new(AtomicBool::new(true));
        let cancel_b = Arc::new(AtomicBool::new(false));

        ingest_job(
            Job::Label(1, "iv".into(), Arc::clone(&cancel_a)),
            10,
            &mut pending_tile,
            &mut pending_page,
            &mut pending_label,
            &mut active_search,
        );
        ingest_job(
            Job::Label(2, "v".into(), Arc::clone(&cancel_b)),
            10,
            &mut pending_tile,
            &mut pending_page,
            &mut pending_label,
            &mut active_search,
        );
        let (id, label, skip) = pending_label.expect("latest label job");
        assert_eq!(id, 2);
        assert_eq!(label, "v");
        assert!(!skip.load(Ordering::Relaxed));
    }

    #[test]
    fn rc36_cr249_040_search_carries_remaining_scan_budget_into_next_page() {
        let mut search =
            ActiveSearch::new(1, "needle".into(), 0, 5, Arc::new(AtomicBool::new(false)));
        search.active_time = SEARCH_SCAN_LIMIT - Duration::from_millis(100);
        assert_eq!(search.remaining_budget(), Duration::from_millis(100));
        assert!(!search.budget_exhausted(Duration::from_millis(50)));
        assert!(search.budget_exhausted(Duration::from_millis(100)));
        assert!(search.budget_exhausted(Duration::from_millis(150)));
    }

    #[test]
    fn rc36_cr256_4955906975_fatal_helper_error_precedes_search_cancel_and_timeout() {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut search = ActiveSearch::new(1, "needle".into(), 0, 5, Arc::clone(&cancel));
        search.active_time = SEARCH_SCAN_LIMIT - Duration::from_secs(1);

        let facts = PageFacts {
            width: 612.0,
            height: 792.0,
            rotation: 0,
            crop: crate::pdf_reader::Rect {
                left: 0.0,
                bottom: 0.0,
                right: 612.0,
                top: 792.0,
            },
            images: false,
            other_content: false,
            label: None,
        };

        // Helper timeout or exit retires the session and must report Fatal even when the
        // search scan budget is exhausted.
        assert_eq!(
            search_page_outcome(&Err(Error::TimedOut), &search, Duration::from_secs(5)),
            SearchPageOutcome::Fatal(Error::TimedOut)
        );
        assert_eq!(
            search_page_outcome(
                &Ok((facts.clone(), Err(Error::Exited))),
                &search,
                Duration::from_secs(5),
            ),
            SearchPageOutcome::Fatal(Error::Exited)
        );

        // Non-fatal page errors still respect ordinary search timeout and cancellation.
        assert_eq!(
            search_page_outcome(
                &Err(Error::Pdf(Failure::Text)),
                &search,
                Duration::from_secs(5),
            ),
            SearchPageOutcome::TimedOut
        );
        assert_eq!(
            search_page_outcome(&Err(Error::Cancelled), &search, Duration::from_millis(10)),
            SearchPageOutcome::TimedOut
        );

        cancel.store(true, Ordering::Relaxed);
        assert_eq!(
            search_page_outcome(&Err(Error::Exited), &search, Duration::from_millis(10)),
            SearchPageOutcome::Fatal(Error::Exited)
        );
        assert_eq!(
            search_page_outcome(
                &Ok((facts, Err(Error::Pdf(Failure::Text)))),
                &search,
                Duration::from_millis(10),
            ),
            SearchPageOutcome::Cancelled
        );
    }

    #[test]
    fn cr258_4964284194_skips_text_request_when_search_cancelled_or_expired_after_facts() {
        let facts = PageFacts {
            width: 612.0,
            height: 792.0,
            rotation: 0,
            crop: crate::pdf_reader::Rect {
                left: 0.0,
                bottom: 0.0,
                right: 612.0,
                top: 792.0,
            },
            images: false,
            other_content: false,
            label: None,
        };
        let mut text_called = false;
        let result = page_steps(
            &mut text_called,
            |_| Ok(facts.clone()),
            || true,
            |called| {
                *called = true;
                Ok(Vec::new())
            },
        );
        assert!(
            !text_called,
            "Request::Text must not run when search was cancelled or expired during Request::Page"
        );
        assert!(matches!(result, Ok((_, Err(Error::Cancelled)))));
    }

    #[test]
    fn cr258_4964284216_emits_completed_page_hits_before_timed_out() {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut search = ActiveSearch::new(7, "needle".into(), 0, 2, cancel);
        search.active_time = SEARCH_SCAN_LIMIT - Duration::from_millis(5);
        let facts = PageFacts {
            width: 612.0,
            height: 792.0,
            rotation: 0,
            crop: crate::pdf_reader::Rect {
                left: 0.0,
                bottom: 0.0,
                right: 612.0,
                top: 792.0,
            },
            images: false,
            other_content: false,
            label: Some("1".into()),
        };
        let found = vec![crate::pdf_reader::PageMatch {
            fitted_start: 0,
            fitted_end: 6,
            source_start: 0,
            source_end: 6,
            snippet: "needle".into(),
        }];
        let (tx, rx) = mpsc::sync_channel(8);
        let step = finish_page_matches(
            &mut search,
            0,
            &facts,
            found.clone(),
            true,
            Duration::from_millis(10),
            &tx,
        );
        assert!(matches!(step, PageSearchStep::Done));
        let events: Vec<Event> = rx.try_iter().collect();
        assert!(
            matches!(events.first(), Some(Event::SearchHits { hits, .. }) if hits.len() == 1),
            "completed page hits must be emitted before TimedOut even when budget elapsed"
        );
        assert!(matches!(
            events.get(1),
            Some(Event::SearchDone {
                status: SearchStatus::TimedOut,
                ..
            })
        ));

        // Interrupted mid-page scans must still drop partial hits and report TimedOut.
        let (tx2, rx2) = mpsc::sync_channel(8);
        let mut search2 =
            ActiveSearch::new(8, "needle".into(), 0, 2, Arc::new(AtomicBool::new(false)));
        let step2 = finish_page_matches(
            &mut search2,
            0,
            &facts,
            found,
            false,
            Duration::from_millis(10),
            &tx2,
        );
        assert!(matches!(step2, PageSearchStep::Done));
        let events2: Vec<Event> = rx2.try_iter().collect();
        assert_eq!(events2.len(), 1);
        assert!(matches!(
            events2[0],
            Event::SearchDone {
                status: SearchStatus::TimedOut,
                ..
            }
        ));
    }
}
