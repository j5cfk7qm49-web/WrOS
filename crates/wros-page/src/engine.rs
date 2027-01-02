//! Typst: a chapter in, where every letter stands and pictures of its pages out.
//! It has no packages, no clock, and no files but the pictures it was given.

use crate::protocol::{Letter, MAX_LETTERS, MAX_PAGES, MAX_PIXELS, MAX_SIDE};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, ImageResult};
use std::collections::HashMap;
use std::io::Cursor;
use typst::diag::{FileError, FileResult, SourceDiagnostic, Warned};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::layout::{Frame, FrameItem, Point, Transform};
use typst::syntax::{FileId, Source};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World, WorldExt};
use typst_layout::PagedDocument;
use typst_render::RenderOptions;

/// How many layouts Typst remembers its steps from. More makes typing quicker
/// and takes more memory.
const REMEMBERS: usize = 5;

/// The longer side of a picture that is kept, in dots. A page shows no more.
const SIDE: u32 = 1600;
/// Once the pictures of a chapter take this much unpacked, the ones after them
/// are kept smaller still.
const ROOM: usize = 200 * 1024 * 1024;
const SMALL_SIDE: u32 = 600;

struct Desk {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
    chapter: Source,
    pictures: HashMap<String, Bytes>,
}

impl World for Desk {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }
    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }
    fn main(&self) -> FileId {
        self.chapter.id()
    }
    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.chapter.id() {
            Ok(self.chapter.clone())
        } else {
            Err(FileError::AccessDenied)
        }
    }
    fn file(&self, id: FileId) -> FileResult<Bytes> {
        let name = id.get().vpath().get_without_slash();
        let picture = self.pictures.get(name).cloned();
        picture.ok_or(FileError::AccessDenied)
    }
    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }
    fn today(&self, _: Option<Duration>) -> Option<Datetime> {
        None
    }
}

/// A page's size in points, and the number on it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
    pub number: u32,
}

#[derive(Debug, Default)]
pub struct Laid {
    pub pages: Vec<PageSize>,
    pub letters: Vec<Letter>,
}

/// Part of a page, in pixels of it at this many to the point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cut {
    pub page: u32,
    pub scale: f32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

pub struct Engine {
    desk: Desk,
    /// What the pictures take, unpacked.
    unpacked: usize,
    laid: Option<PagedDocument>,
    /// The page drawn last, whole: its number, its scale and its pixels.
    drawn: Option<(u32, u32, Drawn)>,
}

struct Drawn {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
}

impl Engine {
    /// `fonts`: files read before, beside the ones Typst brings.
    pub fn new(fonts: Vec<Vec<u8>>) -> Engine {
        let fonts: Vec<Font> = typst_assets::fonts()
            .map(Bytes::new)
            .chain(fonts.into_iter().map(Bytes::new))
            .flat_map(Font::iter)
            .collect();
        Engine {
            desk: Desk {
                library: LazyHash::new(Library::default()),
                book: LazyHash::new(FontBook::from_fonts(&fonts)),
                fonts,
                chapter: Source::detached(String::new()),
                pictures: HashMap::new(),
            },
            unpacked: 0,
            laid: None,
            drawn: None,
        }
    }

    /// A picture that chapters may show from now on.
    pub fn take_picture(&mut self, name: String, bytes: Vec<u8>) {
        let side = if self.unpacked < ROOM {
            SIDE
        } else {
            SMALL_SIDE
        };
        let (picture, unpacked) = fitted(bytes, side);
        self.unpacked += unpacked;
        self.desk.pictures.insert(name, Bytes::new(picture));
    }

    /// Lay the chapter out. If Typst can't read it, say why, and keep the
    /// pages there were.
    pub fn lay_out(&mut self, source: &str) -> Result<Laid, String> {
        // Only what changed is read again, and laid out again.
        self.desk.chapter.replace(source);
        let Warned { output, .. } = typst::compile::<PagedDocument>(&self.desk);
        comemo::evict(REMEMBERS);
        let document = output.map_err(|errors| self.why(&errors))?;
        if document.pages().len() > MAX_PAGES {
            return Err("the chapter has too many pages to show".into());
        }
        let mut laid = Laid::default();
        for (n, page) in document.pages().iter().enumerate() {
            let size = page.frame.size();
            laid.pages.push(PageSize {
                width: size.x.to_pt() as f32,
                height: size.y.to_pt() as f32,
                number: u32::try_from(page.number).unwrap_or(0),
            });
            self.letters(
                n as u32,
                &page.frame,
                Transform::identity(),
                &mut laid.letters,
            );
        }
        if laid.letters.len() > MAX_LETTERS {
            return Err("the chapter is too long to show".into());
        }
        self.laid = Some(document);
        self.drawn = None;
        Ok(laid)
    }

    fn why(&self, errors: &[SourceDiagnostic]) -> String {
        errors.first().map_or_else(
            || "Typst can't read this chapter".into(),
            |e| e.message.to_string(),
        )
    }

