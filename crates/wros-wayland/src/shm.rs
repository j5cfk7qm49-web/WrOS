//! Double-buffered `wl_shm` pixel packing and Unifont cell geometry helpers.

use crate::{CellPos, CellSize, PixelSize};
use wros_graphics::{
    Pixels,
    unifont::{CELL_HEIGHT, CELL_WIDTH},
};

/// Number of SHM buffers per surface (double buffering).
pub const BUFFER_COUNT: usize = 2;

/// Bytes per pixel for `WL_SHM_FORMAT_XRGB8888`.
pub const BYTES_PER_PIXEL: usize = 4;

/// Compute the Unifont cell grid that fits inside `pixels`, clamping to at least 1x1.
pub fn cells_for_pixels(pixels: PixelSize) -> CellSize {
    let cols = (pixels.width as usize / CELL_WIDTH).max(1);
    let rows = (pixels.height as usize / CELL_HEIGHT).max(1);
    CellSize {
        columns: u16::try_from(cols).unwrap_or(u16::MAX),
        rows: u16::try_from(rows).unwrap_or(u16::MAX),
    }
}

/// Map surface-local pixel coordinates to a clamped zero-based cell position.
pub fn pixel_to_cell(x: f64, y: f64, cells: CellSize) -> CellPos {
    let max_col = cells.columns.saturating_sub(1);
    let max_row = cells.rows.saturating_sub(1);
    if !x.is_finite() || !y.is_finite() {
        return CellPos { column: 0, row: 0 };
    }
    let px = x.max(0.0) as usize;
    let py = y.max(0.0) as usize;
    let col = u16::try_from(px / CELL_WIDTH)
        .unwrap_or(max_col)
        .min(max_col);
    let row = u16::try_from(py / CELL_HEIGHT)
        .unwrap_or(max_row)
        .min(max_row);
    CellPos { column: col, row }
}

/// Stride in bytes for one row of `XRGB8888` pixels.
pub fn stride_bytes(width: u32) -> Option<usize> {
    usize::try_from(width).ok()?.checked_mul(BYTES_PER_PIXEL)
}

/// Byte size of one `XRGB8888` frame buffer.
pub fn buffer_bytes(pixels: PixelSize) -> Option<usize> {
    stride_bytes(pixels.width)?.checked_mul(usize::try_from(pixels.height).ok()?)
}

/// Pack `wros_graphics::Pixels` RGB24 data into a little-endian `XRGB8888` destination slice.
/// Any area outside the rendered grid is filled with opaque black (`0xff00_0000`).
pub fn blit_pixels_xrgb8888(pixels: &Pixels, dst_size: PixelSize, dst: &mut [u8]) -> bool {
    let Some(dst_stride) = stride_bytes(dst_size.width) else {
        return false;
    };
    let Some(needed) = buffer_bytes(dst_size) else {
        return false;
    };
    if dst.len() < needed {
        return false;
    }

    let src = &pixels.rgb_pixmap;
    let src_w = src.width();
    let src_h = src.height();
    let src_data = src.data();
    let dst_w = dst_size.width as usize;
    let dst_h = dst_size.height as usize;

    for chunk in dst[..needed].as_chunks_mut::<BYTES_PER_PIXEL>().0 {
        chunk.copy_from_slice(&[0, 0, 0, 0xff]);
    }

    let copy_w = src_w.min(dst_w);
    let copy_h = src_h.min(dst_h);
    for y in 0..copy_h {
        let src_row = y * src_w * 3;
        let dst_row = y * dst_stride;
        for x in 0..copy_w {
            let si = src_row + x * 3;
            let di = dst_row + x * 4;
            if si + 2 < src_data.len() && di + 3 < dst.len() {
                dst[di] = src_data[si + 2];
                dst[di + 1] = src_data[si + 1];
                dst[di + 2] = src_data[si];
                dst[di + 3] = 0xff;
            }
        }
    }
    true
}

