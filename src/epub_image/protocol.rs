//! Wire fields and dimensional checks shared by the app and the decoder.
use std::io::{self, Read, Write};
pub const MAX_EDGE: u32 = 8192;
const MAX_SOURCE_PIXELS: u32 = 8_000_000;
/// GIF (cropped frame 0) and WebP (VP8L lossless / VP8 lossy) decoders in
/// `image` 0.25 allocate a second full-frame buffer alongside the caller's
/// output buffer (`8 bytes/px` peak). Capping those codecs at 3.5 million
/// source pixels keeps peak scratch at ~26.7 MiB, leaving ~5.3 MiB of headroom
/// inside the worker's 32 MiB `RLIMIT_DATA` budget.
pub const MAX_DOUBLE_BUFFERED_PIXELS: u32 = 3_500_000;
pub const MAX_OUTPUT_PIXELS: u32 = 2_000_000;
pub const SCRATCH: usize = 32 * 1024 * 1024;
/// Measured table and runtime heap overhead for double-buffered GIF/WebP
/// decoding inside the worker's 32 MiB `RLIMIT_DATA` budget (LZW/Huffman
/// tables, internal decoder state, and allocator overhead).
pub const DOUBLE_BUFFERED_OVERHEAD: usize = 4 * 1024 * 1024;
pub type Size = (u32, u32);

pub fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "unreadable EPUB picture")
}

pub fn source_pixels_for_format(code: u32, (width, height): Size) -> Option<u32> {
    let pixels = width.checked_mul(height)?;
    let limit = match code {
        3 | 4 => MAX_DOUBLE_BUFFERED_PIXELS,
        _ => MAX_SOURCE_PIXELS,
    };
    (width <= MAX_EDGE && height <= MAX_EDGE && (1..=limit).contains(&pixels)).then_some(pixels)
}

/// Checks dimensional/pixel limits and, for double-buffered codecs (GIF and
/// WebP), verifies that `8 * source_pixels + input_len + DOUBLE_BUFFERED_OVERHEAD`
/// fits within `SCRATCH` so large compressed inputs near the pixel cap are
/// refused cleanly instead of hitting the worker's `RLIMIT_DATA` limit.
pub fn fits_scratch(code: u32, size: Size, input_len: usize) -> bool {
    let Some(pixels) = source_pixels_for_format(code, size) else {
        return false;
    };
    match code {
        3 | 4 => (pixels as usize)
            .checked_mul(8)
            .and_then(|buffers| buffers.checked_add(input_len))
            .and_then(|total| total.checked_add(DOUBLE_BUFFERED_OVERHEAD))
            .is_some_and(|total| total <= SCRATCH),
        _ => true,
    }
}

/// Largest proportional result fitting the box and the pixel cap, without enlargement.
pub fn fit(source: Size, bounds: Size) -> Size {
    let (w, h) = source;
    let (wide, long, short) = if w >= h { (true, w, h) } else { (false, h, w) };
    let dimensions = |edge: u32| {
        let cross = (short * edge / long).max(1);
        if wide { (edge, cross) } else { (cross, edge) }
    };
    let (mut low, mut high) = (1, long);
    while low < high {
        let edge = (low + high).div_ceil(2);
        let (x, y) = dimensions(edge);
        if x <= bounds.0 && y <= bounds.1 && x * y <= MAX_OUTPUT_PIXELS {
            low = edge;
        } else {
            high = edge - 1;
        }
    }
    dimensions(low)
}

pub fn words<const N: usize>(reader: &mut impl Read) -> io::Result<[u32; N]> {
    let mut result = [0; N];
    for word in &mut result {
        let mut bytes = [0; 4];
        reader.read_exact(&mut bytes)?;
        *word = u32::from_le_bytes(bytes);
    }
    Ok(result)
}

pub fn write_words(writer: &mut impl Write, words: &[u32]) -> io::Result<()> {
    for word in words {
        writer.write_all(&word.to_le_bytes())?;
    }
    Ok(())
}
