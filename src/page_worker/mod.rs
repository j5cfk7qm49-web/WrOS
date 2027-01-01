//! The app's side of `wros-page`, the helper that lays a chapter out with Typst
//! and draws its pages. All of it happens on a thread of its own: a page that
//! isn't there yet never holds up a key.

pub mod places;
#[allow(dead_code)] // The helper uses the other half.
mod protocol;

use crate::worker_pipe::Pipe;
use protocol::*;
use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub use protocol::Letter;

/// The first layout of a long chapter on a small laptop takes a while.
const DEADLINE: Duration = Duration::from_secs(30);
/// Typst keeps what it worked out before. Past this much, start afresh.
const ENOUGH_KIB: u32 = 600 * 1024;
/// The pictures one helper is given, together. Past this much, start afresh.
const MAX_GIVEN: usize = 120 * 1024 * 1024;

/// A page's size in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
    pub number: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Laid {
    pub pages: Vec<PageSize>,
    pub letters: Vec<Letter>,
}

/// A part of a page, in pixels of the whole page at this scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cut {
    pub page: u32,
    pub scale: f32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// The colour of the paper and of the ink.
pub type Paper = ([u8; 3], [u8; 3]);

pub enum Ask {
    /// One picture of each letter, for what is typed before the page is ready.
    Letters {
        font: &'static str,
        scale: f32,
    },
    LayOut {
        turn: u64,
        typst: String,
        /// The pictures it names, and their files.
        pictures: Vec<(String, PathBuf)>,
    },
    Draw {
        turn: u64,
        cuts: Vec<Cut>,
    },
}

pub enum Told {
    Letters(Letters),
    Laid(u64, Laid),
    /// Typst can't read it, and why.
    Unreadable(u64, String),
    Drawn(u64, Vec<(Cut, Vec<u8>)>),
    /// The helper stopped, or there is none.
    Gone(String),
}

/// A picture of a letter, as high as a row.
#[derive(Debug, Clone, Default)]
pub struct Ink {
    pub width: usize,
    pub rgba: Vec<u8>,
}

/// The page's letters, one by one: plain, italic, bold and both.
#[derive(Debug, Clone, Default)]
pub struct Letters {
    pub scale: f32,
    pub height: usize,
    /// How far the top of the pictures is above the line.
    pub above: f32,
    drawn: HashMap<(char, [bool; 2]), Ink>,
}

impl Letters {
    pub(crate) fn ink(&self, c: char, look: [bool; 2]) -> Option<&Ink> {
        self.drawn.get(&(c, look))
    }
}

#[derive(Debug)]
enum Trouble {
    Unreadable(String),
    Gone(String),
}

impl From<io::Error> for Trouble {
    fn from(e: io::Error) -> Trouble {
        Trouble::Gone(if e.kind() == io::ErrorKind::TimedOut {
            "the page took too long".into()
        } else {
            "the page's helper stopped".into()
        })
    }
}

struct Helper {
    child: Child,
    pipe: UnixStream,
    kib: u32,
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Where the helper is: beside the app.
fn program() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    // Beside the app, and nowhere else. Cargo puts its tests deeper.
    let depth = if cfg!(test) { 8 } else { 1 };
    exe.ancestors()
        .skip(1)
        .take(depth)
        .map(|dir| dir.join("wros-page"))
        .find(|p| p.is_file())
}

/// Is there a helper at all?
pub fn available() -> bool {
    program().is_some()
}

impl Helper {
    fn start() -> Result<Helper, Trouble> {
        let gone = |_| Trouble::Gone("the page's helper didn't start".into());
        let program =
            program().ok_or_else(|| Trouble::Gone("this WrOS has no page view".into()))?;
        let (host, theirs) = UnixStream::pair().map_err(gone)?;
        let fonts = option_env!("WROS_MLA_FONT_DIR").map(str::to_string);
        let fonts = std::env::var("WROS_MLA_FONT_DIR").ok().or(fonts);
        let child = Command::new(program)
            .args(fonts)
            .env_clear()
            .current_dir("/")
            .stdin(OwnedFd::from(theirs))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(gone)?;
        let mut helper = Helper {
            child,
            pipe: host,
            kib: 0,
        };
        helper.with_pipe(|pipe| write_words(pipe, &[VERSION, std::process::id()]))?;
        Ok(helper)
    }

