//! Optional cell-anchored bitmaps in a Wayland frame.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ratatui::layout::Rect;
use wros_graphics::unifont::{CELL_HEIGHT, CELL_WIDTH};

use crate::{PixelSize, shm};

pub const BITMAP_BUDGET: usize = 8 * 1024 * 1024;
static BITMAP_BYTES: AtomicUsize = AtomicUsize::new(0);

pub struct Bitmap {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
}

impl Bitmap {
    pub fn allocate(width: u32, height: u32) -> Option<Self> {
        let length = shm::buffer_bytes(PixelSize { width, height })?;
        if length == 0 || length > Self::available() {
            return None;
        }
        let mut rgba = Vec::new();
        rgba.try_reserve_exact(length).ok()?;
        BITMAP_BYTES
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |bytes| {
                bytes
                    .checked_add(rgba.capacity())
                    .filter(|total| *total <= BITMAP_BUDGET)
            })
            .ok()?;
        rgba.resize(length, 0);
        Some(Self {
            width: width as usize,
            height: height as usize,
            rgba,
        })
    }

    pub fn available() -> usize {
        BITMAP_BUDGET - BITMAP_BYTES.load(Ordering::Relaxed)
    }

    pub fn pixels_mut(&mut self) -> &mut [u8] {
        &mut self.rgba
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width as u32, self.height as u32)
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        BITMAP_BYTES.fetch_sub(self.rgba.capacity(), Ordering::Relaxed);
    }
}

#[derive(Clone)]
pub struct Placement {
    /// Cell coordinate of the left edge of the reserved reading column.
    pub column: u16,
    /// First reserved row, which can be above the visible body when scrolled.
    pub row: i32,
    pub columns: u16,
    pub clip: Rect,
    pub bitmap: Arc<Bitmap>,
}

impl PartialEq for Placement {
    fn eq(&self, other: &Self) -> bool {
        self.column == other.column
            && self.row == other.row
            && self.columns == other.columns
            && self.clip == other.clip
            && Arc::ptr_eq(&self.bitmap, &other.bitmap)
    }
}

