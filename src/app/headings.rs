//! Headings in letters two rows high, for writers who ask for them. The text
//! stays a grid: a heading's row has another under it, and a picture of the
//! words lies over both.

use super::*;
use crate::display::FramePictures;
use crate::page_worker::{Ask, Letters, Press, Told};
use grimoire_core::settings::Headings;
use ratatui::style::{Color, Modifier, Style};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::mpsc::TryRecvError;
use wros_graphics::unifont;
use wros_wayland::image::{Bitmap, Placement};

const HIGH: usize = 32;
/// A row of letters this wide is more than any screen shows.
const WIDEST: usize = 8192;

/// One thing in a heading as it shows, and the look it has.
pub(crate) type Said = (String, Style);

/// For every place the cursor can be in a heading: how far along it is, and the
/// char there.
type Edges = Vec<(i32, usize)>;

#[derive(Default)]
pub(crate) struct BigLetters {
    /// The book font's letters, black on white, once the helper has sent them.
    letters: Option<Letters>,
    /// It is only here until then.
    press: Option<Press>,
    failed: bool,
    drawn: Vec<(u64, Arc<Bitmap>)>,
    used: Vec<u64>,
    /// And before the last beginning: two pages can be on the screen.
    used_before: Vec<u64>,
    /// Where each heading on the screen is: its area, its line and its edges.
    places: Vec<(Rect, usize, Edges)>,
}

#[cfg(test)]
#[test]
fn r7_a_heading_reply_may_be_late_but_a_closed_channel_stops_waiting() {
    let waiting = || {
        let (ask, _requests) = std::sync::mpsc::channel();
        let (send, answers) = std::sync::mpsc::channel();
        let headings = BigLetters {
            press: Some(Press::with(ask, answers)),
            ..BigLetters::default()
        };
        (headings, send)
    };
    let (mut headings, send) = waiting();
    headings.begin(Headings::Book);
    assert!(headings.busy());
    drop(send);
    headings.begin(Headings::Book);
    assert!(!headings.busy());
    assert!(headings.letters.is_none());

    let (mut headings, send) = waiting();
    headings.begin(Headings::Book);
    assert!(headings.busy());
    send.send(Told::Letters(Letters::default())).unwrap();
    drop(send);
    headings.begin(Headings::Book);
    assert!(!headings.busy());
    assert!(headings.letters.is_some());
}

impl BigLetters {
    pub(crate) fn busy(&self) -> bool {
        self.press.is_some()
    }

    /// A page is drawn from the beginning.
    pub(crate) fn begin(&mut self, how: Headings) {
        self.places.clear();
        let used = std::mem::take(&mut self.used);
        (self.drawn).retain(|(looks, _)| used.contains(looks) || self.used_before.contains(looks));
        self.used_before = used;
        if how != Headings::Book {
            (self.letters, self.press) = (None, None);
            return;
        }
        if self.letters.is_some() || self.failed {
            return;
        }
        let Some(press) = &self.press else {
            let paper = ([255; 3], [0; 3]);
            self.press = Press::start(paper).ok();
            self.failed = self.press.is_none();
            if let Some(press) = &self.press {
                press.ask(Ask::Letters {
                    font: "Liberation Serif",
                    scale: HIGH as f32 / 15.0,
                });
                // The letters say nothing if they fail. This does.
                press.ask(Ask::LayOut {
                    turn: 0,
                    typst: String::new(),
                    pictures: Vec::new(),
                });
            }
            return;
        };
        match press.told.try_recv() {
            Ok(Told::Letters(letters)) => self.letters = Some(letters),
            Ok(_) | Err(TryRecvError::Disconnected) => self.failed = true,
            Err(TryRecvError::Empty) => return,
        }
        self.press = None;
    }

