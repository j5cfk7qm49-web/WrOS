//! Visible-only EPUB picture scheduling and the reader's bitmap cache.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use grimoire_core::epub::{FigureBox, FixedLayoutKind, layout::READER_LAYOUT_BYTES};
use ratatui::layout::Rect;
use wros_graphics::unifont::{CELL_HEIGHT, CELL_WIDTH};
use wros_wayland::image::{Bitmap, Placement};

use crate::epub_image::{Decoded, MAX_OUTPUT_PIXELS, Size, fit};

use super::{Chapter, Worker, to_u16};

const RECENT: usize = 256;
const SETTLE: Duration = Duration::from_millis(100);
const TRANSIENT_RETRY: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub(super) struct Request {
    pub path: String,
    pub bounds: Size,
    pub cancel: Arc<AtomicBool>,
}

struct Entry {
    path: String,
    bitmap: Arc<Bitmap>,
}

struct Probe {
    path: String,
    source: Option<Size>,
    failed_at: Option<Size>,
    retry_after: Option<Instant>,
}

// There is one open book. Dropping it releases its cache, and the presenter
// releases the last frame at the next flush. All Arc owners share the same cap.
#[derive(Default)]
pub(super) struct Pictures {
    cache: VecDeque<Entry>,
    probes: VecDeque<Probe>,
    pending: Option<Request>,
    geometry: Option<(Rect, Instant)>,
    reflow: bool,
}

impl Pictures {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
            || self
                .geometry
                .is_some_and(|(_, since)| since.elapsed() < SETTLE)
    }

    pub fn cancel(&mut self) {
        if let Some(job) = self.pending.take() {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }

    pub fn new_chapter(&mut self) {
        self.reflow = true;
        for probe in &mut self.probes {
            probe.retry_after = None;
        }
    }

    pub fn complete(&mut self, job: Request, result: Decoded) {
        if !self
            .pending
            .as_ref()
            .is_some_and(|pending| Arc::ptr_eq(&pending.cancel, &job.cancel))
        {
            return;
        }
        self.pending = None;
        let failed_at = (result.bitmap.is_none() && !result.cache_full && !result.transient)
            .then_some(job.bounds);
        let retry_after =
            (result.bitmap.is_none() && result.transient).then(|| Instant::now() + TRANSIENT_RETRY);
        let source = result.source.or_else(|| self.source(&job.path));
        self.remember(Probe {
            path: job.path.clone(),
            source,
            failed_at,
            retry_after,
        });
        if let Some(bitmap) = result.bitmap {
            if self.cache.len() == RECENT {
                self.cache.pop_front();
            }
            self.cache.push_back(Entry {
                path: job.path,
                bitmap: Arc::new(bitmap),
            });
        }
    }

    pub fn probe(&mut self, job: &Request, source: Size) {
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| Arc::ptr_eq(&pending.cancel, &job.cancel))
        {
            self.remember(Probe {
                path: job.path.clone(),
                source: Some(source),
                failed_at: None,
                retry_after: None,
            });
        }
    }

    fn remember(&mut self, probe: Probe) {
        self.reflow |= self.source(&probe.path) != probe.source
            || self.failed_at(&probe.path) != probe.failed_at
            || self.probes.len() == RECENT;
        self.probes.retain(|old| old.path != probe.path);
        if self.probes.len() == RECENT {
            self.probes.pop_front();
        }
        self.probes.push_back(probe);
    }

    fn source(&self, path: &str) -> Option<Size> {
        self.probes.iter().find(|p| p.path == path)?.source
    }

    fn failed_at(&self, path: &str) -> Option<Size> {
        self.probes.iter().find(|p| p.path == path)?.failed_at
    }

    fn retry_after(&self, path: &str) -> Option<Instant> {
        self.probes.iter().find(|p| p.path == path)?.retry_after
    }

    pub fn frame(
        &mut self,
        chapter: &mut Chapter,
        top: &mut usize,
        body: Rect,
        pin_end: bool,
        layer: &mut Vec<Placement>,
        worker: Option<&Worker>,
    ) {
        if matches!(chapter.model.layout, FixedLayoutKind::FixedText) {
            self.cancel();
            return;
        }
        if self.geometry.is_none_or(|(rect, _)| rect != body) {
            self.geometry = Some((body, Instant::now()));
            self.cancel();
            self.reflow = true;
            for probe in &mut self.probes {
                probe.retry_after = None;
            }
        }
        let fixed_page = matches!(
            chapter.model.layout,
            FixedLayoutKind::SinglePicturePage { .. }
        );
        let measure = if fixed_page {
            body.width
        } else {
            to_u16(chapter.layout.measure)
        };
        let clip = Rect::new(
            body.x + body.width.saturating_sub(measure) / 2,
            body.y,
            measure.min(body.width),
            body.height,
        );
        let spare = if fixed_page {
            chapter.layout.lines.len().saturating_sub(
                chapter
                    .layout
                    .figures
                    .first()
                    .map_or(0, |figure| figure.height),
            )
        } else {
            0
        };
        let bounds = (
            u32::from(clip.width) * u32::from(to_u16(CELL_WIDTH)),
            u32::from(clip.height.saturating_sub(to_u16(spare)).max(1))
                * u32::from(to_u16(CELL_HEIGHT)),
        );
        if clip.is_empty() {
            self.cancel();
            return;
        }

        if std::mem::take(&mut self.reflow) {
            for index in 0..chapter.layout.figures.len() {
                let path = chapter.layout.figures[index].image_path.as_deref();
                let failed = path.is_some_and(|path| self.failed_at(path) == Some(bounds));
                let size = if failed {
                    None
                } else {
                    path.and_then(|path| self.source(path))
                };
                let height = size.map_or(0, |size| {
                    (fit(size, bounds).1 as usize).div_ceil(CELL_HEIGHT)
                });
                chapter
                    .layout
                    .resize_figure(index, height, top, READER_LAYOUT_BYTES);
            }
        }
        if pin_end {
            *top = chapter
                .layout
                .lines
                .len()
                .saturating_sub(usize::from(body.height));
        }
        let visible = |figure: &&FigureBox| {
            figure.start_line < *top + usize::from(body.height)
                && figure.start_line + figure.height.max(1) > *top
                // A known image must fit the chapter's layout memory budget.
                && (figure.height > 0 || figure.image_path.as_deref().is_some_and(|path| self.source(path).is_none()))
        };
        let visible: Vec<_> = chapter.layout.figures.iter().filter(visible).collect();
        if worker.is_none()
            || self.pending.as_ref().is_some_and(|job| {
                !visible
                    .iter()
                    .any(|figure| figure.image_path.as_deref() == Some(job.path.as_str()))
            })
        {
            self.cancel();
        }
        let Some(worker) = worker else { return };
        let mut missing = Vec::new();
        for figure in visible.iter().copied() {
            let Some(path) = &figure.image_path else {
                continue;
            };
            let want = self.source(path).map(|size| fit(size, bounds));
            if let Some(index) = self
                .cache
                .iter()
                .position(|entry| &entry.path == path && Some(entry.bitmap.size()) == want)
            {
                let Some(entry) = self.cache.remove(index) else {
                    continue;
                };
                layer.push(Placement::centered(
                    clip.x,
                    i32::from(body.y) + i32::from(to_u16(figure.start_line))
                        - i32::from(to_u16(*top)),
                    clip.width,
                    clip,
                    Arc::clone(&entry.bitmap),
                ));
                self.cache.push_back(entry);
            } else if !self.probes.iter().any(|p| {
                &p.path == path
                    && p.failed_at
                        .is_some_and(|failed| failed == bounds || p.source.is_none())
            }) {
                missing.push((path, want));
            }
        }
        if !missing.is_empty()
            && self.pending.is_none()
            && self
                .geometry
                .is_some_and(|(_, since)| since.elapsed() >= SETTLE)
            && let Some(path) = self.select_candidate(&missing, layer, Instant::now())
        {
            let job = Request {
                path,
                bounds,
                cancel: Arc::new(AtomicBool::new(false)),
            };
            if worker.picture(job.clone()) {
                self.pending = Some(job);
            }
        }
    }
}