    fn with_pipe<T>(
        &mut self,
        work: impl FnOnce(&mut Pipe<&UnixStream>) -> io::Result<T>,
    ) -> io::Result<T> {
        let until = Instant::now() + DEADLINE;
        let check = move || {
            if Instant::now() < until {
                Ok(())
            } else {
                Err(io::ErrorKind::TimedOut.into())
            }
        };
        work(&mut Pipe::new(&self.pipe, &check)?)
    }

    fn ask(
        &mut self,
        words: [u32; 5],
        what: u32,
        more: &[u8],
        most: usize,
    ) -> io::Result<(u32, Vec<u8>)> {
        let (went, bytes, kib) = self.with_pipe(|pipe| {
            let [a, b, c, d, e] = words;
            let ask: Ask7 = [VERSION, what, a, b, c, d, e];
            write_words(pipe, &ask)?;
            pipe.write_all(more)?;
            let told: protocol::Told = read_words(pipe)?;
            let [version, about, went, len, kib] = told;
            let most = if went == FINE { most } else { MAX_SAYS };
            if (version, about) != (VERSION, what) || len as usize > most || went > REFUSED {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut bytes = vec![0; len as usize];
            pipe.read_exact(&mut bytes)?;
            Ok((went, bytes, kib))
        })?;
        self.kib = kib;
        Ok((went, bytes))
    }

    fn lay_out(&mut self, typst: &str) -> Result<Laid, Trouble> {
        if typst.len() > MAX_SOURCE {
            return Err(Trouble::Unreadable(
                "the chapter is too long to show".into(),
            ));
        }
        let most = (2 + MAX_PAGES * 3 + MAX_LETTERS * LETTER_WORDS) * 4;
        let words = [typst.len() as u32, 0, 0, 0, 0];
        let (went, bytes) = self.ask(words, LAY_OUT, typst.as_bytes(), most)?;
        if went != FINE {
            let why: String = String::from_utf8_lossy(&bytes)
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect();
            return Err(Trouble::Unreadable(why));
        }
        read_laid(&bytes).ok_or_else(|| Trouble::from(io::Error::from(io::ErrorKind::InvalidData)))
    }

    fn give(&mut self, name: &str, picture: &[u8]) -> Result<(), Trouble> {
        let words = [name.len() as u32, picture.len() as u32, 0, 0, 0];
        let both = [name.as_bytes(), picture].concat();
        self.ask(words, PICTURE, &both, 0)?;
        Ok(())
    }

    fn draw(&mut self, cut: Cut) -> Result<Option<Vec<u8>>, Trouble> {
        if [cut.width, cut.height]
            .iter()
            .any(|&s| s == 0 || s > MAX_SIDE)
        {
            return Ok(None);
        }
        let len = cut.width as usize * cut.height as usize * 4;
        let sides = cut.width << 16 | cut.height;
        let words = [cut.page, cut.scale.to_bits(), cut.x, cut.y, sides];
        let (went, bytes) = self.ask(words, DRAW, &[], len)?;
        Ok((went == FINE && bytes.len() == len).then_some(bytes))
    }
}

type Ask7 = protocol::Ask;

fn read_laid(bytes: &[u8]) -> Option<Laid> {
    let (words, rest) = bytes.as_chunks::<4>();
    if !rest.is_empty() {
        return None;
    }
    let mut words = words.iter().map(|word| u32::from_le_bytes(*word));
    let mut laid = Laid::default();
    let pages = words.next().filter(|&n| n as usize <= MAX_PAGES)?;
    for _ in 0..pages {
        let [width, height] = [words.next()?, words.next()?].map(f32::from_bits);
        let sane = |side: f32| side.is_finite() && (1.0..=20_000.0).contains(&side);
        if !sane(width) || !sane(height) {
            return None;
        }
        laid.pages.push(PageSize {
            width,
            height,
            number: words.next()?,
        });
    }
    let letters = words.next().filter(|&n| n as usize <= MAX_LETTERS)?;
    for _ in 0..letters {
        let mut one = [0; LETTER_WORDS];
        for word in &mut one {
            *word = words.next()?;
        }
        let letter = Letter::from_words(one)?;
        if letter.page >= pages {
            return None;
        }
        laid.letters.push(letter);
    }
    words.next().is_none().then_some(laid)
}

/// The thread, and the two ends of the talk with it. It ends when this does.
pub struct Press {
    asks: mpsc::Sender<Ask>,
    pub told: mpsc::Receiver<Told>,
}

impl Press {
    pub fn start(paper: Paper) -> io::Result<Press> {
        let (asks, inbox) = mpsc::channel();
        let (outbox, told) = mpsc::channel();
        std::thread::Builder::new()
            .name("page".into())
            .spawn(move || {
                Printer {
                    helper: None,
                    typst: String::new(),
                    pictures: Vec::new(),
                    given: HashSet::new(),
                    weight: 0,
                    fresh: false,
                    paper,
                }
                .run(&inbox, &outbox);
            })?;
        Ok(Press { asks, told })
    }

