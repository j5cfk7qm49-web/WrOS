use std::collections::HashMap;
use std::fs::File;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::time::{Duration, Instant};

use grimoire_core::epub::layout::ChapterRows;
use grimoire_core::epub::limits::MAX_BOOK_SCAN_BYTES;
use grimoire_core::epub::reading::{self, MAX_HITS};
use grimoire_core::epub::{
    ChapterStream, EpubError, EpubReader, FixedLayoutKind, LimitKind, LogicalPosition, Package,
    display_label,
};

use super::pictures::Request;
use super::{Chapter, ContentsRow, Landing, Navigation, Target};

pub(super) struct Info {
    pub title: String,
    pub author: String,
    pub paths: Vec<String>,
    pub linear: Vec<bool>,
    pub contents: Vec<ContentsRow>,
    pub package: Box<Package>,
}

impl Info {
    fn from_package(package: &Package, default_title: String) -> Self {
        let manifest: HashMap<&str, &str> = package
            .manifest
            .iter()
            .map(|item| (item.id.as_str(), item.path.as_str()))
            .collect();
        let paths: Vec<_> = package
            .spine
            .iter()
            .map(|entry| {
                manifest
                    .get(entry.idref.as_str())
                    .copied()
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect();
        let mut indices = HashMap::new();
        for (index, path) in paths.iter().enumerate() {
            indices.entry(path.as_str()).or_insert(index);
        }
        let contents = package
            .toc
            .iter()
            .filter_map(|item| {
                let target = match item.path.as_deref() {
                    Some(path) => Some(Target {
                        index: *indices.get(path)?,
                        fragment: item.fragment.clone(),
                    }),
                    None => None,
                };
                let text = reading::short_label(&item.label, 100);
                (!text.is_empty()).then(|| ContentsRow {
                    label: format!("{}{}", "  ".repeat(item.depth.min(4)), text),
                    target,
                })
            })
            .collect();
        let title = package
            .metadata
            .titles
            .first()
            .map_or(default_title, |title| reading::short_label(title, 120));
        let author = package
            .metadata
            .creators
            .iter()
            .take(4)
            .map(|creator| reading::short_label(&creator.name, 80))
            .collect::<Vec<_>>()
            .join(", ");
        Self {
            title: display_label(&title),
            author: display_label(&author),
            paths,
            linear: package.spine.iter().map(|entry| entry.linear).collect(),
            contents,
            package: Box::new(package.clone()),
        }
    }
}

pub(super) enum Event {
    Opened(Result<Box<Info>, EpubError>),
    Chapter(Result<Box<Rendered>, EpubError>),
    Hits(Arc<AtomicBool>, Vec<reading::Hit>, usize),
    Searched(Arc<AtomicBool>, bool, bool),
    PictureSize(Request, crate::epub_image::Size),
    Picture(Request, crate::epub_image::Decoded),
}

enum Work {
    Chapter {
        request: Navigation,
        width: usize,
        rows: usize,
        ready: Receiver<()>,
    },
    Search {
        query: String,
        cancel: Arc<AtomicBool>,
    },
    Picture(Request),
}

pub(super) struct Worker {
    input: SyncSender<Work>,
    pub results: Receiver<Event>,
    closed: Arc<AtomicBool>,
    foreground: Arc<AtomicBool>,
}

impl Worker {
    pub fn spawn(file: File, title: String) -> std::io::Result<Self> {
        let (input, commands) = mpsc::sync_channel(1);
        let (events, results) = mpsc::sync_channel(3);
        let closed = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&closed);
        let foreground = Arc::new(AtomicBool::new(false));
        let requested = Arc::clone(&foreground);
        std::thread::Builder::new()
            .name("epub-reader".into())
            .spawn(move || {
                let mut book = match EpubReader::open(file) {
                    Ok(book) => book,
                    Err(error) => {
                        let _ = events.send(Event::Opened(Err(error)));
                        return;
                    }
                };
                if events
                    .send(Event::Opened(Ok(Box::new(Info::from_package(
                        book.package(),
                        title,
                    )))))
                    .is_err()
                {
                    return;
                }
                let mut scan: Option<Scan> = None;
                let mut current: Option<Current> = None;
                loop {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    let command = if let Some(active) = &mut scan {
                        match commands.try_recv() {
                            Ok(command) => command,
                            Err(TryRecvError::Empty) => {
                                match active.step(&mut book, &events, &stop, &requested) {
                                    Ok(true) => scan = None,
                                    Ok(false) => {}
                                    Err(_) => return,
                                }
                                continue;
                            }
                            Err(TryRecvError::Disconnected) => return,
                        }
                    } else if let Ok(command) = commands.recv() {
                        command
                    } else {
                        return;
                    };
                    match command {
                        Work::Chapter {
                            request,
                            width,
                            rows,
                            ready,
                        } => {
                            // The UI releases the previous window before we allocate its replacement.
                            if ready.recv().is_err() {
                                return;
                            }
                            requested.store(false, Ordering::Relaxed);
                            let deadline = Instant::now() + Duration::from_secs(5);
                            let check = || check(&stop, deadline);
                            let result =
                                render(&mut book, &mut current, request, width, rows, &check);
                            if events.send(Event::Chapter(result.map(Box::new))).is_err() {
                                return;
                            }
                        }
                        Work::Search { query, cancel } => {
                            book.start_scan();
                            scan = Some(Scan {
                                query,
                                cancel,
                                deadline: Instant::now() + Duration::from_secs(30),
                                index: 0,
                                remaining: MAX_HITS,
                                decoded: 0,
                                partial: false,
                            });
                        }
                        Work::Picture(request) => {
                            let deadline = Instant::now() + crate::epub_image::JOB_TIME;
                            let check = || {
                                if request.cancel.load(Ordering::Relaxed)
                                    || requested.load(Ordering::Relaxed)
                                {
                                    return Err(EpubError::Cancelled);
                                }
                                check(&stop, deadline)
                            };
                            let saved = book.decoded_bytes();
                            book.reset_scan();
                            let result = match book.read_image_checked(&request.path, &check) {
                                Ok((bytes, media_type)) => crate::epub_image::decode(
                                    bytes,
                                    media_type,
                                    request.bounds,
                                    || check().is_err(),
                                    |size| {
                                        let _ = events
                                            .try_send(Event::PictureSize(request.clone(), size));
                                    },
                                ),
                                Err(
                                    EpubError::Cancelled
                                    | EpubError::LimitExceeded(LimitKind::ReadingTime),
                                ) => crate::epub_image::Decoded {
                                    transient: true,
                                    ..Default::default()
                                },
                                Err(_) => crate::epub_image::Decoded::default(),
                            };
                            book.resume_scan(saved);
                            if events.send(Event::Picture(request, result)).is_err() {
                                return;
                            }
                        }
                    }
                }
            })?;
        Ok(Self {
            input,
            results,
            closed,
            foreground,
        })
    }

    pub fn load(&self, request: Navigation, width: usize, rows: usize) -> Option<mpsc::Sender<()>> {
        let (start, ready) = mpsc::channel();
        self.foreground.store(true, Ordering::Relaxed);
        if self
            .input
            .try_send(Work::Chapter {
                request,
                width,
                rows,
                ready,
            })
            .is_ok()
        {
            Some(start)
        } else {
            self.foreground.store(false, Ordering::Relaxed);
            None
        }
    }

    pub fn search(&self, query: String, cancel: Arc<AtomicBool>) -> bool {
        self.input.try_send(Work::Search { query, cancel }).is_ok()
    }

    pub fn picture(&self, request: Request) -> bool {
        self.input.try_send(Work::Picture(request)).is_ok()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Relaxed);
    }
}