/// Make these cells fully see-through in an `ARGB8888` frame, whose colours are premultiplied.
pub fn clear_cells(cells: &[CellPos], size: PixelSize, dst: &mut [u8]) {
    let Some(stride) = stride_bytes(size.width).filter(|stride| *stride != 0) else {
        return;
    };
    for cell in cells {
        let from = usize::from(cell.column) * CELL_WIDTH * BYTES_PER_PIXEL;
        let to = (from + CELL_WIDTH * BYTES_PER_PIXEL).min(stride);
        let top = usize::from(cell.row) * CELL_HEIGHT;
        for row in dst
            .chunks_exact_mut(stride)
            .take(size.height as usize)
            .skip(top)
            .take(CELL_HEIGHT)
        {
            if let Some(pixels) = row.get_mut(from..to) {
                pixels.fill(0);
            }
        }
    }
}

/// Repeat each Unifont pixel by the output's integer scale, preserving hard glyph edges.
#[cfg(target_os = "linux")]
pub(crate) fn blit_pixels_scaled(
    pixels: &Pixels,
    size: PixelSize,
    scale: u32,
    dst: &mut [u8],
) -> bool {
    if scale == 1 {
        return blit_pixels_xrgb8888(pixels, size, dst);
    }
    let Some(stride) = stride_bytes(size.width) else {
        return false;
    };
    if scale == 0 || stride == 0 || buffer_bytes(size).is_none_or(|bytes| bytes != dst.len()) {
        return false;
    }
    let raster = &pixels.rgb_pixmap;
    let scale = scale as usize;
    for (y, row) in dst.chunks_exact_mut(stride).enumerate() {
        for (x, pixel) in row
            .as_chunks_mut::<BYTES_PER_PIXEL>()
            .0
            .iter_mut()
            .enumerate()
        {
            let (x, y) = (x / scale, y / scale);
            let rgb = if x < raster.width() && y < raster.height() {
                let index = 3 * (y * raster.width() + x);
                &raster.data()[index..index + 3]
            } else {
                &[0, 0, 0]
            };
            pixel.copy_from_slice(&[rgb[2], rgb[1], rgb[0], 0xff]);
        }
    }
    true
}

/// Availability of one slot in a 2-buffer `wl_shm` ring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotState {
    Free,
    InFlight,
}

/// Tracks which of a surface's two `wl_shm` buffers may be written next.
/// Never overwrites a buffer the compositor has not released.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BufferRing {
    slots: [SlotState; BUFFER_COUNT],
    next_preferred: usize,
}

impl Default for BufferRing {
    fn default() -> Self {
        Self::new()
    }
}

impl BufferRing {
    pub fn new() -> Self {
        Self {
            slots: [SlotState::Free; BUFFER_COUNT],
            next_preferred: 0,
        }
    }

    /// Claim a free buffer slot, marking it `InFlight`. Returns `None` if both
    /// buffers are still held by the compositor.
    pub fn acquire(&mut self) -> Option<usize> {
        for offset in 0..BUFFER_COUNT {
            let idx = (self.next_preferred + offset) % BUFFER_COUNT;
            if self.slots[idx] == SlotState::Free {
                self.slots[idx] = SlotState::InFlight;
                self.next_preferred = (idx + 1) % BUFFER_COUNT;
                return Some(idx);
            }
        }
        None
    }

    /// Mark a slot free after receiving `wl_buffer.release`.
    pub fn release(&mut self, index: usize) {
        if let Some(slot) = self.slots.get_mut(index) {
            *slot = SlotState::Free;
        }
    }

    pub fn state(&self, index: usize) -> Option<SlotState> {
        self.slots.get(index).copied()
    }

    pub fn in_flight_count(&self) -> usize {
        self.slots
            .iter()
            .filter(|state| **state == SlotState::InFlight)
            .count()
    }
}