    pub fn ask(&self, ask: Ask) -> bool {
        self.asks.send(ask).is_ok()
    }

    #[cfg(test)]
    pub fn with(asks: mpsc::Sender<Ask>, told: mpsc::Receiver<Told>) -> Press {
        Press { asks, told }
    }
}

struct Printer {
    helper: Option<Helper>,
    /// The chapter it was last asked for, and whether the helper has it.
    typst: String,
    pictures: Vec<(String, PathBuf)>,
    /// The pictures the helper has, and their bytes together.
    given: HashSet<String>,
    weight: usize,
    fresh: bool,
    paper: Paper,
}

impl Printer {
    fn run(mut self, inbox: &mpsc::Receiver<Ask>, outbox: &mpsc::Sender<Told>) {
        while let Ok(first) = inbox.recv() {
            // Only the newest of each kind still matters.
            let (mut letters, mut chapter, mut draw) = (None, None, None);
            for ask in std::iter::once(first).chain(inbox.try_iter()) {
                match ask {
                    Ask::Letters { font, scale } => letters = Some((font, scale)),
                    Ask::LayOut {
                        turn,
                        typst,
                        pictures,
                    } => {
                        chapter = Some((turn, typst, pictures));
                        draw = None;
                    }
                    Ask::Draw { turn, cuts } => draw = Some((turn, cuts)),
                }
            }
            if let Some((font, scale)) = letters {
                self.fresh = false;
                // Without them a letter only shows with the page.
                if let Ok(told) = self.letters(font, scale) {
                    let _ = outbox.send(Told::Letters(told));
                }
            }
            if let Some((turn, cuts)) = draw {
                let told = match self.draw(&cuts) {
                    Ok(drawn) => Some(Told::Drawn(turn, drawn)),
                    // The newer layout can start a helper and give its own answer.
                    Err(_) if chapter.is_some() => None,
                    Err(Trouble::Unreadable(why) | Trouble::Gone(why)) => Some(Told::Gone(why)),
                };
                if told.is_some_and(|told| outbox.send(told).is_err()) {
                    return;
                }
            }
            if let Some((turn, typst, pictures)) = chapter {
                let told = {
                    let last = std::mem::replace(&mut self.typst, typst);
                    let files = std::mem::replace(&mut self.pictures, pictures);
                    self.fresh = false;
                    match self.lay_out() {
                        Ok(laid) => Told::Laid(turn, laid),
                        Err(error) => {
                            // A later draw still belongs to the last successful layout.
                            self.typst = last;
                            self.pictures = files;
                            match error {
                                Trouble::Unreadable(why) => Told::Unreadable(turn, why),
                                Trouble::Gone(why) => Told::Gone(why),
                            }
                        }
                    }
                };
                if outbox.send(told).is_err() {
                    return;
                }
            }
        }
    }

    /// Give up a helper that takes too much memory. Only where a new piece of
    /// work begins: what it has laid out goes with it.
    fn afresh(&mut self) {
        if self.helper.as_ref().is_some_and(|h| h.kib > ENOUGH_KIB) {
            self.helper = None;
            self.fresh = false;
        }
    }

    /// The helper, started if there is none. One that fails isn't kept.
    fn with<T>(
        &mut self,
        work: impl FnOnce(&mut Helper) -> Result<T, Trouble>,
    ) -> Result<T, Trouble> {
        let mut helper = match self.helper.take() {
            Some(helper) => helper,
            None => {
                self.given.clear();
                self.weight = 0;
                Helper::start()?
            }
        };
        let result = work(&mut helper);
        if matches!(result, Err(Trouble::Gone(_))) {
            self.fresh = false;
        } else {
            self.helper = Some(helper);
        }
        result
    }

