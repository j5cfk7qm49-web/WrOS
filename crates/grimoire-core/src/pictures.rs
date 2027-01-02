//! Pictures in a scene. One stands on a line of its own, `![words](pictures/map.png)`:
//! the file is in the project, and the words are printed under it. Anything else
//! that looks like a picture is text, and stays as it's typed.

use anyhow::{Context, Result, bail};
use std::path::{Component, Path, PathBuf};

/// Where the pictures a writer puts in are kept, inside the project.
pub const FOLDER: &str = "pictures";
/// The biggest file taken. A photo from a phone is well under it.
pub const MAX_BYTES: u64 = 20 * 1024 * 1024;
/// More dots than this and it can't be shown on a small laptop.
pub const MAX_DOTS: u64 = 60_000_000;
/// The signs that would end the picture's words, or turn into something else.
pub const NOT_IN_WORDS: [char; 6] = ['[', ']', '*', '_', '\\', '%'];

/// A line that is a picture and nothing more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Alone<'a> {
    pub words: &'a str,
    pub file: &'a str,
}

/// The picture on this line, if that's all there is on it. The same signs that
/// [`crate::typst_text`] reads. A picture on the web isn't one: nothing here
/// fetches it.
pub fn alone(line: &str) -> Option<Alone<'_>> {
    let inside = line.trim().strip_prefix("![")?.strip_suffix(')')?;
    let (words, file) = inside.split_once("](")?;
    let good = !words.contains(NOT_IN_WORDS)
        && !file.is_empty()
        && !file.contains(|c: char| c.is_whitespace() || "()<>\\".contains(c))
        // Those would begin a comment.
        && !file.contains("%%")
        && !file.contains("://");
    good.then_some(Alone { words, file })
}

/// The line for the picture `file`, with `words` under it.
pub fn line(words: &str, file: &str) -> String {
    format!("![{}]({file})", words.trim())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Jpeg,
    Png,
}

impl Kind {
    pub fn ext(self) -> &'static str {
        match self {
            Kind::Jpeg => "jpg",
            Kind::Png => "png",
        }
    }

    pub fn media(self) -> &'static str {
        match self {
            Kind::Jpeg => "image/jpeg",
            Kind::Png => "image/png",
        }
    }
}

/// What the start of a file says about the picture in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    pub kind: Kind,
    /// As it is seen, so after `turn`.
    pub width: u32,
    pub height: u32,
    /// Quarter turns to the right that a camera asks for.
    pub turn: u8,
}

/// Read them. None if it's no JPEG or PNG, or a broken one.
pub fn facts(bytes: &[u8]) -> Option<Facts> {
    let found = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        if bytes.get(8..16)? != b"\0\0\0\x0dIHDR" {
            return None;
        }
        let side = |at: usize| {
            let four = bytes.get(at..at + 4)?;
            Some(u32::from_be_bytes(four.try_into().ok()?))
        };
        Facts {
            kind: Kind::Png,
            width: side(16)?,
            height: side(20)?,
            turn: 0,
        }
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        jpeg(bytes)?
    } else {
        return None;
    };
    (found.width > 0 && found.height > 0).then_some(found)
}

fn two(bytes: &[u8], at: usize) -> Option<usize> {
    let two = bytes.get(at..at + 2)?;
    Some(usize::from(u16::from_be_bytes([two[0], two[1]])))
}

/// A JPEG is a row of parts, each with its length. One of them has the size.
fn jpeg(bytes: &[u8]) -> Option<Facts> {
    let mut at = 2;
    let mut turn = 0;
    loop {
        // Any number of FF may stand before a part.
        while *bytes.get(at)? == 0xFF && *bytes.get(at + 1)? == 0xFF {
            at += 1;
        }
        if *bytes.get(at)? != 0xFF {
            return None;
        }
        let part = *bytes.get(at + 1)?;
        at += 2;
        match part {
            // These have nothing after them.
            0x01 | 0xD0..=0xD8 => continue,
            // The picture itself, or its end, before any size.
            0xD9 | 0xDA => return None,
            _ => {}
        }
        let len = two(bytes, at)?;
        if len < 2 {
            return None;
        }
        match part {
            0xC0..=0xCF if !matches!(part, 0xC4 | 0xC8 | 0xCC) => {
                let (height, width) = (two(bytes, at + 3)? as u32, two(bytes, at + 5)? as u32);
                let on_its_side = turn % 2 == 1;
                return Some(Facts {
                    kind: Kind::Jpeg,
                    width: if on_its_side { height } else { width },
                    height: if on_its_side { width } else { height },
                    turn,
                });
            }
            0xE1 => {
                if let Some(asked) = bytes.get(at + 2..at + len).and_then(camera_turn) {
                    turn = asked;
                }
            }
            _ => {}
        }
        at += len;
    }
}

/// Is the file there to its end? One that was cut short still says how big its
/// picture is.
fn whole(bytes: &[u8], kind: Kind) -> bool {
    let whole = match kind {
        Kind::Jpeg => whole_jpeg(bytes),
        Kind::Png => whole_png(bytes),
    };
    whole == Some(true)
}

