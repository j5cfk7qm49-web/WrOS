//! Optional cell-anchored bitmaps, pixel-positioned tiles, and translucent overlays in a Wayland frame.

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

    /// One pixel, RGBA, if there is one there.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        let (x, y) = (x as usize, y as usize);
        let at = (x < self.width && y < self.height).then(|| y * self.width + x)?;
        self.rgba.as_chunks::<4>().0.get(at).copied()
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
pub enum PlacementKind {
    /// Cell-anchored bitmap centered horizontally inside `columns` cells.
    Centered {
        /// Cell coordinate of the left edge of the reserved reading column.
        column: u16,
        /// First reserved row, which can be above the visible body when scrolled.
        row: i32,
        columns: u16,
        bitmap: Arc<Bitmap>,
    },
    /// Pixel-positioned bitmap (for clipped PDF page tiles).
    Tile { x: i32, y: i32, bitmap: Arc<Bitmap> },
    /// Translucent RGBA rectangle composited over cells and tiles (for page overlays).
    Tint {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        rgba: [u8; 4],
    },
}

impl PartialEq for PlacementKind {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Centered {
                    column: c1,
                    row: r1,
                    columns: w1,
                    bitmap: b1,
                },
                Self::Centered {
                    column: c2,
                    row: r2,
                    columns: w2,
                    bitmap: b2,
                },
            ) => c1 == c2 && r1 == r2 && w1 == w2 && Arc::ptr_eq(b1, b2),
            (
                Self::Tile {
                    x: x1,
                    y: y1,
                    bitmap: b1,
                },
                Self::Tile {
                    x: x2,
                    y: y2,
                    bitmap: b2,
                },
            ) => x1 == x2 && y1 == y2 && Arc::ptr_eq(b1, b2),
            (
                Self::Tint {
                    x: x1,
                    y: y1,
                    width: w1,
                    height: h1,
                    rgba: a1,
                },
                Self::Tint {
                    x: x2,
                    y: y2,
                    width: w2,
                    height: h2,
                    rgba: a2,
                },
            ) => x1 == x2 && y1 == y2 && w1 == w2 && h1 == h2 && a1 == a2,
            _ => false,
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct Placement {
    pub clip: Rect,
    pub kind: PlacementKind,
}

impl Placement {
    pub fn centered(column: u16, row: i32, columns: u16, clip: Rect, bitmap: Arc<Bitmap>) -> Self {
        Self {
            clip,
            kind: PlacementKind::Centered {
                column,
                row,
                columns,
                bitmap,
            },
        }
    }

    pub fn tile(x: i32, y: i32, clip: Rect, bitmap: Arc<Bitmap>) -> Self {
        Self {
            clip,
            kind: PlacementKind::Tile { x, y, bitmap },
        }
    }

    pub fn tint(x: i32, y: i32, width: u32, height: u32, rgba: [u8; 4], clip: Rect) -> Self {
        Self {
            clip,
            kind: PlacementKind::Tint {
                x,
                y,
                width,
                height,
                rgba,
            },
        }
    }

    pub fn bitmap(&self) -> Option<&Arc<Bitmap>> {
        match &self.kind {
            PlacementKind::Centered { bitmap, .. } | PlacementKind::Tile { bitmap, .. } => {
                Some(bitmap)
            }
            PlacementKind::Tint { .. } => None,
        }
    }
}

fn clip_bounds(
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    clip: Rect,
    size: PixelSize,
) -> (i64, i64, i64, i64) {
    let left = x.max(i64::from(clip.x) * CELL_WIDTH as i64).max(0);
    let top = y.max(i64::from(clip.y) * CELL_HEIGHT as i64).max(0);
    let right = (x + width)
        .min(i64::from(clip.right()) * CELL_WIDTH as i64)
        .min(i64::from(size.width));
    let bottom = (y + height)
        .min(i64::from(clip.bottom()) * CELL_HEIGHT as i64)
        .min(i64::from(size.height));
    (left, top, right, bottom)
}

fn blend_pixel(dst: &mut [u8], rgba: [u8; 4]) {
    let [r, g, b, a] = rgba;
    if a == 255 {
        dst[0] = b;
        dst[1] = g;
        dst[2] = r;
        return;
    }
    if a == 0 {
        return;
    }
    let alpha = u16::from(a);
    for (dest, channel) in dst[..3].iter_mut().zip([b, g, r]) {
        *dest = ((u16::from(channel) * alpha + u16::from(*dest) * (255 - alpha) + 127) / 255) as u8;
    }
}