fn check(stop: &AtomicBool, deadline: Instant) -> Result<(), EpubError> {
    if stop.load(Ordering::Relaxed) {
        return Err(EpubError::Cancelled);
    }
    if Instant::now() >= deadline {
        return Err(EpubError::LimitExceeded(LimitKind::ReadingTime));
    }
    Ok(())
}

struct Current {
    model: Arc<ChapterStream>,
    rows: ChapterRows,
    index: usize,
    note: bool,
    heading: Option<String>,
}

pub(super) struct Rendered {
    pub chapter: Chapter,
    pub top: usize,
    pub notice: Option<String>,
    /// What a Brain capture's saved locator found in this chapter.
    pub source: Option<super::capture::Resolution>,
}

fn render(
    book: &mut EpubReader<File>,
    current: &mut Option<Current>,
    request: Navigation,
    width: usize,
    rows: usize,
    check: &dyn Fn() -> Result<(), EpubError>,
) -> Result<Rendered, EpubError> {
    if let Navigation::Chapter(target, _) = &request
        && current.as_ref().is_none_or(|open| {
            open.index != target.index
                || open.note
                || target
                    .fragment
                    .as_deref()
                    .is_some_and(|id| open.model.notes.iter().any(|note| note.id == id))
        })
    {
        // Only one parsed foreground chapter is retained.
        *current = None;
        book.reset_scan();
        *current = Some(Current::open(book, target, width, check)?);
    }
    let open = current.as_mut().ok_or(EpubError::Cancelled)?;
    if open.rows.measure() != width {
        open.rows = ChapterRows::new(&open.model, width, check)?;
    }
    let model = &open.model;
    let mut notice = None;
    let mut source = None;
    let row = match request {
        Navigation::Row(row) => row,
        Navigation::End => open.rows.len().saturating_sub(rows),
        Navigation::Reflow(Some(pos)) => open.rows.row_for_reflow(model, &pos, check)?.unwrap_or(0),
        Navigation::Reflow(None) => 0,
        Navigation::Chapter(target, landing) => match landing {
            Landing::Start => Some(0),
            Landing::Last(place) | Landing::Bookmark(place) => {
                let row = if let Some(pos) = place.resolve(model) {
                    open.rows.row_for_position(model, &pos, check)?
                } else {
                    None
                };
                if row.is_none() {
                    notice = Some(
                        "Could not find that place. Open Contents or move to the passage again."
                            .into(),
                    );
                }
                row
            }
            Landing::Source(locator) => {
                let found = super::capture::resolve(model, &locator);
                let start = match &found {
                    super::capture::Resolution::Exact { start, .. }
                    | super::capture::Resolution::Recovered { start, .. } => Some(start.clone()),
                    super::capture::Resolution::Unresolved => None,
                };
                source = Some(found);
                match start {
                    Some(start) => open.rows.row_for_position(model, &start, check)?,
                    None => None,
                }
            }
            Landing::Back(place) => {
                if let Some(pos) = place.and_then(|p| p.resolve(model)) {
                    open.rows.row_for_position(model, &pos, check)?
                } else {
                    None
                }
            }
            Landing::Link => match target.fragment {
                Some(id) if !open.note => {
                    let row = if let Some(anchor) = model.ids.get(&id) {
                        open.rows.row_for_anchor(model, anchor, check)?
                    } else {
                        None
                    };
                    if row.is_none() {
                        notice = Some("That link target is missing or ambiguous.".into());
                    }
                    row
                }
                _ => Some(0),
            },
            Landing::Hit(hit) => {
                if let Some(block) = model.blocks.get(hit.block) {
                    open.rows.row_for_position(
                        model,
                        &LogicalPosition {
                            block_index: hit.block,
                            anchor: block.anchor.clone(),
                            byte_offset: hit.range.start,
                        },
                        check,
                    )?
                } else {
                    None
                }
            }
        }
        .unwrap_or(0),
    };
    let row = row.min(open.rows.len().saturating_sub(1));
    let layout = open.rows.window(model, row, rows, check)?;
    let top = row - layout.row_range.start;
    Ok(Rendered {
        chapter: Chapter {
            model: Arc::clone(model),
            layout,
            heading: open.heading.clone(),
            note: open.note,
            total_rows: open.rows.len(),
        },
        top,
        notice,
        source,
    })
}