    /// Give the helper the pictures of the chapter that it doesn't have.
    fn give_pictures(&mut self) -> Result<(), Trouble> {
        // A helper that has to start afresh does it first, or it would start
        // without them.
        self.afresh();
        self.with(|_| Ok(()))?;
        let new = |p: &Printer| -> Vec<(String, PathBuf)> {
            let all = p.pictures.iter();
            all.filter(|(name, _)| !p.given.contains(name))
                .cloned()
                .collect()
        };
        let mut wanted = new(self);
        if self.weight > MAX_GIVEN && !wanted.is_empty() {
            self.helper = None;
            self.with(|_| Ok(()))?;
            wanted = new(self);
        }
        for (name, at) in wanted {
            let picture = grimoire_core::pictures::read(&at)
                .map_err(|why| Trouble::Unreadable(format!("{why:#}")))?;
            self.with(|h| h.give(&name, &picture.bytes))?;
            self.weight += picture.bytes.len();
            self.given.insert(name);
        }
        Ok(())
    }

    fn lay_out(&mut self) -> Result<Laid, Trouble> {
        self.give_pictures()?;
        let typst = std::mem::take(&mut self.typst);
        let laid = self.with(|h| h.lay_out(&typst));
        self.typst = typst;
        self.fresh = laid.is_ok();
        laid
    }

    fn draw(&mut self, cuts: &[Cut]) -> Result<Vec<(Cut, Vec<u8>)>, Trouble> {
        let mut drawn = Vec::new();
        for &cut in cuts {
            if !self.fresh || self.helper.is_none() {
                self.lay_out()?;
            }
            if let Some(mut rgba) = self.with(|h| h.draw(cut))? {
                on_paper(&mut rgba, self.paper);
                drawn.push((cut, rgba));
            }
        }
        Ok(drawn)
    }

    fn letters(&mut self, font: &str, scale: f32) -> Result<Letters, Trouble> {
        self.afresh();
        let (typst, chars) = sheet(font);
        let laid = self.with(|h| h.lay_out(&typst))?;
        let page = laid
            .pages
            .first()
            .ok_or_else(|| Trouble::Gone(String::new()))?;
        let (width, height) = (
            (page.width * scale).round() as u32,
            (page.height * scale).round() as u32,
        );
        let cut = Cut {
            page: 0,
            scale,
            x: 0,
            y: 0,
            width,
            height,
        };
        let Some(mut rgba) = self.with(|h| h.draw(cut))? else {
            return Err(Trouble::Gone(String::new()));
        };
        on_paper(&mut rgba, self.paper);
        let mut letters = Letters {
            scale,
            height: (HIGH * scale).ceil() as usize,
            above: ABOVE,
            drawn: HashMap::new(),
        };
        for letter in &laid.letters {
            let Some((said, look)) = chars.get(&letter.piece) else {
                continue;
            };
            let Some(c) = said
                .get(letter.from as usize..)
                .and_then(|s| s.chars().next())
            else {
                continue;
            };
            let x = (letter.x * scale).round().max(0.0) as usize;
            let y = ((letter.baseline - ABOVE) * scale).round().max(0.0) as usize;
            let wide = ((letter.width * scale).round() as usize).max(1);
            let mut ink = Ink {
                width: wide,
                rgba: Vec::with_capacity(wide * letters.height * 4),
            };
            for row in y..y + letters.height {
                for col in x..x + wide {
                    let at = (row * width as usize + col) * 4;
                    let inside = col < width as usize;
                    let pixel = inside.then(|| rgba.get(at..at + 4)).flatten();
                    let [r, g, b] = self.paper.0;
                    ink.rgba.extend(pixel.unwrap_or(&[r, g, b, 255]));
                }
            }
            letters.drawn.insert((c, *look), ink);
        }
        Ok(letters)
    }
}

/// How far a picture of a letter reaches above the line and how high it is, in
/// points, for letters of twelve.
const ABOVE: f32 = 11.4;
const HIGH: f32 = 15.0;

/// White becomes the paper, black the ink.
fn on_paper(rgba: &mut [u8], (paper, ink): Paper) {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        for (n, channel) in pixel.iter_mut().take(3).enumerate() {
            let light = u32::from(*channel);
            let mixed = u32::from(paper[n]) * light + u32::from(ink[n]) * (255 - light);
            *channel = (mixed / 255) as u8;
        }
        pixel[3] = 255;
    }
}

