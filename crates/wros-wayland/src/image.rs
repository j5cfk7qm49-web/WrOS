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

    #[test]
    fn bitmaps_held_by_frames_still_count_against_the_cache_limit() {
        let bitmap = Arc::new(Bitmap::allocate(2_000, 1_000).unwrap());
        let frame = Arc::clone(&bitmap);
        drop(bitmap);
        assert!(Bitmap::allocate(1_000, 1_000).is_none());
        drop(frame);
        assert!(Bitmap::allocate(1_000, 1_000).is_some());
    }

    #[test]
    fn picture_clips_to_body_and_composites_over_the_current_cell_pixels() {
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