fn png_scan_passes(bytes: &[u8]) -> Option<[(u64, u64); 7]> {
    let number = |at| {
        Some(u64::from(u32::from_be_bytes(
            bytes.get(at..at + 4)?.try_into().ok()?,
        )))
    };
    let (width, height) = (number(16)?, number(20)?);
    let depth = u64::from(*bytes.get(24)?);
    let channels = match (*bytes.get(25)?, depth) {
        (0, 1 | 2 | 4 | 8 | 16) | (3, 1 | 2 | 4 | 8) => 1,
        (2, 8 | 16) => 3,
        (4, 8 | 16) => 2,
        (6, 8 | 16) => 4,
        _ => return None,
    };
    let passes: &[(u64, u64, u64, u64)] = match bytes.get(26..29)? {
        [0, 0, 0] => &[(0, 0, 1, 1)],
        [0, 0, 1] => &[
            (0, 0, 8, 8),
            (4, 0, 8, 8),
            (0, 4, 4, 8),
            (2, 0, 4, 4),
            (0, 2, 2, 4),
            (1, 0, 2, 2),
            (0, 1, 1, 2),
        ],
        _ => return None,
    };
    let mut scans = [(0, 0); 7];
    for (&(x, y, dx, dy), scan) in passes.iter().zip(&mut scans) {
        let w = width.saturating_sub(x).div_ceil(dx);
        let h = height.saturating_sub(y).div_ceil(dy);
        if w > 0 && h > 0 {
            *scan = (1 + (w * channels * depth).div_ceil(8), h);
        }
    }
    Some(scans)
}

/// Every row starts with a filter byte, including the rows of each Adam7 pass.
fn valid_filters(scans: &[(u64, u64); 7], start: u64, block: &[u8]) -> bool {
    let end = start + block.len() as u64;
    let mut pass = 0;
    for &(stride, rows) in scans.iter().filter(|&&(_, rows)| rows != 0) {
        let next = pass + stride * rows;
        let first = pass + start.saturating_sub(pass).div_ceil(stride) * stride;
        for at in (first..end.min(next)).step_by(stride as usize) {
            if block[(at - start) as usize] > 4 {
                return false;
            }
        }
        pass = next;
    }
    true
}

/// A PNG is a row of parts too, and the last one is called IEND.
fn whole_png(bytes: &[u8]) -> Option<bool> {
    let mut at = 8;
    let scans = png_scan_passes(bytes)?;
    let expected: u64 = scans.iter().map(|(stride, rows)| stride * rows).sum();
    use flate2::{Decompress, FlushDecompress, Status};
    let mut stream = Decompress::new(true);
    let mut block = [0; 8192];
    let mut picture = false;
    let mut pixels = false;
    let mut palette = false;
    let indexed = bytes[25] == 3;
    loop {
        let len = u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?);
        let name = bytes.get(at + 4..at + 8)?;
        // The length, the name, what is in it, and four bytes to check it by.
        let next = at.checked_add(12)?.checked_add(len as usize)?;
        let checksum = next - 4;
        let part = bytes.get(at + 4..checksum)?;
        let want = u32::from_be_bytes(bytes.get(checksum..next)?.try_into().ok()?);
        let mut crc = flate2::Crc::new();
        crc.update(part);
        let known = match name {
            b"IHDR" => at == 8,
            b"PLTE" | b"IDAT" | b"IEND" => true,
            _ => name[0].is_ascii_lowercase(),
        };
        if !known || crc.sum() != want {
            return None;
        }
        if name == b"PLTE" {
            let colours = len / 3;
            if pixels
                || palette
                || colours == 0
                || colours > 256
                || !len.is_multiple_of(3)
                || indexed && colours > 1 << bytes[24]
            {
                return None;
            }
            palette = true;
        }
        if name == b"IEND" {
            return Some(picture && len == 0);
        }
        if name == b"IDAT" {
            if indexed && !palette {
                return None;
            }
            pixels = true;
            let mut input = &part[4..];
            let mut full = false;
            while (!input.is_empty() || full) && !picture {
                let before = stream.total_in();
                let out = stream.total_out();
                let status = stream
                    .decompress(input, &mut block, FlushDecompress::None)
                    .ok()?;
                let produced = (stream.total_out() - out) as usize;
                if stream.total_out() > expected || !valid_filters(&scans, out, &block[..produced])
                {
                    return None;
                }
                let used = (stream.total_in() - before) as usize;
                full = produced == block.len();
                if used == 0 && stream.total_out() == out {
                    if input.is_empty() {
                        break;
                    }
                    return None;
                }
                input = &input[used..];
                if status == Status::StreamEnd {
                    if stream.total_out() != expected {
                        return None;
                    }
                    // Any bytes after it are nothing to a reader of pictures.
                    picture = true;
                }
            }
        }
        at = next;
    }
}