    /// A heading's row at `area`. `edges` are the chars of the line the cursor
    /// can stand at: one before each thing said, and one after the last.
    /// Gives back how far along each of them is.
    #[allow(clippy::too_many_arguments)] // A row, where it is and what it says.
    pub(crate) fn draw(
        &mut self,
        pictures: &mut FramePictures,
        area: Rect,
        clip: Rect,
        top: i32,
        line: usize,
        said: &[Said],
        edges: &[usize],
    ) -> Vec<i32> {
        let widths = self.letters.as_ref().and_then(|l| book_widths(l, said));
        // What the book font can't say, or has no room for, the screen's can.
        let room = usize::from(area.width) * 8;
        let widths = widths.filter(|w| w.iter().sum::<usize>() <= room);
        let book = widths.is_some();
        let widths = widths.unwrap_or_else(|| {
            let wide = |(s, _): &Said| crate::text::width(s) * 16;
            said.iter().map(wide).collect()
        });
        let mut hasher = DefaultHasher::new();
        (book, said).hash(&mut hasher);
        let looks = hasher.finish();
        let bitmap = match self.drawn.iter().find(|(l, _)| *l == looks) {
            Some((_, bitmap)) => Some(Arc::clone(bitmap)),
            None => {
                let letters = self.letters.as_ref().filter(|_| book);
                paint(said, &widths, letters).map(Arc::new)
            }
        };
        let left = i32::from(area.x) * 8;
        if let Some(bitmap) = bitmap {
            pictures.push(Placement::tile(left, top, clip, Arc::clone(&bitmap)));
            if !self.used.contains(&looks) {
                self.used.push(looks);
            }
            if self.drawn.iter().all(|(l, _)| *l != looks) {
                self.drawn.push((looks, bitmap));
            }
        }
        let mut along = vec![0];
        for width in &widths {
            along.push(along[along.len() - 1] + *width as i32);
        }
        let places = along.iter().map(|x| left + x);
        self.places
            .push((area, line, places.zip(edges.iter().copied()).collect()));
        along
    }

    /// The line and char nearest to a pixel, if there is a heading in the cell.
    pub(crate) fn at(&self, x: u16, y: u16, in_cell: u16) -> Option<(usize, usize)> {
        let pixel = i32::from(x) * 8 + i32::from(in_cell);
        let (_, line, edges) = (self.places.iter()).find(|(area, ..)| hit(*area, x, y))?;
        let near = edges.iter().min_by_key(|(at, _)| (at - pixel).abs())?;
        Some((*line, near.1))
    }
}

/// How wide each thing is in the book's font. None: it lacks a letter.
fn book_widths(letters: &Letters, said: &[Said]) -> Option<Vec<usize>> {
    let wide = |(s, style): &Said| {
        s.chars()
            .map(|c| ink(letters, c, *style).map(|i| i.width))
            .sum()
    };
    said.iter().map(wide).collect()
}

fn ink(letters: &Letters, c: char, style: Style) -> Option<&crate::page_worker::Ink> {
    let italic = style.add_modifier.contains(Modifier::ITALIC);
    letters.ink(c, [italic, true])
}

fn rgb(c: Color) -> Option<[u8; 3]> {
    match c {
        Color::Rgb(r, g, b) => Some([r, g, b]),
        _ => None,
    }
}

/// The words as a picture. What has no ground of its own is see-through.
fn paint(said: &[Said], widths: &[usize], book: Option<&Letters>) -> Option<Bitmap> {
    let wide: usize = widths.iter().sum();
    if wide == 0 || wide > WIDEST {
        return None;
    }
    let mut bitmap = Bitmap::allocate(wide as u32, HIGH as u32)?;
    let pixels = bitmap.pixels_mut().as_chunks_mut::<4>().0;
    pixels.fill([0; 4]);
    let mut left = 0;
    for ((words, style), &width) in said.iter().zip(widths) {
        let ink_colour = style.fg.and_then(rgb).unwrap_or([220; 3]);
        let ground = style.bg.and_then(rgb);
        let mut put = |x: usize, y: usize, much: u8| {
            let x = left + x;
            if x >= wide || y >= HIGH {
                return;
            }
            let pixel = &mut pixels[y * wide + x];
            *pixel = match ground {
                None => [ink_colour[0], ink_colour[1], ink_colour[2], much],
                Some(ground) => {
                    let mix = |i: usize| {
                        let (ink, under) = (u16::from(ink_colour[i]), u16::from(ground[i]));
                        ((ink * u16::from(much) + under * u16::from(255 - much)) / 255) as u8
                    };
                    [mix(0), mix(1), mix(2), 255]
                }
            };
        };
        for y in 0..HIGH {
            for x in 0..width {
                put(x, y, 0);
            }
        }
        let mut at = 0;
        for c in words.chars() {
            if let Some(letters) = book {
                let Some(ink) = ink(letters, c, *style) else {
                    continue;
                };
                let rows = ink.rgba.as_chunks::<4>().0.chunks(ink.width.max(1));
                for (y, row) in rows.enumerate() {
                    for (x, pixel) in row.iter().enumerate() {
                        put(at + x, y, 255 - pixel[0]);
                    }
                }
                at += ink.width;
            } else {
                let Some(glyph) = unifont::glyph(c) else {
                    at += crate::text::width(&c.to_string()) * 16;
                    continue;
                };
                for y in 0..HIGH {
                    for x in 0..glyph.width() * 2 {
                        if glyph.pixel(x / 2, y / 2) {
                            put(at + x, y, 255);
                        }
                    }
                }
                at += glyph.width() * 2;
            }
        }
        if style.add_modifier.contains(Modifier::UNDERLINED) {
            for x in 0..width {
                put(x, HIGH - 2, 255);
                put(x, HIGH - 1, 255);
            }
        }
        left += width;
    }
    Some(bitmap)
}

