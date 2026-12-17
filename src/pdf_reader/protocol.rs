//! Private protocol. Words are little-endian; tile bytes are BGRA.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;

use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 2;
pub const OPEN: u32 = 0;
pub const PAGE: u32 = 1;
pub const TEXT: u32 = 2;
pub const TILE: u32 = 3;
pub const METADATA: u32 = 4;
pub const PAGE_HAS_TEXT: u32 = 5;
pub const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_PAGES: u32 = u16::MAX as u32;
pub const MAX_LABEL_BYTES: usize = 1024;
pub const MAX_CHARS: usize = 65_536;
pub const GLYPH_BYTES: usize = 28;
pub const MAX_METADATA_BYTES: usize = 64 * 1024;
pub const MAX_METADATA_FIELD_BYTES: usize = 4096;
pub const MAX_METADATA_LIST: usize = 64;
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

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InfoMetadata {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    pub creation_date: Option<String>,
    pub mod_date: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct XmpMetadata {
    pub title: Option<String>,
    pub creators: Vec<String>,
    pub publisher: Option<String>,
    pub date: Option<String>,
    pub create_date: Option<String>,
    pub doi: Option<String>,
    pub isbn: Option<String>,
    pub container: Option<String>,
    pub edition: Option<String>,
    pub identifiers: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShortenedMetadata {
    pub reply: bool,
    pub info_subject: bool,
    pub info_keywords: bool,
    pub xmp_doi: bool,
    pub xmp_isbn: bool,
    pub xmp_identifiers: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DocumentMetadata {
    pub info: InfoMetadata,
    pub xmp: XmpMetadata,
    pub image_only: bool,
    pub shortened: ShortenedMetadata,
}

pub fn is_forbidden_metadata_char(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch,
            '\u{061C}'
                | '\u{200B}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{206F}'
                | '\u{FEFF}'
        )
}

impl DocumentMetadata {
    pub fn valid(&self) -> bool {
        let ok = |value: &str| {
            !value.is_empty()
                && value.len() <= MAX_METADATA_FIELD_BYTES
                && !value.chars().any(is_forbidden_metadata_char)
        };
        let opt = |field: &Option<String>| field.as_deref().is_none_or(ok);
        opt(&self.info.title)
            && opt(&self.info.author)
            && opt(&self.info.subject)
            && opt(&self.info.keywords)
            && opt(&self.info.creator)
            && opt(&self.info.producer)
            && opt(&self.info.creation_date)
            && opt(&self.info.mod_date)
            && opt(&self.xmp.title)
            && self.xmp.creators.len() <= MAX_METADATA_LIST
            && self.xmp.creators.iter().all(|v| ok(v))
            && opt(&self.xmp.publisher)
            && opt(&self.xmp.date)
            && opt(&self.xmp.create_date)
            && opt(&self.xmp.doi)
            && opt(&self.xmp.isbn)
            && opt(&self.xmp.container)
            && opt(&self.xmp.edition)
            && self.xmp.identifiers.len() <= MAX_METADATA_LIST
            && self.xmp.identifiers.iter().all(|v| ok(v))
    }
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
    Metadata,
    PageHasText(u32),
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
            Self::Metadata => [VERSION, METADATA, 0, 0, 0, 0, 0, 0, 0],
            Self::PageHasText(index) => [VERSION, PAGE_HAS_TEXT, index, 0, 0, 0, 0, 0, 0],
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
            [VERSION, METADATA, 0, 0, 0, 0, 0, 0, 0] => Self::Metadata,
            [VERSION, PAGE_HAS_TEXT, index, 0, 0, 0, 0, 0, 0] => Self::PageHasText(index),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rc36_i246_8() {
        let mut accented = DocumentMetadata::default();
        accented.info.title = Some("L'Étranger — Café & naïve résumé".to_string());
        accented.xmp.title = Some("Über die Pflichten".to_string());
        assert!(accented.valid());

        let mut bidi_override = DocumentMetadata::default();
        bidi_override.info.title = Some("Safe\u{202E}fdp.exe".to_string());
        assert!(!bidi_override.valid());

        let mut xmp_bidi = DocumentMetadata::default();
        xmp_bidi.xmp.creators.push("Jane\u{2066}Doe".to_string());
        assert!(!xmp_bidi.valid());
    }
}