/// The picture itself stands between the parts of a JPEG. An FF in it has a 0
/// after it, so any other FF begins a part, up to the one that is the end.
fn whole_jpeg(bytes: &[u8]) -> Option<bool> {
    let mut at = 2;
    let mut scan = false;
    let mut picture = false;
    loop {
        let rest = bytes.get(at..)?;
        let count = rest
            .windows(2)
            .position(|w| w[0] == 0xFF && !matches!(w[1], 0 | 0xFF))?;
        picture |= scan && rest[..count].iter().any(|&b| b != 0xff);
        at += count;
        let part = bytes[at + 1];
        at += 2;
        match part {
            0x01 | 0xD0..=0xD8 => {}
            0xD9 => {
                if !picture {
                    return Some(false);
                }
                use zune_core::bytestream::ZCursor;
                use zune_core::options::{DecoderOptions, JpegScale};
                // Validate the whole scan, holding only a small preview.
                let options = DecoderOptions::default()
                    .set_strict_mode(true)
                    // As long as a JPEG can be. `facts` counts the dots.
                    .set_max_width(usize::from(u16::MAX))
                    .set_max_height(usize::from(u16::MAX))
                    .jpeg_set_scale(JpegScale::Eighth);
                let mut decoder =
                    zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), options);
                return Some(decoder.decode().is_ok());
            }
            _ => {
                scan = part == 0xDA;
                at += two(bytes, at)?;
            }
        }
    }
}

/// How a camera was held, from its EXIF part. Mirrored pictures stay as they are.
fn camera_turn(part: &[u8]) -> Option<u8> {
    let tiff = part.strip_prefix(b"Exif\0\0")?;
    let little = match tiff.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let short = |at: usize| {
        let b: [u8; 2] = tiff.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    };
    let long = |at: usize| {
        let b: [u8; 4] = tiff.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        } as usize)
    };
    let list = long(4)?;
    let entries = usize::from(short(list)?);
    (0..entries.min(512))
        .map(|i| list + 2 + 12 * i)
        .find(|&at| short(at) == Some(0x0112))
        .and_then(|at| match short(at + 8)? {
            3 => Some(2),
            6 => Some(1),
            8 => Some(3),
            _ => Some(0),
        })
}

/// A picture as it is in its file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub facts: Facts,
    pub bytes: Vec<u8>,
}

impl Facts {
    /// Its size on paper in points: 150 dots to the inch, and never more than
    /// `width` and `height`.
    pub fn fit(&self, width: f64, height: f64) -> (f64, f64) {
        let (w, h) = (f64::from(self.width), f64::from(self.height));
        let scale = (72.0 / 150.0_f64).min(width / w).min(height / h);
        (w * scale, h * scale)
    }

    pub fn dots(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }
}

impl Picture {
    /// [`Facts::fit`].
    pub fn fit(&self, width: f64, height: f64) -> (f64, f64) {
        self.facts.fit(width, height)
    }
}

/// Where `file` is, if it's in the project: no way out of it, and no links.
pub fn place(root: &Path, file: &str) -> Option<PathBuf> {
    let inside = Path::new(file);
    if file.is_empty()
        || file.contains('\\')
        || !inside
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    let at = root.join(inside);
    let facts = std::fs::symlink_metadata(&at).ok()?;
    if !facts.is_file() {
        return None;
    }
    let root = root.canonicalize().ok()?;
    at.canonicalize().ok()?.starts_with(root).then_some(at)
}

/// Read a picture, wherever it is. The error is for the writer.
pub fn read(at: &Path) -> Result<Picture> {
    use std::io::Read;
    let name = at.file_name().unwrap_or_default().to_string_lossy();
    // Opening a pipe would wait for whoever writes in it.
    if std::fs::metadata(at).is_ok_and(|m| !m.is_file()) {
        bail!("{name} isn't a file");
    }
    let file = std::fs::File::open(at).with_context(|| format!("couldn't read {name}"))?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("couldn't read {name}"))?;
    if bytes.len() as u64 > MAX_BYTES {
        bail!("{name} is over {} MB", MAX_BYTES / 1024 / 1024);
    }
    let Some(facts) = facts(&bytes) else {
        bail!("{name} isn't a JPEG or a PNG");
    };
    if facts.dots() > MAX_DOTS {
        bail!("{name} has too many dots. Save a smaller copy of it");
    }
    if !whole(&bytes, facts.kind) {
        bail!("{name} is cut off or damaged. Copy it again, or save it again in another program");
    }
    Ok(Picture { facts, bytes })
}