impl Current {
    fn open(
        book: &mut EpubReader<File>,
        target: &Target,
        width: usize,
        check: &dyn Fn() -> Result<(), EpubError>,
    ) -> Result<Self, EpubError> {
        let mut model = book.read_spine_item_checked(target.index, check)?;
        let heading = reading::heading(&model);
        let note = target.fragment.as_deref().and_then(|id| {
            let anchor = model.ids.get(id)?;
            model
                .notes
                .iter()
                .position(|note| note.id == id && note.anchor == *anchor)
        });
        if let Some(note) = note {
            model.blocks = std::mem::take(&mut model.notes[note].blocks);
            model.layout = FixedLayoutKind::Reflowable;
            model.notes.clear();
        }
        let rows = ChapterRows::new(&model, width, check)?;
        Ok(Self {
            model: Arc::new(model),
            rows,
            index: target.index,
            note: note.is_some(),
            heading,
        })
    }
}

struct Scan {
    query: String,
    cancel: Arc<AtomicBool>,
    deadline: Instant,
    index: usize,
    remaining: usize,
    decoded: u64,
    partial: bool,
}

impl Scan {
    fn step(
        &mut self,
        book: &mut EpubReader<File>,
        events: &SyncSender<Event>,
        stop: &AtomicBool,
        foreground: &AtomicBool,
    ) -> Result<bool, mpsc::SendError<Event>> {
        if self.index == book.package().spine.len() {
            return self.finish(book, events, self.partial, false);
        }
        if self.cancel.load(Ordering::Relaxed)
            || check(stop, self.deadline).is_err()
            || self.decoded > MAX_BOOK_SCAN_BYTES
            || (self.decoded == MAX_BOOK_SCAN_BYTES && !book.has_spine_checkpoint(self.index))
        {
            return self.finish(book, events, true, false);
        }
        let deadline = self.deadline.min(Instant::now() + Duration::from_secs(5));
        // Remember the interruption the read actually saw. The flag can be
        // cleared again (a rejected chapter load) before this step looks at it.
        let interrupted = AtomicBool::new(false);
        let check = || {
            if foreground.load(Ordering::Relaxed) {
                interrupted.store(true, Ordering::Relaxed);
                return Err(EpubError::Cancelled);
            }
            if self.cancel.load(Ordering::Relaxed) {
                return Err(EpubError::Cancelled);
            }
            check(stop, deadline)
        };
        book.resume_scan(self.decoded);
        let result = book.resume_spine_item(self.index, &check);
        self.decoded = book.decoded_bytes();
        if interrupted.load(Ordering::Relaxed) {
            return Ok(false);
        }
        match result {
            Ok(model) => {
                let (hits, end) =
                    reading::scan(&model, &self.query, self.remaining, || check().is_ok());
                if interrupted.load(Ordering::Relaxed) {
                    return Ok(false);
                }
                self.remaining -= hits.len();
                if !hits.is_empty() {
                    events.send(Event::Hits(Arc::clone(&self.cancel), hits, self.index))?;
                }
                if end == reading::ScanEnd::MoreMatches {
                    return self.finish(book, events, self.partial, true);
                }
                self.partial |= end == reading::ScanEnd::Interrupted;
            }
            Err(_) => self.partial = true,
        }
        book.clear_spine_checkpoint();
        self.index += 1;
        Ok(false)
    }

    fn finish(
        &self,
        book: &mut EpubReader<File>,
        events: &SyncSender<Event>,
        partial: bool,
        more: bool,
    ) -> Result<bool, mpsc::SendError<Event>> {
        book.clear_spine_checkpoint();
        events.send(Event::Searched(Arc::clone(&self.cancel), partial, more))?;
        Ok(true)
    }
}
