//! Private protocol. Words are little-endian; tile bytes are BGRA.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;

pub const VERSION: u32 = 2;
pub const OPEN: u32 = 0;
pub const PAGE: u32 = 1;
pub const TEXT: u32 = 2;
pub const TILE: u32 = 3;
pub const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_PAGES: u32 = u16::MAX as u32;
pub const MAX_LABEL_BYTES: usize = 1024;
pub const MAX_CHARS: usize = 65_536;
pub const GLYPH_BYTES: usize = 28;
const MAX_POINT: f32 = 10_000_000.0;
const MAX_PAGE_PIXELS: u32 = 1_048_576;
const MAX_TILE_EDGE: u32 = 512;
pub const GENERATED: u32 = 1;
pub const HAS_BOUNDS: u32 = 2;
pub const PAGE_IMAGES: u32 = 1;
pub const PAGE_OTHER_CONTENT: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Failure {
    Unavailable = 1,
    InvalidFile = 2,
    Password = 3,
    Limit = 4,
    InvalidPage = 5,
    Text = 6,
    Render = 7,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub bottom: f32,
    pub right: f32,
    pub top: f32,
}

impl Rect {
    pub fn from_words(words: [u32; 4]) -> Self {
        let [left, bottom, right, top] = words.map(f32::from_bits);
        Self {
            left,
            bottom,
            right,
            top,
        }
    }

    pub fn words(self) -> [u32; 4] {
        [self.left, self.bottom, self.right, self.top].map(f32::to_bits)
    }

    pub fn valid(self) -> bool {
        [self.left, self.bottom, self.right, self.top]
            .into_iter()
            .all(|v| v.abs() <= MAX_POINT)
            && self.left <= self.right
            && self.bottom <= self.top
    }

    pub fn has_area(self) -> bool {
        self.valid() && self.left < self.right && self.bottom < self.top
    }

    pub fn intersects(self, other: Self) -> bool {
        self.left <= other.right
            && self.right >= other.left
            && self.bottom <= other.top
            && self.top >= other.bottom
    }
}

pub fn valid_dimension(points: f32) -> bool {
    points > 0.0 && points <= 2.0 * MAX_POINT
}

pub fn retained_char(value: char, generated: bool) -> bool {
    value == '\u{2}' || (generated && matches!(value, '\r' | '\n')) || !value.is_control()
}

/// Pixel coordinates have a top-left origin on the rotated, cropped page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    pub page_width: u32,
    pub page_height: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Tile {
    pub fn byte_len(self) -> Option<usize> {
        if !(1..=MAX_TILE_EDGE).contains(&self.width)
            || !(1..=MAX_TILE_EDGE).contains(&self.height)
            || self.page_width > MAX_PAGE_PIXELS
            || self.page_height > MAX_PAGE_PIXELS
            || self.x.checked_add(self.width)? > self.page_width
            || self.y.checked_add(self.height)? > self.page_height
        {
            return None;
        }
        Some((self.width * self.height * 4) as usize)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Request {
    Page(u32),
    Text(u32),
    Tile(u32, Tile),
}

impl Request {
    pub fn words(self) -> [u32; 9] {
        match self {
            Self::Page(index) => [VERSION, PAGE, index, 0, 0, 0, 0, 0, 0],
            Self::Text(index) => [VERSION, TEXT, index, 0, 0, 0, 0, 0, 0],
            Self::Tile(index, tile) => [
                VERSION,
                TILE,
                index,
                tile.page_width,
                tile.page_height,
                tile.x,
                tile.y,
                tile.width,
                tile.height,
            ],
        }
    }

    pub fn from_words(words: [u32; 9]) -> io::Result<Self> {
        Ok(match words {
            [VERSION, PAGE, index, 0, 0, 0, 0, 0, 0] => Self::Page(index),
            [VERSION, TEXT, index, 0, 0, 0, 0, 0, 0] => Self::Text(index),
            [
                VERSION,
                TILE,
                index,
                page_width,
                page_height,
                x,
                y,
                width,
                height,
            ] => Self::Tile(
                index,
                Tile {
                    page_width,
                    page_height,
                    x,
                    y,
                    width,
                    height,
                },
            ),
            _ => return Err(io::ErrorKind::InvalidData.into()),
        })
    }
}

pub fn file_len(file: &File) -> Result<u64, Failure> {
    // SAFETY: file owns a live descriptor. F_GETFL requires no additional argument.
    let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
    if flags < 0 || flags & (libc::O_ACCMODE | libc::O_PATH) != libc::O_RDONLY {
        return Err(Failure::InvalidFile);
    }
    let meta = file.metadata().map_err(|_| Failure::InvalidFile)?;
    if !meta.is_file() || meta.len() == 0 {
        return Err(Failure::InvalidFile);
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(Failure::Limit);
    }
    Ok(meta.len())
}

pub fn read_words<const N: usize>(reader: &mut impl Read) -> io::Result<[u32; N]> {
    let mut words = [0; N];
    for word in &mut words {
        let mut bytes = [0; 4];
        reader.read_exact(&mut bytes)?;
        *word = u32::from_le_bytes(bytes);
    }
    Ok(words)
}

pub fn write_words(writer: &mut impl Write, words: &[u32]) -> io::Result<()> {
    for word in words {
        writer.write_all(&word.to_le_bytes())?;
    }
    Ok(())
}