#[cfg(test)]
thread_local! {
    pub(crate) static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The picture a scene names.
pub fn open(root: &Path, file: &str) -> Result<Picture> {
    #[cfg(test)]
    READS.set(READS.get() + 1);
    match place(root, file) {
        Some(at) => read(&at),
        None => bail!("the picture {file} isn't in the project"),
    }
}

/// Put the picture at `from` in the project, and say what a scene calls it. One
/// that's in the project already stays where it is. Nothing is overwritten.
pub fn bring(root: &Path, from: &Path) -> Result<String> {
    let picture = read(from)?;
    if let Some(inside) = already_in(root, from) {
        return Ok(inside);
    }
    let folder = root.join(FOLDER);
    let existing = std::fs::symlink_metadata(&folder);
    #[cfg(test)]
    if RACING_FOLDER.take() {
        std::fs::create_dir(&folder)?;
    }
    match existing {
        Ok(there) if !there.is_dir() => {
            bail!("the project's {FOLDER} folder is a link or a file, so WrOS can't use it")
        }
        Ok(_) => {}
        Err(_) => std::fs::create_dir(&folder)
            .or_else(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists
                    && std::fs::symlink_metadata(&folder)?.is_dir()
                {
                    Ok(())
                } else {
                    Err(e)
                }
            })
            .with_context(|| format!("couldn't make the {FOLDER} folder"))?,
    }
    let stem = crate::names::stem(&from.file_stem().unwrap_or_default().to_string_lossy());
    let ext = picture.facts.kind.ext();
    // Another window can be putting one in under a name that differs only by
    // capitals. Without a turn the name is still never one that's taken.
    let _turn = crate::recovery::take_turn(root).ok();
    for n in 1..10_000 {
        let name = match n {
            1 => format!("{stem}.{ext}"),
            n => format!("{stem}-{n}.{ext}"),
        };
        let to = folder.join(&name);
        let free = match std::fs::symlink_metadata(&to) {
            Ok(_) => false,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                crate::names::clash(&folder, &name, None).is_none()
            }
            Err(e) => {
                return Err(e).with_context(|| format!("couldn't look in the {FOLDER} folder"));
            }
        };
        if free {
            let put = put_new(&to, &picture.bytes);
            if put.with_context(|| format!("couldn't put {name} in the project"))? {
                return Ok(format!("{FOLDER}/{name}"));
            }
        }
        // The same picture again is the one that's there, also when it came
        // only a moment ago.
        use std::io::Read;
        let size = picture.bytes.len() as u64;
        if std::fs::symlink_metadata(&to).is_ok_and(|there| there.is_file() && there.len() == size)
            && std::fs::File::open(&to).is_ok_and(|file| {
                let mut bytes = Vec::new();
                file.take(size + 1).read_to_end(&mut bytes).is_ok() && bytes == picture.bytes
            })
        {
            return Ok(format!("{FOLDER}/{name}"));
        }
    }
    bail!("there are too many pictures called {stem}")
}

/// Write a new file. False when something took its name in the meantime (a sync,
/// or another window): that stays as it is.
pub(crate) fn put_new(to: &Path, bytes: &[u8]) -> Result<bool> {
    let staged = crate::atomic::stage(to, bytes)?;
    match crate::atomic::publish_new(&staged, to) {
        Ok(()) => {
            crate::atomic::sync_parent(to);
            Ok(true)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&staged);
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                Ok(false)
            } else {
                Err(e.into())
            }
        }
    }
}

/// What a scene calls the file at `from`, if the project has it and its name can
/// stand in the text. If it can't, a copy gets a simpler name.
fn already_in(root: &Path, from: &Path) -> Option<String> {
    let said = relative_file(root, from)?;
    (!said.starts_with('.') && alone(&line("", &said)).is_some()).then_some(said)
}

/// The resolved file's name in the project, suitable for saving with the project.
pub(crate) fn relative_file(root: &Path, from: &Path) -> Option<String> {
    let (root, from) = (root.canonicalize().ok()?, from.canonicalize().ok()?);
    let inside = from.strip_prefix(&root).ok()?;
    let parts: Option<Vec<&str>> = inside
        .components()
        .map(|c| c.as_os_str().to_str())
        .collect();
    let said = parts?.join("/");
    (!said.is_empty()).then_some(said)
}

#[cfg(test)]
pub(crate) mod samples {
    /// A PNG of one colour, that any decoder can read.
    pub fn png(width: u32, height: u32) -> Vec<u8> {
        let mut raw = Vec::new();
        for _ in 0..height {
            raw.push(0);
            raw.extend((0..width).flat_map(|_| [40u8, 90, 140]));
        }
        png_from_rows(width, height, 0, &raw)
    }

    pub(super) fn png_from_rows(width: u32, height: u32, interlace: u8, raw: &[u8]) -> Vec<u8> {
        // Stored, not packed: a zlib stream of plain blocks.
        let mut packed = vec![0x78, 0x01];
        let blocks: Vec<&[u8]> = raw.chunks(65_535).collect();
        for (i, block) in blocks.iter().enumerate() {
            packed.push(u8::from(i + 1 == blocks.len()));
            let len = block.len() as u16;
            packed.extend(len.to_le_bytes());
            packed.extend((!len).to_le_bytes());
            packed.extend(*block);
        }
        let (mut a, mut b) = (1u32, 0u32);
        for &byte in raw {
            a = (a + u32::from(byte)) % 65_521;
            b = (b + a) % 65_521;
        }
        packed.extend(((b << 16) | a).to_be_bytes());

        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut part = |name: &[u8; 4], data: &[u8]| {
            out.extend((data.len() as u32).to_be_bytes());
            let mut said = name.to_vec();
            said.extend(data);
            let mut crc = u32::MAX;
            for &byte in &said {
                crc ^= u32::from(byte);
                for _ in 0..8 {
                    crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
                }
            }
            out.extend(&said);
            out.extend((!crc).to_be_bytes());
        };
        let mut head = Vec::new();
        head.extend(width.to_be_bytes());
        head.extend(height.to_be_bytes());
        head.extend([8, 2, 0, 0, interlace]);
        part(b"IHDR", &head);
        part(b"IDAT", &packed);
        part(b"IEND", &[]);
        out
    }

