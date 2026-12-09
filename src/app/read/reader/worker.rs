use std::collections::HashMap;
use std::fs::File;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::time::{Duration, Instant};

use grimoire_core::epub::limits::{MAX_BOOK_SCAN_BYTES, MAX_LAYOUT_MEMORY_BYTES};
use grimoire_core::epub::reading::{self, MAX_HITS};
use grimoire_core::epub::{
    ChapterLayout, EpubError, EpubReader, LayoutOptions, LimitKind, Package, display_label,
};

use super::pictures::Request;
use super::{Chapter, ContentsRow, Target};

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
        let indices: HashMap<_, _> = paths
            .iter()
            .enumerate()
            .map(|(index, path)| (path.as_str(), index))
            .collect();
        let contents = package
            .toc
            .iter()
            .filter_map(|item| {
                let index = *indices.get(item.path.as_deref()?)?;
                let text = reading::short_label(&item.label, 100);
                (!text.is_empty()).then(|| ContentsRow {
                    label: format!("{}{}", "  ".repeat(item.depth.min(4)), text),
                    target: Target {
                        index,
                        fragment: item.fragment.clone(),
                    },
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
    Chapter(Result<Box<Chapter>, EpubError>),
    Hits(Arc<AtomicBool>, Vec<reading::Hit>, usize),
    Searched(Arc<AtomicBool>, bool, bool),
    PictureSize(Request, crate::epub_image::Size),
    Picture(Request, crate::epub_image::Decoded),
}

enum Work {
    Chapter {
        target: Target,
        width: usize,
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
                        Work::Chapter { target, width } => {
                            requested.store(false, Ordering::Relaxed);
                            book.reset_scan();
                            let deadline = Instant::now() + Duration::from_secs(5);
                            let result =
                                chapter(&mut book, &target, width, &|| check(&stop, deadline))
                                    .map(Box::new);
                            if events.send(Event::Chapter(result)).is_err() {
                                return;
                            }
                        }
                        Work::Search { query, cancel } => {
                            book.clear_spine_checkpoint();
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
                            let result =
                                book.read_image_checked(&request.path, &check).ok().map_or(
                                    crate::epub_image::Decoded::default(),
                                    |(bytes, media_type)| {
                                        crate::epub_image::decode(
                                            bytes,
                                            media_type,
                                            request.bounds,
                                            || check().is_err(),
                                            |size| {
                                                let _ = events.try_send(Event::PictureSize(
                                                    request.clone(),
                                                    size,
                                                ));
                                            },
                                        )
                                    },
                                );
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

    pub fn load(&self, target: Target, width: usize) -> bool {
        self.foreground.store(true, Ordering::Relaxed);
        if self.input.try_send(Work::Chapter { target, width }).is_ok() {
            true
        } else {
            self.foreground.store(false, Ordering::Relaxed);
            false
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

fn chapter(
    book: &mut EpubReader<File>,
    target: &Target,
    width: usize,
    check: &dyn Fn() -> Result<(), EpubError>,
) -> Result<Chapter, EpubError> {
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
        model.layout = grimoire_core::epub::FixedLayoutKind::Reflowable;
        model.notes.clear();
    }
    check()?;
    let layout = layout(&model, width)?;
    check()?;
    Ok(Chapter {
        model,
        layout,
        heading,
        note: note.is_some(),
    })
}

fn layout(
    model: &grimoire_core::epub::ChapterStream,
    width: usize,
) -> Result<ChapterLayout, EpubError> {
    let mut options = LayoutOptions::for_width(width);
    options.default_figure_height = 0;
    options.max_memory_bytes = MAX_LAYOUT_MEMORY_BYTES / 2;
    ChapterLayout::layout_chapter(model, options)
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
            || self.decoded >= MAX_BOOK_SCAN_BYTES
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
                let (hits, overflow) =
                    reading::scan(&model, &self.query, self.remaining, || check().is_ok());
                if interrupted.load(Ordering::Relaxed) {
                    return Ok(false);
                }
                self.remaining -= hits.len();
                if !hits.is_empty() {
                    events.send(Event::Hits(Arc::clone(&self.cancel), hits, self.index))?;
                }
                if overflow {
                    return self.finish(book, events, self.partial, true);
                }
                // The section was fully scanned and its hits sent. A foreground
                // request arriving now is not a reason to call the search partial.
                let stopped = check().is_err();
                self.partial |= stopped && !interrupted.load(Ordering::Relaxed);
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