fn composite_bitmap(
    x: i64,
    y: i64,
    bitmap: &Bitmap,
    clip: Rect,
    size: PixelSize,
    stride: usize,
    dst: &mut [u8],
) {
    let (left, top, right, bottom) =
        clip_bounds(x, y, bitmap.width as i64, bitmap.height as i64, clip, size);
    let src_pixels = bitmap.rgba.as_chunks::<4>().0;
    for py in top..bottom {
        let target_row = py as usize * stride;
        let source_row = (py - y) as usize * bitmap.width;
        for px in left..right {
            let target = target_row + px as usize * 4;
            let rgba = src_pixels[source_row + (px - x) as usize];
            blend_pixel(&mut dst[target..target + 4], rgba);
        }
    }
}

/// Composite onto a fresh SHM copy of the cells. The raster stays clean, so a removed
/// image reveals those cells even if Ratatui has no cell updates in their rectangle.
pub(crate) fn composite(placements: &[Placement], size: PixelSize, dst: &mut [u8]) {
    let Some(stride) = shm::stride_bytes(size.width) else {
        return;
    };
    for placement in placements {
        match &placement.kind {
            PlacementKind::Centered {
                column,
                row,
                columns,
                bitmap,
            } => {
                let offset = (usize::from(*columns) * CELL_WIDTH).saturating_sub(bitmap.width) / 2;
                let x = (usize::from(*column) * CELL_WIDTH + offset) as i64;
                let y = i64::from(*row) * CELL_HEIGHT as i64;
                composite_bitmap(x, y, bitmap, placement.clip, size, stride, dst);
            }
            PlacementKind::Tile { x, y, bitmap } => {
                composite_bitmap(
                    i64::from(*x),
                    i64::from(*y),
                    bitmap,
                    placement.clip,
                    size,
                    stride,
                    dst,
                );
            }
            PlacementKind::Tint {
                x,
                y,
                width,
                height,
                rgba,
            } => {
                let (left, top, right, bottom) = clip_bounds(
                    i64::from(*x),
                    i64::from(*y),
                    i64::from(*width),
                    i64::from(*height),
                    placement.clip,
                    size,
                );
                for py in top..bottom {
                    let target_row = py as usize * stride;
                    for px in left..right {
                        let target = target_row + px as usize * 4;
                        blend_pixel(&mut dst[target..target + 4], *rgba);
                    }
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
        let placement = Placement::centered(1, 0, 1, Rect::new(1, 1, 1, 1), Arc::new(bitmap));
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

    #[test]
    fn pixel_tile_and_translucent_tint_clip_to_viewport() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut bitmap = Bitmap::allocate(10, 10).unwrap();
        for p in bitmap.pixels_mut().as_chunks_mut::<4>().0.iter_mut() {
            *p = [200, 100, 50, 255];
        }
        let clip = Rect::new(1, 1, 1, 1); // pixels x: 8..16, y: 16..32
        let tile = Placement::tile(4, 12, clip, Arc::new(bitmap));
        let tint = Placement::tint(10, 18, 10, 4, [0, 0, 255, 128], clip);
        let size = PixelSize {
            width: 24,
            height: 48,
        };
        let mut cells = [10, 10, 10, 255].repeat(24 * 48);
        composite(&[tile, tint], size, &mut cells);

        let pixel = |x: usize, y: usize| cells.as_chunks::<4>().0[y * 24 + x];
        // Outside clip (x=7, y=16): untouched background
        assert_eq!(pixel(7, 16), [10, 10, 10, 255]);
        // Inside clip & tile, outside tint (x=8, y=16): opaque tile in BGRA
        assert_eq!(pixel(8, 16), [50, 100, 200, 255]);
        // Inside clip, tile, and tint (x=10, y=18): blue tint blended over tile
        let expected_b = ((255u16 * 128 + 50 * 127 + 127) / 255) as u8;
        let expected_g = ((100u16 * 127 + 127) / 255) as u8;
        let expected_r = ((200u16 * 127 + 127) / 255) as u8;
        assert_eq!(pixel(10, 18), [expected_b, expected_g, expected_r, 255]);
        // Past clip right edge (x=16, y=18): untouched even though tint extends to x=20
        assert_eq!(pixel(16, 18), [10, 10, 10, 255]);
    }
}