    /// A JPEG of one grey, that any decoder can read, held as a camera says.
    pub fn jpeg(width: u16, height: u16, held: u16) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
        let mut exif = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".to_vec();
        exif.extend(held.to_be_bytes());
        exif.extend([0; 6]);
        out.extend((exif.len() as u16 + 2).to_be_bytes());
        out.extend(exif);
        out.extend([0xFF, 0xFF, 0xC0, 0, 11, 8]);
        out.extend(height.to_be_bytes());
        out.extend(width.to_be_bytes());
        out.extend([1, 1, 0x11, 0]);
        out.extend([0xFF, 0xDB, 0, 67, 0]);
        out.extend([1; 64]);
        // One code of one bit in each table: "the same as before", and "no more here".
        for table in [0, 0x10] {
            out.extend([0xFF, 0xC4, 0, 20, table, 1]);
            out.extend([0; 16]);
        }
        out.extend([0xFF, 0xDA, 0, 8, 1, 1, 0, 0, 63, 0]);
        let bits = usize::from(width.div_ceil(8)) * usize::from(height.div_ceil(8)) * 2;
        out.extend(vec![0; bits / 8]);
        if !bits.is_multiple_of(8) {
            out.push(0xFF >> (bits % 8));
        }
        out.extend([0xFF, 0xD9]);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn r8_bytes_after_the_picture_in_a_png_are_nothing_to_it() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("map.png");
        let good = samples::png(1, 1);
        let part = |data: &[u8]| {
            let mut said = b"IDAT".to_vec();
            said.extend(data);
            let mut crc = flate2::Crc::new();
            crc.update(&said);
            let mut out = (data.len() as u32).to_be_bytes().to_vec();
            out.extend(said);
            out.extend(crc.sum().to_be_bytes());
            out
        };
        // The head takes 33 bytes, and the end 12.
        let data = good[41..good.len() - 16].to_vec();
        let (head, end) = (&good[..33], &good[good.len() - 12..]);
        let longer = [&data[..], &[0]].concat();
        for parts in [part(&longer), [part(&data), part(&[0, 0])].concat()] {
            fs::write(&file, [head, &parts, end].concat()).unwrap();
            assert!(read(&file).is_ok());
        }
        // Too little is still too little.
        fs::write(&file, [head, &part(&data[..data.len() - 1]), end].concat()).unwrap();
        assert!(read(&file).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn r8_a_pictures_folder_that_wont_open_is_said_to_be_one() {
        use std::os::unix::fs::PermissionsExt;
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("book");
        let folder = root.join(FOLDER);
        fs::create_dir_all(&folder).unwrap();
        let from = d.path().join("map.png");
        fs::write(&from, samples::png(1, 1)).unwrap();
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o600)).unwrap();
        let said = format!("{:#}", bring(&root, &from).unwrap_err());
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(!said.contains("too many"), "{said}");
        assert!(said.contains("ermission"), "{said}");
    }

    #[test]
    fn r6_png_chunks_have_to_match_their_checksums() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("map.png");
        let good = samples::png(1, 1);
        fs::write(&path, &good).unwrap();
        assert!(read(&path).is_ok());
        for checksum in [29, good.len() - 13, good.len() - 1] {
            let mut damaged = good.clone();
            damaged[checksum] ^= 1;
            fs::write(&path, damaged).unwrap();
            let said = read(&path).unwrap_err().to_string();
            assert!(!said.contains("end is missing"), "{checksum}: {said}");
        }
    }

    #[test]
    fn r6_indexed_png_needs_a_palette_before_pixels() {
        // One black pixel, with and without its one-colour palette.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("map.png");
        let mut image = samples::png_from_rows(1, 1, 0, &[0, 0]);
        image[25] = 3;
        image[29..33].copy_from_slice(&0x28cb34bbu32.to_be_bytes());
        fs::write(&path, &image).unwrap();
        assert!(read(&path).is_err());
        let palette = b"\0\0\0\x03PLTE\0\0\0\xa7\x7a\x3d\xda";
        image.splice(33..33, palette.iter().copied());
        fs::write(&path, &image).unwrap();
        assert!(read(&path).is_ok());
    }

    #[test]
    fn r5_a_picture_path_accepts_current_directory_but_not_parent_paths() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("map.png");
        fs::write(&file, samples::png(1, 1)).unwrap();
        assert!(open(d.path(), "./map.png").is_ok());
        assert!(open(d.path(), "./../map.png").is_err());
        assert!(open(d.path(), file.to_str().unwrap()).is_err());
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            fs::write(outside.path().join("map.png"), samples::png(1, 1)).unwrap();
            std::os::unix::fs::symlink(outside.path(), d.path().join("outside")).unwrap();
            assert!(open(d.path(), "./outside/map.png").is_err());
        }
    }

    #[test]
    fn r5_png_filters_are_validated_across_blocks_and_passes() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("map.png");
        for (width, height, interlace, mut rows, bad) in [
            (1, 1, 0, vec![0, 40, 90, 140], 0),
            (2731, 2, 0, vec![0; 8194 * 2], 8194),
            (2, 2, 1, vec![0; 15], 8),
        ] {
            fs::write(
                &file,
                samples::png_from_rows(width, height, interlace, &rows),
            )
            .unwrap();
            assert!(
                read(&file).is_ok(),
                "{width} x {height} interlace {interlace}"
            );
            rows[bad] = 5;
            fs::write(
                &file,
                samples::png_from_rows(width, height, interlace, &rows),
            )
            .unwrap();
            assert!(
                read(&file).is_err(),
                "{width} x {height} interlace {interlace}"
            );
        }
    }

    #[test]
    fn r3_bad_stream() {
        let d = tempfile::tempdir().unwrap();
        let mut png = samples::png(2, 2);
        let start = png.windows(4).position(|w| w == b"IDAT").unwrap();
        let end = png.windows(4).position(|w| w == b"IEND").unwrap();
        png.splice(start - 4..end - 4, *b"\0\0\0\x01IDAT\0\x28\x38\x7d\xe8");
        let f = d.path().join("lake.png");
        fs::write(&f, png).unwrap();
        assert!(bring(d.path(), &f).is_err());
    }

    fn r7c_chunk(part: &[u8]) -> Vec<u8> {
        let mut crc = flate2::Crc::new();
        crc.update(part);
        let mut chunk = ((part.len() - 4) as u32).to_be_bytes().to_vec();
        chunk.extend(part);
        chunk.extend(crc.sum().to_be_bytes());
        chunk
    }

    #[test]
    fn r7c_exact_png_header() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("map.png");
        let mut png = samples::png(1, 1);
        let mut header = png[12..29].to_vec();
        header.push(0);
        png.splice(8..33, r7c_chunk(&header));
        fs::write(&path, png).unwrap();
        assert!(bring(dir.path(), &path).is_err());
    }

    #[test]
    fn r7c_unknown_png_parts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("map.png");
        for name in [b"aBCD", b"ABCD"] {
            let mut png = samples::png(1, 1);
            png.splice(33..33, r7c_chunk(name));
            fs::write(&path, png).unwrap();
            assert_eq!(read(&path).is_ok(), name == b"aBCD");
        }
    }

    #[test]
    fn r4_png_scanlines_must_match_the_header() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("lake.png");
        let mut png = samples::png(1, 1);
        png[19] = 2;
        let header = r7c_chunk(&png[12..29]);
        png.splice(8..33, header);
        fs::write(&path, png).unwrap();
        assert!(bring(d.path(), &path).is_err());
    }

    #[test]
    fn a_long_panorama_is_a_whole_picture() {
        let d = tempfile::tempdir().unwrap();
        for (width, height) in [(20_000, 1_000), (1_000, 20_000)] {
            let path = d.path().join(format!("{width}.jpg"));
            fs::write(&path, samples::jpeg(width, height, 1)).unwrap();
            bring(d.path(), &path).unwrap();
        }
    }

    #[test]
    fn r4_jpeg_scans_must_contain_the_declared_image() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("lake.jpg");
        let mut jpeg = samples::jpeg(400, 300, 1);
        let scan = jpeg.windows(2).position(|w| w == [0xff, 0xda]).unwrap() + 10;
        jpeg.splice(scan..jpeg.len() - 2, [0]);
        fs::write(&path, jpeg).unwrap();
        assert!(bring(d.path(), &path).is_err());
    }

    #[test]
    fn only_a_line_of_its_own_is_a_picture() {
        let found = alone("  ![The harbour, 1911](pictures/harbour.png) ").unwrap();
        assert_eq!(found.words, "The harbour, 1911");
        assert_eq!(found.file, "pictures/harbour.png");
        assert_eq!(alone("![](a.jpg)").unwrap().words, "");
        for text in [
            "See ![the map](map.png)",
            "![the map](map.png) shows it",
            "![one](a.png) ![two](b.png)",
            "![web](https://example.invalid/a.png)",
            "![](my map.png)",
            // A comment, and no part of a name.
            "![the map](map%%draft%%.png)",
            "![]()",
            "[a link](map.png)",
            "!",
            "",
        ] {
            assert_eq!(alone(text), None, "{text}");
        }
    }

    #[test]
    fn a_picture_says_how_big_it_is() {
        let png = facts(&samples::png(30, 20)).unwrap();
        assert_eq!((png.kind, png.width, png.height), (Kind::Png, 30, 20));
        let flat = facts(&samples::jpeg(400, 300, 1)).unwrap();
        assert_eq!((flat.width, flat.height, flat.turn), (400, 300, 0));
        // A phone held upright says so, and saves it on its side.
        let upright = facts(&samples::jpeg(400, 300, 6)).unwrap();
        assert_eq!((upright.width, upright.height, upright.turn), (300, 400, 1));
        // A file that stops early is no picture, and no crash.
        let whole = samples::jpeg(400, 300, 6);
        let size = whole.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
        for end in 0..size + 7 {
            assert_eq!(facts(&whole[..end]), None, "{end}");
        }
        assert_eq!(facts(b"GIF89a"), None);
        assert_eq!(facts(&samples::png(0, 4)), None);
    }

    #[test]
    fn it_fits_on_the_page_and_keeps_its_shape() {
        let picture = |w, h| Picture {
            facts: facts(&samples::jpeg(w, h, 1)).unwrap(),
            bytes: Vec::new(),
        };
        assert_eq!(picture(150, 75).fit(400.0, 400.0), (72.0, 36.0));
        let (w, h) = picture(4000, 1000).fit(400.0, 400.0);
        assert!((w - 400.0).abs() < 0.01 && (h - 100.0).abs() < 0.01);
        let (w, h) = picture(1000, 4000).fit(400.0, 400.0);
        assert!((w - 100.0).abs() < 0.01 && (h - 400.0).abs() < 0.01);
    }

    /// The export would look for `map.png`.
    #[test]
    fn a_name_with_the_signs_of_a_comment_gets_a_simpler_one() {
        let dir = tempfile::tempdir().unwrap();
        let odd = dir.path().join("map%%draft%%.png");
        fs::write(&odd, samples::png(4, 4)).unwrap();
        let said = bring(dir.path(), &odd).unwrap();
        assert_eq!(said, "pictures/map-draft.png");
        let line = line("Map", &said);
        assert_eq!(crate::notes::strip_notes(&line), line);
    }

    #[test]
    fn bringing_one_in_copies_it_and_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let (root, elsewhere) = (dir.path().join("book"), dir.path().join("camera"));
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&elsewhere).unwrap();
        let photo = elsewhere.join("The harbour (2).PNG");
        fs::write(&photo, samples::png(4, 4)).unwrap();
        let first = bring(&root, &photo).unwrap();
        assert_eq!(first, "pictures/The-harbour-2.png");
        assert_eq!(fs::read(root.join(&first)).unwrap(), samples::png(4, 4));
        assert_eq!(bring(&root, &photo).unwrap(), first, "the same one again");
        fs::write(&photo, samples::png(5, 4)).unwrap();
        assert_eq!(
            bring(&root, &photo).unwrap(),
            "pictures/The-harbour-2-2.png"
        );
        assert_eq!(fs::read(root.join(&first)).unwrap(), samples::png(4, 4));
        // One in the project is used where it is.
        assert_eq!(bring(&root, &root.join(&first)).unwrap(), first);

        let not = elsewhere.join("notes.png");
        fs::write(&not, "words").unwrap();
        let why = bring(&root, &not).unwrap_err().to_string();
        assert!(why.contains("isn't a JPEG or a PNG"), "{why}");
        assert!(bring(&root, &elsewhere.join("gone.png")).is_err());
        let why = bring(&root, &elsewhere).unwrap_err().to_string();
        assert!(why.ends_with("isn't a file"), "{why}");
    }

    #[test]
    fn r2_an_empty_image_stream_is_not_a_picture() {
        let dir = tempfile::tempdir().unwrap();
        let mut png = samples::png(2, 2);
        let start = png.windows(4).position(|w| w == b"IDAT").unwrap();
        let end = png.windows(4).position(|w| w == b"IEND").unwrap();
        png.splice(start - 4..end - 4, *b"\0\0\0\0IDAT5\xaf\x06\x1e");
        let mut jpeg = samples::jpeg(2, 2, 1);
        jpeg.remove(jpeg.len() - 3);
        for bytes in [png, jpeg] {
            let photo = dir.path().join("dawn");
            fs::write(&photo, bytes).unwrap();
            assert!(read(&photo).is_err());
        }
    }

    #[test]
    fn a_picture_that_was_cut_short_is_not_taken() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir_all(&root).unwrap();
        let photo = dir.path().join("harbour.png");
        for whole in [samples::png(2, 2), samples::jpeg(20, 10, 6)] {
            for end in 0..whole.len() {
                fs::write(&photo, &whole[..end]).unwrap();
                assert!(read(&photo).is_err(), "{end} of {}", whole.len());
                assert!(bring(&root, &photo).is_err(), "{end} of {}", whole.len());
            }
            let why = read(&photo).unwrap_err().to_string();
            assert!(why.contains("cut off"), "{why}");
            assert!(!root.join(FOLDER).exists());
            // Some phones put things of their own after the picture.
            let more = [&whole[..], b"more"].concat();
            for good in [whole, more] {
                fs::write(&photo, &good).unwrap();
                assert_eq!(read(&photo).unwrap().bytes, good);
            }
        }
    }

    #[test]
    fn r2_a_concurrent_folder_creation_is_fine() {
        let d = tempfile::tempdir().unwrap();
        let src = tempfile::tempdir().unwrap();
        let photo = src.path().join("Dawn.png");
        fs::write(&photo, samples::png(2, 2)).unwrap();
        RACING_FOLDER.set(true);
        bring(d.path(), &photo).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn r2_a_larger_picture_is_not_read_for_comparison() {
        let d = tempfile::tempdir().unwrap();
        let src = tempfile::tempdir().unwrap();
        let photo = src.path().join("Dawn.png");
        fs::write(&photo, samples::png(2, 2)).unwrap();
        let dest = bring(d.path(), &photo).unwrap();
        let big = fs::File::create(d.path().join(&dest)).unwrap();
        big.set_len(8 * 1024 * 1024).unwrap();
        let read = || {
            fs::read_to_string("/proc/thread-self/io")
                .unwrap()
                .split_whitespace()
                .nth(1)
                .unwrap()
                .parse::<u64>()
                .unwrap()
        };
        let before = read();
        assert_ne!(bring(d.path(), &photo).unwrap(), dest);
        assert!(read() - before < 1024 * 1024);
    }

    /// A Mac and Windows have room for one of them.
    #[test]
    fn no_two_pictures_have_names_that_differ_only_by_capitals() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir_all(&root).unwrap();
        let put = |name: &str, width| {
            let at = dir.path().join(name);
            fs::write(&at, samples::png(width, 1)).unwrap();
            bring(&root, &at).unwrap()
        };
        let first = put("harbour.png", 1);
        assert_eq!(put("Harbour.png", 2), format!("{FOLDER}/Harbour-2.png"));
        assert_eq!(put("harbour.png", 1), first);
    }

    #[test]
    fn pictures_put_in_at_the_same_moment_each_get_a_name() {
        let dir = tempfile::tempdir().unwrap();
        let photos: Vec<(PathBuf, Vec<u8>)> = (1..=6)
            .map(|width| {
                let folder = dir.path().join(format!("camera-{width}"));
                fs::create_dir_all(&folder).unwrap();
                let name = ["harbour.png", "Harbour.png"][width as usize % 2];
                let (at, bytes) = (folder.join(name), samples::png(width, 1));
                fs::write(&at, &bytes).unwrap();
                (at, bytes)
            })
            .collect();
        for round in 0..20 {
            let root = dir.path().join(format!("project-{round}"));
            fs::create_dir_all(root.join(FOLDER)).unwrap();
            fs::create_dir(root.join(".grimoire")).unwrap();
            let ready = std::sync::Barrier::new(photos.len());
            let names: Vec<String> = std::thread::scope(|s| {
                let put = |at: &Path| {
                    ready.wait();
                    bring(&root, at).unwrap()
                };
                let putting: Vec<_> = photos
                    .iter()
                    .map(|(at, _)| s.spawn(move || put(at)))
                    .collect();
                putting.into_iter().map(|p| p.join().unwrap()).collect()
            });
            for ((_, bytes), name) in photos.iter().zip(&names) {
                assert!(fs::read(root.join(name)).unwrap() == *bytes, "{names:?}");
            }
            let there = fs::read_dir(root.join(FOLDER)).unwrap().count();
            assert_eq!(there, photos.len(), "nothing else is left behind");
            // Some drives take two such names for one.
            let apart: std::collections::HashSet<_> =
                names.iter().map(|name| name.to_lowercase()).collect();
            assert_eq!(apart.len(), photos.len(), "{names:?}");
        }
    }

    #[test]
    fn a_scene_cannot_name_a_file_outside_the_project() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("book");
        fs::create_dir_all(root.join("pictures")).unwrap();
        fs::write(dir.path().join("secret.png"), samples::png(2, 2)).unwrap();
        fs::write(root.join("pictures/a.png"), samples::png(2, 2)).unwrap();
        assert!(open(&root, "pictures/a.png").is_ok());
        for file in [
            "../secret.png",
            "pictures/../../secret.png",
            "pictures",
            "gone.png",
        ] {
            assert!(open(&root, file).is_err(), "{file}");
        }
        let whole = dir.path().join("secret.png");
        assert!(open(&root, &whole.to_string_lossy()).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&whole, root.join("pictures/link.png")).unwrap();
            assert!(open(&root, "pictures/link.png").is_err());
            std::os::unix::fs::symlink(dir.path(), root.join("out")).unwrap();
            assert!(open(&root, "out/secret.png").is_err());
        }
    }
}

#[cfg(test)]
thread_local! { static RACING_FOLDER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