    fn letters(&self, page: u32, frame: &Frame, at: Transform, out: &mut Vec<Letter>) {
        for (point, item) in frame.items() {
            match item {
                FrameItem::Group(group) => {
                    let at = at
                        .pre_concat(Transform::translate(point.x, point.y))
                        .pre_concat(group.transform);
                    self.letters(page, &group.frame, at, out);
                }
                FrameItem::Text(text) => {
                    // How far a point to the right, and one down, reach here.
                    let across = at.sx.get().hypot(at.ky.get());
                    let down = at.kx.get().hypot(at.sy.get());
                    let mut x = point.x;
                    // Letters of one word come from one string.
                    let mut known = None;
                    for glyph in &text.glyphs {
                        let width = glyph.x_advance.at(text.size);
                        let left = x;
                        x += width;
                        // One too many says that there are too many.
                        if out.len() > MAX_LETTERS {
                            return;
                        }
                        let (span, from) = glyph.span;
                        let piece = match known {
                            Some((same, piece)) if same == span => piece,
                            _ => {
                                let piece = self.desk.range(span).map(|r| r.start);
                                known = Some((span, piece));
                                piece
                            }
                        };
                        let Some(piece) = piece else {
                            continue;
                        };
                        let stands = Point::new(left, point.y).transform(at);
                        out.push(Letter {
                            page,
                            piece: piece as u32,
                            from: u32::from(from),
                            len: glyph.range().len() as u32,
                            x: stands.x.to_pt() as f32,
                            baseline: stands.y.to_pt() as f32,
                            width: (width.to_pt() * across) as f32,
                            size: (text.size.to_pt() * down) as f32,
                        });
                    }
                }
                _ => {}
            }
        }
    }

    /// The pixels of a part of a page, or nothing if there's no such part.
    pub fn draw(&mut self, cut: Cut) -> Option<Vec<u8>> {
        let page = self.laid.as_ref()?.pages().get(cut.page as usize)?;
        let sides = [cut.width, cut.height];
        if !(0.2..=8.0).contains(&cut.scale)
            || sides.iter().any(|s| !(1..=MAX_SIDE).contains(s))
            || cut.width as usize * cut.height as usize > MAX_PIXELS
        {
            return None;
        }
        let size = page.frame.size();
        // As Typst does it: no side is ever less than a pixel.
        let whole = |points: f64| (points * f64::from(cut.scale)).round().max(1.0);
        if whole(size.x.to_pt()) * whole(size.y.to_pt()) > 4.0 * MAX_PIXELS as f64 {
            return None;
        }
        let key = (cut.page, cut.scale.to_bits());
        if !matches!(&self.drawn, Some((page, scale, _)) if (*page, *scale) == key) {
            // The old one goes first, so there are never two in memory.
            self.drawn = None;
            let picture = typst_render::render(
                page,
                &RenderOptions {
                    pixel_per_pt: f64::from(cut.scale).into(),
                    render_bleed: false,
                },
            );
            self.drawn = Some((
                key.0,
                key.1,
                Drawn {
                    width: picture.width() as usize,
                    height: picture.height() as usize,
                    rgba: picture.take(),
                },
            ));
        }
        let (_, _, drawn) = self.drawn.as_ref()?;
        let (x, y) = (cut.x as usize, cut.y as usize);
        let (width, height) = (cut.width as usize, cut.height as usize);
        if x + width > drawn.width || y + height > drawn.height {
            return None;
        }
        let mut out = Vec::with_capacity(width * height * 4);
        for row in y..y + height {
            let from = (row * drawn.width + x) * 4;
            out.extend_from_slice(&drawn.rgba[from..from + width * 4]);
        }
        Some(out)
    }
}

/// A picture no larger than this, the right way up, and what it takes unpacked.
/// The chapter says how large it is on the page, so that stays. One that can't
/// be read stays as it is: Typst says what is wrong with it.
pub(crate) fn fitted(picture: Vec<u8>, side: u32) -> (Vec<u8>, usize) {
    match smaller(&picture, side) {
        Ok((Some(small), unpacked)) => (small, unpacked),
        Ok((None, unpacked)) => (picture, unpacked),
        Err(_) => (picture, 0),
    }
}

/// Not with Typst's own reader, which would remember the large one.
fn smaller(picture: &[u8], side: u32) -> ImageResult<(Option<Vec<u8>>, usize)> {
    let reader = ImageReader::new(Cursor::new(picture)).with_guessed_format()?;
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    if width.max(height) <= side {
        return Ok((None, decoder.total_bytes() as usize));
    }
    let turned = decoder.orientation()?;
    let mut small = DynamicImage::from_decoder(decoder)?.thumbnail(side, side);
    small.apply_orientation(turned);
    let small = if small.color().has_alpha() {
        DynamicImage::from(small.into_rgba8())
    } else {
        DynamicImage::from(small.into_rgb8())
    };
    let mut png = Cursor::new(Vec::new());
    small.write_to(&mut png, ImageFormat::Png)?;
    Ok((Some(png.into_inner()), small.as_bytes().len()))
}