impl Pictures {
    /// Free cached bitmaps until a picture of the wanted size fits. A picture
    /// of unknown size is probed first: the worker reports its dimensions, and
    /// the bitmap cap is enforced when it allocates, so nothing is estimated here.
    fn select_candidate(
        &mut self,
        missing: &[(&String, Option<Size>)],
        layer: &[Placement],
        now: Instant,
    ) -> Option<String> {
        // Schedule first-attempt pictures before retries so repeated timeouts
        // on earlier pictures cannot crowd out a later visible picture.
        for retries in [false, true] {
            for &(path, want) in missing {
                let retry_until = self.retry_after(path);
                if retry_until.is_some() != retries {
                    continue;
                }
                if retry_until.is_some_and(|until| now < until) {
                    continue;
                }
                if !self.make_room(want, layer) {
                    continue;
                }
                return Some(path.clone());
            }
        }
        None
    }

    fn make_room(&mut self, want: Option<Size>, layer: &[Placement]) -> bool {
        let Some((w, h)) = want else {
            return true;
        };
        let bytes = w.saturating_mul(h).min(MAX_OUTPUT_PIXELS) as usize * 4;
        while Bitmap::available() < bytes {
            let Some(index) = self.cache.iter().position(|entry| {
                !layer.iter().any(|placement| {
                    placement
                        .bitmap()
                        .is_some_and(|bitmap| Arc::ptr_eq(&entry.bitmap, bitmap))
                })
            }) else {
                return false;
            };
            self.cache.remove(index);
        }
        true
    }
}

impl Drop for Pictures {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_of_unknown_size_is_probed_without_a_size_estimate() {
        let mut pictures = Pictures::default();
        assert!(pictures.make_room(None, &[]));
    }

