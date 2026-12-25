//! What the app and `wros-page` say to each other: little-endian words, then bytes.

use std::io::{self, Read, Write};

pub const VERSION: u32 = 1;
/// The chapter as Typst. The answer is where everything stands.
pub const LAY_OUT: u32 = 1;
/// Part of a page. The answer is its pixels, RGBA.
pub const DRAW: u32 = 2;
/// A picture for the chapters to come: how long its name is, how long its file
/// is, then both. The answer is empty.
pub const PICTURE: u32 = 3;

/// Everything went well, or: Typst can't read the chapter (the answer is why),
/// or: what was asked for isn't there.
pub const FINE: u32 = 0;
pub const UNREADABLE: u32 = 1;
pub const REFUSED: u32 = 2;

pub const MAX_SOURCE: usize = 8 * 1024 * 1024;
pub const MAX_NAME: usize = 64;
pub const MAX_PICTURE: usize = 20 * 1024 * 1024;
pub const MAX_PAGES: usize = 4096;
pub const MAX_LETTERS: usize = 1_500_000;
pub const MAX_SAYS: usize = 1024;
/// The side of a picture. A screen's worth is far less.
pub const MAX_SIDE: u32 = 4096;
pub const MAX_PIXELS: usize = 4 * 1024 * 1024;

/// `VERSION`, what is asked, and five numbers.
pub type Ask = [u32; 7];
/// `VERSION`, what was asked, how it went, how many bytes follow, and how much
/// memory the helper takes by now, in KiB.
pub type Told = [u32; 5];

/// A piece of the page with letters on it. Lengths in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Letter {
    pub page: u32,
    /// Where its string starts in the Typst source.
    pub piece: u32,
    /// Its bytes in that string, as it reads.
    pub from: u32,
    pub len: u32,
    pub x: f32,
    pub baseline: f32,
    pub width: f32,
    pub size: f32,
}

pub const LETTER_WORDS: usize = 8;

impl Letter {
    pub fn words(self) -> [u32; LETTER_WORDS] {
        [
            self.page,
            self.piece,
            self.from,
            self.len,
            self.x.to_bits(),
            self.baseline.to_bits(),
            self.width.to_bits(),
            self.size.to_bits(),
        ]
    }

    pub fn from_words(words: [u32; LETTER_WORDS]) -> Option<Letter> {
        let [page, piece, from, len, x, baseline, width, size] = words;
        let [x, baseline, width, size] = [x, baseline, width, size].map(f32::from_bits);
        let sane = |n: f32| n.is_finite() && n.abs() < 1_000_000.0;
        ([x, baseline, width, size].into_iter().all(sane) && size >= 0.0).then_some(Letter {
            page,
            piece,
            from,
            len,
            x,
            baseline,
            width,
            size,
        })
    }
}

pub fn read_words<const N: usize>(from: &mut impl Read) -> io::Result<[u32; N]> {
    let mut words = [0; N];
    for word in &mut words {
        let mut bytes = [0; 4];
        from.read_exact(&mut bytes)?;
        *word = u32::from_le_bytes(bytes);
    }
    Ok(words)
}

pub fn write_words(to: &mut impl Write, words: &[u32]) -> io::Result<()> {
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    to.write_all(&bytes)
}