impl App {
    /// *Settings › Writing › Editor › Headings while typing*.
    pub(crate) fn next_headings(&mut self) {
        self.headings = self.headings.next();
        let how = self.headings;
        Self::save_setting(|s| s.headings = how);
        self.big_letters = BigLetters::default();
        self.dress_editors();
        self.msg = match how {
            Headings::Bold => "headings are bold while you type",
            _ if self.linux_console => "the desk shows big headings · the console has bold ones",
            _ if !self.formatting => "headings are big when formatting shows while typing",
            Headings::Big => "headings are big while you type",
            Headings::Book => "headings are in the book's font while you type",
        }
        .into();
    }

    /// A click or a drag on a heading that is drawn as a picture.
    pub(crate) fn heading_pointer(&mut self, x: u16, y: u16, drag: bool) -> bool {
        let in_cell = self.page_view.in_cell.map_or(4, |p| p.0);
        let Some((line, ch)) = self.big_letters.at(x, y, in_cell) else {
            return false;
        };
        if drag {
            self.editor.reach(line, ch);
        } else {
            self.editor.place(line, ch);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Write and Second are drawn in turn, and each begins anew.
    #[test]
    fn two_pages_keep_their_drawn_headings_and_old_ones_go() {
        let bitmap = || Arc::new(Bitmap::allocate(8, 8).unwrap());
        let mut big = BigLetters {
            drawn: vec![(1, bitmap()), (2, bitmap()), (3, bitmap())],
            used: vec![1, 2, 3],
            ..BigLetters::default()
        };
        for used in [2, 1, 2, 1, 2] {
            big.begin(Headings::Big);
            big.used = vec![used];
        }
        let kept: Vec<u64> = big.drawn.iter().map(|(looks, _)| *looks).collect();
        assert_eq!(kept, [1, 2]);
    }

    #[test]
    fn big_letters_are_the_screens_own_twice_as_large() {
        let plain = Style::default().fg(Color::Rgb(10, 200, 30));
        let said = [("A".to_string(), plain), ("b".to_string(), plain)];
        let bitmap = paint(&said, &[16, 16], None).unwrap();
        assert_eq!(bitmap.size(), (32, 32));
        let glyph = unifont::glyph('A').unwrap();
        for y in 0..32 {
            for x in 0..16 {
                let pixel = bitmap.pixel(x, y).unwrap();
                let on = glyph.pixel(x as usize / 2, y as usize / 2);
                assert_eq!(pixel, [10, 200, 30, if on { 255 } else { 0 }]);
            }
        }
        let marked = plain.bg(Color::Rgb(1, 2, 3));
        let marked = marked.add_modifier(Modifier::UNDERLINED);
        let bitmap = paint(&[(" ".into(), marked)], &[16], None).unwrap();
        assert_eq!(bitmap.pixel(3, 3), Some([1, 2, 3, 255]));
        assert_eq!(bitmap.pixel(3, 31), Some([10, 200, 30, 255]));
        assert!(paint(&[], &[], None).is_none());
    }
}