/// Composite onto a fresh SHM copy of the cells. The raster stays clean, so a removed
/// image reveals those cells even if Ratatui has no cell updates in their rectangle.
pub(crate) fn composite(placements: &[Placement], size: PixelSize, dst: &mut [u8]) {
    let Some(stride) = shm::stride_bytes(size.width) else {
        return;
    };
    for placement in placements {
        let bitmap = &placement.bitmap;
        let offset = (usize::from(placement.columns) * CELL_WIDTH).saturating_sub(bitmap.width) / 2;
        let x = (usize::from(placement.column) * CELL_WIDTH + offset) as i64;
        let y = i64::from(placement.row) * CELL_HEIGHT as i64;
        let left = x.max(i64::from(placement.clip.x) * CELL_WIDTH as i64);
        let top = y.max(i64::from(placement.clip.y) * CELL_HEIGHT as i64);
        let right = (x + bitmap.width as i64)
            .min(i64::from(placement.clip.right()) * CELL_WIDTH as i64)
            .min(i64::from(size.width));
        let bottom = (y + bitmap.height as i64)
            .min(i64::from(placement.clip.bottom()) * CELL_HEIGHT as i64)
            .min(i64::from(size.height));
        for py in top..bottom {
            let target_row = py as usize * stride;
            let source_row = (py - y) as usize * bitmap.width * 4;
            for px in left..right {
                let target = target_row + px as usize * 4;
                let source = source_row + (px - x) as usize * 4;
                let [r, g, b, a] = bitmap.rgba.as_chunks::<4>().0[source / 4];
                let alpha = u16::from(a);
                for (dest, channel) in dst[target..target + 3].iter_mut().zip([b, g, r]) {
                    *dest = ((u16::from(channel) * alpha + u16::from(*dest) * (255 - alpha) + 127)
                        / 255) as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    // BITMAP_BYTES is process-wide; serialize tests that assert exact budget accounting.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn bitmaps_held_by_frames_still_count_against_the_cache_limit() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let bitmap = Arc::new(Bitmap::allocate(2_000, 1_000).unwrap());
        let frame = Arc::clone(&bitmap);
        drop(bitmap);
        assert!(Bitmap::allocate(1_000, 1_000).is_none());
        drop(frame);
        assert!(Bitmap::allocate(1_000, 1_000).is_some());
        assert_eq!(BITMAP_BYTES.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn checked_pixel_math_and_eight_mib_cap_hold() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert!(Bitmap::allocate(0, 100).is_none());
        assert!(Bitmap::allocate(100, 0).is_none());
        assert!(Bitmap::allocate(u32::MAX, 2).is_none());
        // 2049 * 1024 * 4 = 8,392,704 > 8 MiB (8,388,608)
        assert!(Bitmap::allocate(2_049, 1_024).is_none());

        // Exact 8 MiB (2048 * 1024 * 4 = 8,388,608) fits if capacity == length.
        let full = Bitmap::allocate(2_048, 1_024).unwrap();
        assert_eq!(BITMAP_BYTES.load(Ordering::Relaxed), BITMAP_BUDGET);
        assert_eq!(Bitmap::available(), 0);
        assert!(Bitmap::allocate(1, 1).is_none());
        drop(full);
        assert_eq!(BITMAP_BYTES.load(Ordering::Relaxed), 0);
        assert_eq!(Bitmap::available(), BITMAP_BUDGET);
    }

    #[test]
    fn bitmap_byte_counter_and_eviction_accounting_hold_under_lru_sequence() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(BITMAP_BYTES.load(Ordering::Relaxed), 0);

        struct LruEntry {
            key: (&'static str, &'static str, (u32, u32)),
            bitmap: Arc<Bitmap>,
        }

        // Checks only Bitmap's process-wide byte counter and drop/eviction accounting under a
        // local LRU sequence (does not exercise the reader's Pictures cache).
        let mut cache: VecDeque<LruEntry> = VecDeque::new();
        let make_room =
            |cache: &mut VecDeque<LruEntry>, need_bytes: usize, visible: &[Arc<Bitmap>]| -> bool {
                while Bitmap::available() < need_bytes {
                    let Some(idx) = cache
                        .iter()
                        .position(|e| !visible.iter().any(|v| Arc::ptr_eq(&e.bitmap, v)))
                    else {
                        return false;
                    };
                    cache.remove(idx);
                }
                true
            };

        // Display-sized 1024x512 bitmaps = 2 MiB each (four fit in 8 MiB).
        let sz = (1024, 512);
        let bytes = 1024 * 512 * 4;
        let mut visible: Vec<Arc<Bitmap>> = Vec::new();
        for name in ["fig1.png", "fig2.png", "fig3.png", "fig4.png"] {
            assert!(make_room(&mut cache, bytes, &visible));
            let bmp = Arc::new(Bitmap::allocate(sz.0, sz.1).unwrap());
            cache.push_back(LruEntry {
                key: ("book-a", name, sz),
                bitmap: bmp,
            });
            assert!(BITMAP_BYTES.load(Ordering::Relaxed) <= BITMAP_BUDGET);
        }
        assert_eq!(BITMAP_BYTES.load(Ordering::Relaxed), BITMAP_BUDGET);

        // Pin fig1 (oldest) and fig2 as visible in the current frame; fig3 and fig4 are off-screen.
        visible.push(Arc::clone(&cache[0].bitmap));
        visible.push(Arc::clone(&cache[1].bitmap));

        // Loading fig5 must evict oldest off-screen (fig3), NEVER pinned visible fig1/fig2.
        assert!(make_room(&mut cache, bytes, &visible));
        assert!(cache.iter().any(|e| e.key.1 == "fig1.png"));
        assert!(cache.iter().any(|e| e.key.1 == "fig2.png"));
        assert!(!cache.iter().any(|e| e.key.1 == "fig3.png"));
        let fig5 = Arc::new(Bitmap::allocate(sz.0, sz.1).unwrap());
        cache.push_back(LruEntry {
            key: ("book-a", "fig5.png", sz),
            bitmap: fig5,
        });
        assert_eq!(BITMAP_BYTES.load(Ordering::Relaxed), BITMAP_BUDGET);

        // Reuse: scrolling back to fig4 at the same size hits the cache without new allocation.
        let hit_idx = cache
            .iter()
            .position(|e| e.key == ("book-a", "fig4.png", sz))
            .expect("fig4 should still be cached");
        let reused = cache.remove(hit_idx).unwrap();
        let reused_ptr = Arc::as_ptr(&reused.bitmap);
        cache.push_back(reused);
        assert_eq!(Arc::as_ptr(&cache.back().unwrap().bitmap), reused_ptr);
        assert_eq!(BITMAP_BYTES.load(Ordering::Relaxed), BITMAP_BUDGET);

        // Excess visible pictures (> 8 MiB visible simultaneously): pin all 4 cached bitmaps.
        visible = cache.iter().map(|e| Arc::clone(&e.bitmap)).collect();
        // A 5th visible picture cannot evict any pinned visible bitmap -> stays as text.
        assert!(!make_room(&mut cache, bytes, &visible));
        assert!(Bitmap::allocate(sz.0, sz.1).is_none());
        assert_eq!(BITMAP_BYTES.load(Ordering::Relaxed), BITMAP_BUDGET);

        // Closing the book drops its cache and the presenter drops the last frame's placements.
        cache.clear();
        assert_eq!(BITMAP_BYTES.load(Ordering::Relaxed), BITMAP_BUDGET);
        visible.clear();
        assert_eq!(BITMAP_BYTES.load(Ordering::Relaxed), 0);
        assert_eq!(Bitmap::available(), BITMAP_BUDGET);
    }

    #[test]
    fn picture_clips_to_body_and_composites_over_the_current_cell_pixels() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut bitmap = Bitmap::allocate(8, 32).unwrap();
        for (i, p) in bitmap
            .pixels_mut()
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .enumerate()
        {
            *p = if i < 8 * 16 {
                [255, 0, 0, 255]
            } else {
                [32, 64, 128, 128]
            };
        }
        let placement = Placement {
            column: 1,
            row: 0,
            columns: 1,
            clip: Rect::new(1, 1, 1, 1),
            bitmap: Arc::new(bitmap),
        };
        let size = PixelSize {
            width: 24,
            height: 48,
        };
        let mut cells = [16, 16, 16, 255].repeat(24 * 48);
        composite(&[placement], size, &mut cells);
        for (i, p) in cells.as_chunks::<4>().0.iter().enumerate() {
            let clipped = (8..16).contains(&(i % 24)) && (16..32).contains(&(i / 24));
            assert_eq!(
                *p,
                if clipped {
                    [72, 40, 24, 255]
                } else {
                    [16, 16, 16, 255]
                }
            );
        }
    }
}