/// Every letter that is likely to be typed, in each look, apart from each
/// other, and which string is which.
fn sheet(font: &str) -> (String, HashMap<u32, (String, [bool; 2])>) {
    let mut chars: String = (' '..='~').collect();
    chars.extend('\u{a1}'..='\u{17f}');
    chars.push_str("‘’“”–—…•");
    chars.retain(|c| !matches!(c, '\u{ad}'));
    let mut typst = format!(
        "#set page(width: 640pt, height: auto, margin: 6pt)\n\
         #set text(font: \"{font}\", size: 12pt, ligatures: false, kerning: false, lang: \"en\", hyphenate: false)\n\
         #set par(leading: 10pt, spacing: 10pt)\n"
    );
    let mut said = HashMap::new();
    for look in [[false, false], [true, false], [false, true], [true, true]] {
        let _ = std::fmt::Write::write_fmt(
            &mut typst,
            format_args!(
                "#text(style: \"{}\", weight: \"{}\")[",
                if look[0] { "italic" } else { "normal" },
                if look[1] { "bold" } else { "regular" }
            ),
        );
        for c in chars.chars() {
            // The space has nothing to show but its width.
            typst.push_str("#box[#");
            said.insert(typst.len() as u32, (c.to_string(), look));
            let c = if c == ' ' { '\u{a0}' } else { c };
            if matches!(c, '"' | '\\') {
                let _ = std::fmt::Write::write_fmt(&mut typst, format_args!("\"\\{c}\""));
            } else {
                let _ = std::fmt::Write::write_fmt(&mut typst, format_args!("\"{c}\""));
            }
            typst.push_str("]#h(3pt, weak: false) ");
        }
        typst.push_str("]\n\n");
    }
    (typst, said)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r7_layout_rejects_a_partial_trailing_word() {
        let empty = [0; 8];
        assert!(read_laid(&empty).is_some());
        for extra in 1..=3 {
            let mut bytes = empty.to_vec();
            bytes.resize(empty.len() + extra, 1);
            assert!(read_laid(&bytes).is_none(), "{extra} extra bytes");
        }
    }

    #[test]
    fn r6_typing_preview_has_an_ordinary_space_in_each_style() {
        let mut printer = Printer {
            helper: None,
            typst: String::new(),
            pictures: Vec::new(),
            given: HashSet::new(),
            weight: 0,
            fresh: false,
            paper: ([255; 3], [0; 3]),
        };
        let letters = printer.letters("Liberation Mono", 1.0).unwrap();
        for look in [[false, false], [false, true], [true, false], [true, true]] {
            assert!(
                letters
                    .drawn
                    .get(&(' ', look))
                    .is_some_and(|ink| ink.width > 1)
            );
        }
    }

    #[test]
    fn r5_a_waiting_draw_does_not_drop_the_next_layout() {
        let (send, inbox) = mpsc::channel();
        let (outbox, answers) = mpsc::channel();
        let (turn, cut) = (1, sample_cut());
        send.send(Ask::LayOut {
            turn: 2,
            typst: "The new chapter.".into(),
            pictures: Vec::new(),
        })
        .unwrap();
        send.send(Ask::Draw {
            turn,
            cuts: vec![cut],
        })
        .unwrap();
        drop(send);
        let mut helper = big_helper();
        helper.lay_out("The old chapter.").unwrap();
        helper.kib = 0;
        Printer {
            helper: Some(helper),
            typst: "The old chapter.".into(),
            pictures: Vec::new(),
            given: HashSet::new(),
            weight: 0,
            fresh: true,
            paper: ([255; 3], [0; 3]),
        }
        .run(&inbox, &outbox);
        let answers: Vec<_> = answers.try_iter().collect();
        assert!(matches!(
            answers.as_slice(),
            [Told::Drawn(1, _), Told::Laid(2, _)]
        ));
    }

    #[test]
    fn r5_scrolling_reuses_a_large_current_layout() {
        let mut helper = big_helper();
        helper.lay_out("A long chapter.").unwrap();
        let id = helper.child.id();
        let mut printer = Printer {
            helper: Some(helper),
            typst: "A long chapter.".into(),
            pictures: Vec::new(),
            given: HashSet::new(),
            weight: 0,
            fresh: true,
            paper: ([255; 3], [0; 3]),
        };
        for _ in 0..2 {
            assert_eq!(printer.draw(&[sample_cut()]).unwrap().len(), 1);
            assert_eq!(printer.helper.as_ref().unwrap().child.id(), id);
        }
    }

    fn sample_cut() -> Cut {
        Cut {
            page: 0,
            scale: 1.0,
            x: 0,
            y: 0,
            width: 20,
            height: 10,
        }
    }

    #[test]
    fn desk_fix_redraw_after_bad_chapter() {
        let press = Press::start(([255; 3], [0; 3])).unwrap();
        let receive = || {
            press
                .told
                .recv_timeout(std::time::Duration::from_secs(90))
                .unwrap()
        };
        let layout = |turn, text: &str| {
            press.ask(Ask::LayOut {
                turn,
                typst: text.into(),
                pictures: Vec::new(),
            });
            receive()
        };
        assert!(matches!(layout(1, "Ink."), Told::Laid(1, _)));
        assert!(matches!(layout(2, "#let ="), Told::Unreadable(2, _)));
        press.ask(Ask::Draw {
            turn: 1,
            cuts: vec![Cut {
                page: 0,
                scale: 1.0,
                x: 0,
                y: 0,
                width: 20,
                height: 10,
            }],
        });
        assert!(matches!(receive(),Told::Drawn(1,pixels) if pixels.len()==1));
    }
    #[test]
    fn an_answer_that_makes_no_sense_is_refused() {
        let words =
            |words: &[u32]| -> Vec<u8> { words.iter().flat_map(|w| w.to_le_bytes()).collect() };
        let page = [1, 200f32.to_bits(), 100f32.to_bits(), 3];
        let letter = Letter {
            page: 0,
            piece: 40,
            from: 0,
            len: 1,
            x: 10.0,
            baseline: 20.0,
            width: 6.0,
            size: 12.0,
        };
        let mut good = page.to_vec();
        good.push(1);
        good.extend(letter.words());
        let laid = read_laid(&words(&good)).unwrap();
        assert_eq!(laid.letters, [letter]);
        assert_eq!(laid.pages[0].number, 3);
        assert!(read_laid(&words(&good[..good.len() - 1])).is_none());
        assert!(read_laid(&words(&[&good[..], &[0]].concat())).is_none());
        let mut elsewhere = good.clone();
        elsewhere[5] = 1; // a page there isn't
        assert!(read_laid(&words(&elsewhere)).is_none());
        let mut endless = good.clone();
        endless[9] = f32::NAN.to_bits();
        assert!(read_laid(&words(&endless)).is_none());
        assert!(read_laid(&words(&[u32::MAX])).is_none());
    }

    #[test]
    fn paper_and_ink_take_the_place_of_white_and_black() {
        let mut rgba = [255, 255, 255, 255, 0, 0, 0, 255];
        on_paper(&mut rgba, ([240, 238, 230], [20, 30, 40]));
        assert_eq!(rgba, [240, 238, 230, 255, 20, 30, 40, 255]);
    }

    /// A helper that lays out one page and is big at once.
    fn big_helper() -> Helper {
        let (ours, theirs) = UnixStream::pair().unwrap();
        std::thread::spawn(move || {
            let mut pipe = &theirs;
            while let Ok(ask) = read_words::<7>(&mut pipe) {
                let [_, what, a, _, _, _, sides] = ask;
                let answer: Vec<u8> = if what == LAY_OUT {
                    pipe.read_exact(&mut vec![0; a as usize]).unwrap();
                    let page = [1, 200f32.to_bits(), 100f32.to_bits(), 1, 0];
                    page.iter().flat_map(|w| w.to_le_bytes()).collect()
                } else {
                    vec![0; (sides >> 16) as usize * (sides & 0xffff) as usize * 4]
                };
                let kib = ENOUGH_KIB + 1;
                let told = [VERSION, what, FINE, answer.len() as u32, kib];
                write_words(&mut pipe, &told).unwrap();
                pipe.write_all(&answer).unwrap();
            }
        });
        Helper {
            child: Command::new("true").spawn().unwrap(),
            pipe: ours,
            kib: 0,
        }
    }

    #[test]
    fn a_helper_that_grew_big_still_draws_what_it_laid_out() {
        let mut printer = Printer {
            helper: Some(big_helper()),
            typst: "A long chapter.".into(),
            pictures: Vec::new(),
            given: HashSet::new(),
            weight: 0,
            fresh: false,
            paper: ([255; 3], [0; 3]),
        };
        let cut = Cut {
            page: 0,
            scale: 1.0,
            x: 0,
            y: 0,
            width: 20,
            height: 10,
        };
        let drawn = printer.draw(&[cut, cut]).unwrap();
        assert_eq!(drawn.len(), 2);
    }
}