    #[test]
    fn a_retired_picture_reply_cannot_populate_the_new_frame() {
        let _guard = crate::app::read::BITMAP_BUDGET_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut pictures = Pictures::default();
        let job = Request {
            path: "bank.png".into(),
            bounds: (600, 400),
            cancel: Arc::new(AtomicBool::new(false)),
        };
        pictures.pending = Some(job.clone());
        pictures.cancel();
        assert!(job.cancel.load(Ordering::Relaxed));
        pictures.probe(&job, (440, 200));
        pictures.complete(
            job,
            Decoded {
                source: Some((440, 200)),
                bitmap: Bitmap::allocate(440, 200),
                cache_full: false,
                transient: false,
            },
        );
        assert!(pictures.probes.is_empty());
        assert!(pictures.cache.is_empty());
    }

    #[test]
    fn rc36_cr214_047_failed_decode_after_probe_triggers_reflow() {
        let mut pictures = Pictures::default();
        let job = Request {
            path: "broken.png".into(),
            bounds: (600, 400),
            cancel: Arc::new(AtomicBool::new(false)),
        };
        pictures.pending = Some(job.clone());
        pictures.probe(&job, (440, 200));
        pictures.reflow = false;
        pictures.complete(
            job,
            Decoded {
                source: Some((440, 200)),
                bitmap: None,
                cache_full: false,
                transient: false,
            },
        );
        assert!(
            pictures.reflow,
            "failed decode after a size probe must trigger reflow to collapse blank rows"
        );
        assert_eq!(pictures.failed_at("broken.png"), Some((600, 400)));
    }

    #[test]
    fn rc36_cr214_031_small_picture_fits_when_larger_picture_cannot_make_room() {
        let _guard = crate::app::read::BITMAP_BUDGET_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut pictures = Pictures::default();
        // Pin most of the 8 MiB bitmap budget in a visible placement (1024x2000x4 = 8,192,000 B),
        // leaving ~192 KiB: too small for a 300x300 (360 KiB) picture, enough for 16x16 (1 KiB).
        let held = Arc::new(Bitmap::allocate(1024, 2000).expect("allocate held bitmap"));
        pictures.cache.push_back(Entry {
            path: "pinned.png".into(),
            bitmap: Arc::clone(&held),
        });
        let layer = vec![Placement::centered(
            0,
            0,
            80,
            Rect::new(0, 0, 80, 24),
            Arc::clone(&held),
        )];
        let large = String::from("large.png");
        let small = String::from("small.png");
        let missing = vec![(&large, Some((300, 300))), (&small, Some((16, 16)))];
        assert!(
            !pictures.make_room(Some((300, 300)), &layer),
            "large picture must not fit while pinned placement holds the budget"
        );
        assert_eq!(
            pictures.select_candidate(&missing, &layer, Instant::now()),
            Some(small),
            "scheduler must skip the over-budget first candidate and pick the smaller picture"
        );
    }

    #[test]
    fn cr259_4955345464_transient_timeout_does_not_starve_later_picture() {
        let mut pictures = Pictures::default();
        let slow_path = String::from("slow.png");
        let fast_path = String::from("fast.png");
        let job = Request {
            path: slow_path.clone(),
            bounds: (600, 400),
            cancel: Arc::new(AtomicBool::new(false)),
        };
        pictures.pending = Some(job.clone());
        pictures.complete(
            job,
            Decoded {
                source: None,
                bitmap: None,
                cache_full: false,
                transient: true,
            },
        );
        assert_eq!(pictures.failed_at("slow.png"), None);
        let missing = vec![(&slow_path, None), (&fast_path, None)];
        assert_eq!(
            pictures.select_candidate(&missing, &[], Instant::now()),
            Some(fast_path.clone()),
            "later visible picture must be scheduled while timed-out picture backs off"
        );
        assert_eq!(
            pictures.select_candidate(
                &[(&slow_path, None)],
                &[],
                Instant::now() + TRANSIENT_RETRY + Duration::from_millis(1),
            ),
            Some(slow_path),
            "timed-out picture must remain retryable once its backoff expires"
        );
    }

    #[test]
    fn cr259_6385627282_arch_first_attempts_run_before_expired_retries() {
        let mut pictures = Pictures::default();
        let slow_a = String::from("slow_a.png");
        let fresh_b = String::from("fresh_b.png");
        let job = Request {
            path: slow_a.clone(),
            bounds: (600, 400),
            cancel: Arc::new(AtomicBool::new(false)),
        };
        pictures.pending = Some(job.clone());
        pictures.complete(
            job,
            Decoded {
                source: None,
                bitmap: None,
                cache_full: false,
                transient: true,
            },
        );
        // Even after slow_a's retry cooldown has expired, fresh_b must be tried first.
        let after_cooldown = Instant::now() + TRANSIENT_RETRY + Duration::from_secs(1);
        let missing = vec![(&slow_a, None), (&fresh_b, None)];
        assert_eq!(
            pictures.select_candidate(&missing, &[], after_cooldown),
            Some(fresh_b),
            "first-attempt picture must run ahead of an expired retry"
        );
    }
}
