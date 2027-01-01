//! The chapter as it will print, to read and to type on. The words, the cursor
//! and Undo are the scene's own ([`Editor`]); this only shows them another way.
//!
//! `wros-page` lays the chapter out. Until its new page is here, what was typed
//! is drawn into the old one with the page's own letters.

use super::text_pictures::{Album, hash_of};
use super::*;
use crate::display::FramePictures;
use crate::page_worker::places::{At, Band, Places};
use crate::page_worker::{Ask, Cut, Laid, Letters, PageSize, Paper, Press, Told};
use grimoire_core::export::page::{self as leaf, Chapter};
use ratatui::Frame;
use ratatui::style::Style;
use ratatui::widgets::{Paragraph, Wrap};
use std::cell::RefCell;
use wros_wayland::image::{Bitmap, Placement};

/// A cell of the screen, in pixels.
const CELL: (f32, f32) = (8.0, 16.0);
/// Pixels to the point where there's room for the whole page.
const LARGEST: f32 = 1.4;
/// Between two pages, and around them, in pixels.
const GAP: f32 = 16.0;
/// Pictures are strips of a page this high, so a letter typed changes few.
const STRIP: u32 = 128;
/// Paper that is easy on the eyes beside a dark screen.
const PAPER: Paper = ([238, 239, 230], [24, 28, 24]);
/// How long a key that goes by the page's rows waits for them.
const SOON: Duration = Duration::from_millis(if cfg!(test) { 20_000 } else { 400 });
const CARET: [u8; 4] = [40, 120, 70, 255];
const SELECTED: [u8; 4] = [90, 190, 130, 90];
const LOCKED: &str = "this can't be changed on the page · Enter opens it in Source";

/// The pictures of a chapter may have this many dots together. What is over it
/// shows as words: a small laptop has no room for more.
const CHAPTER_DOTS: u64 = 40_000_000;

/// A strip of a page.
struct Part {
    cut: Cut,
    looks: u64,
    bitmap: Arc<Bitmap>,
}

/// A chapter, laid out.
struct Sheets {
    revision: Revision,
    lines: Vec<String>,
    /// The empty line that has a place of its own.
    empty: Option<usize>,
    scenes: Vec<(usize, PathBuf)>,
    chapter: Chapter,
    pages: Vec<PageSize>,
    places: Places,
    scale: f32,
    parts: Vec<Part>,
}

#[derive(Clone, PartialEq)]
struct Revision {
    scene: PathBuf,
    words: u64,
    manuscript: u64,
    meta: project::ProjectMeta,
    names: Arc<HashMap<String, String>>,
}

/// What was typed since the page was laid out: in one line, `out` chars gone
/// from `at` and these letters in their place.
#[derive(Debug, PartialEq, Eq)]
struct Typed {
    line: usize,
    at: usize,
    out: usize,
    new: String,
}

fn typed(old: &[String], new: &[String]) -> Option<Typed> {
    if old.len() != new.len() {
        return None;
    }
    let mut changed = (0..old.len()).filter(|&i| old[i] != new[i]);
    let line = changed.next()?;
    if changed.next().is_some() {
        return None;
    }
    let (a, b): (Vec<char>, Vec<char>) = (old[line].chars().collect(), new[line].chars().collect());
    let at = a.iter().zip(&b).take_while(|(a, b)| a == b).count();
    let room = a.len().min(b.len()) - at;
    let same = (a.iter().rev().zip(b.iter().rev()))
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    Some(Typed {
        line,
        at,
        out: a.len() - same - at,
        new: b[at..b.len() - same].iter().collect(),
    })
}

/// The letters drawn into the old page.
struct Echo {
    lines_seen: u64,
    end: At,
    /// Where it lies, in pixels of the page.
    page: u32,
    x: i32,
    y: i32,
    bitmap: Arc<Bitmap>,
    /// Where the cursor goes after them, in points.
    caret: Band,
}

#[derive(Default)]
pub(crate) struct PageView {
    /// Is the page what the writer types on? If not, it may stand beside.
    pub(crate) on: bool,
    pub(crate) beside: bool,
    press: Option<Press>,
    turn: u64,
    /// Asked for, and not here yet.
    asked: Option<(u64, Sheets)>,
    /// Laid out, without its pictures yet.
    coming: Option<(u64, Sheets)>,
    shown: Option<Sheets>,
    letters: Option<Letters>,
    letters_for: Option<(u32, bool)>,
    drawing: bool,
    echo: Option<Echo>,
    /// Pixels above the top of the view.
    scroll: f32,
    /// The wheel looks elsewhere until the cursor moves.
    looking: bool,
    caret: Option<(PathBuf, usize, usize)>,
    /// How far along Up and Down aim, in points.
    goal: Option<(At, f32)>,
    pub(crate) area: Rect,
    drawn: bool,
    /// Something to tell the writer.
    says: Option<String>,
    /// The words the last page failed for.
    failed: Option<Revision>,
    album: Album,
    /// Where in its cell the pointer is, in pixels.
    pub(crate) in_cell: Option<(u16, u16)>,
}

impl Sheets {
    fn top_of(&self, page: u32) -> f32 {
        let above = self.pages.iter().take(page as usize);
        GAP + above
            .map(|p| (p.height * self.scale).round() + GAP)
            .sum::<f32>()
    }

    fn height(&self) -> f32 {
        self.top_of(self.pages.len() as u32)
    }

    fn clamp_scroll(&self, scroll: f32, high: f32) -> f32 {
        scroll.clamp(0.0, (self.height() - high).max(0.0)).round()
    }

    fn left(&self, page: u32, area: Rect) -> f32 {
        let width = self.pages.get(page as usize).map_or(0.0, |p| p.width);
        let room = f32::from(area.width) * CELL.0 - (width * self.scale).round();
        (room / 2.0).max(0.0).floor()
    }

    /// The strips between `scroll` and `high` pixels under it.
    fn in_view(&self, scroll: f32, high: f32) -> Vec<Cut> {
        let mut cuts = Vec::new();
        for (n, page) in self.pages.iter().enumerate() {
            let n = n as u32;
            let top = self.top_of(n);
            let width = (page.width * self.scale).round() as u32;
            let height = (page.height * self.scale).round() as u32;
            let mut y = 0;
            while y < height {
                let strip = STRIP.min(height - y);
                let at = top + y as f32;
                if at < scroll + high && at + strip as f32 > scroll {
                    cuts.push(Cut {
                        page: n,
                        scale: self.scale,
                        x: 0,
                        y,
                        width,
                        height: strip,
                    });
                }
                y += strip;
            }
        }
        cuts
    }

    fn part(&self, cut: Cut) -> Option<&Part> {
        self.parts.iter().find(|p| p.cut == cut)
    }

    fn missing(&self, cuts: &[Cut]) -> Vec<Cut> {
        let gone = |c: &&Cut| self.part(**c).is_none();
        cuts.iter().filter(gone).copied().collect()
    }

    fn index_of(&self, scene: &Path) -> Option<usize> {
        self.scenes.iter().find(|(_, p)| p == scene).map(|s| s.0)
    }

    fn pixel(&self, page: u32, x: i32, y: i32) -> Option<[u8; 4]> {
        let (x, y) = (u32::try_from(x).ok()?, u32::try_from(y).ok()?);
        let part = self.parts.iter().find(|p| {
            let rows = p.cut.y..p.cut.y + p.cut.height;
            p.cut.page == page && rows.contains(&y)
        })?;
        part.bitmap.pixel(x, y - part.cut.y)
    }
}

fn picture(cut: Cut, rgba: &[u8]) -> Option<Arc<Bitmap>> {
    let mut bitmap = Bitmap::allocate(cut.width, cut.height)?;
    bitmap.pixels_mut().copy_from_slice(rgba);
    Some(Arc::new(bitmap))
}

impl PageView {
    pub(crate) fn wanted(&self) -> bool {
        self.on || self.beside
    }

    /// Something is on its way, and the screen should be looked at soon.
    pub(crate) fn busy(&self) -> bool {
        self.wanted() && (self.asked.is_some() || self.drawing)
    }

    fn close(&mut self) {
        *self = PageView {
            in_cell: self.in_cell,
            turn: self.turn,
            ..PageView::default()
        };
    }

    #[cfg(test)]
    pub(crate) fn press_is(&mut self, press: Press) {
        self.press = Some(press);
    }

    #[cfg(test)]
    pub(crate) fn has_echo(&self) -> bool {
        self.echo.is_some()
    }

    fn ask(&mut self, ask: Ask) -> bool {
        if self.press.is_none() {
            match Press::start(PAPER) {
                Ok(press) => self.press = Some(press),
                Err(e) => {
                    self.says = Some(format!("the page can't be shown: {e}"));
                    return false;
                }
            }
        }
        if self.press.as_ref().is_some_and(|p| p.ask(ask)) {
            return true;
        }
        self.disconnected();
        false
    }

    fn disconnected(&mut self) {
        self.press = None;
        self.letters_for = None;
        self.stopped("The page helper stopped. Your words are safe.".into());
    }

    fn stopped(&mut self, message: String) {
        let asked = self.asked.take();
        let coming = self.coming.take();
        if let Some((_, sheets)) = asked.or(coming) {
            self.failed = Some(sheets.revision);
        } else if self.failed.is_none() {
            self.failed = self.shown.as_ref().map(|s| s.revision.clone());
        }
        self.drawing = false;
        self.says = Some(message);
    }

    /// What the page's helper has said since.
    fn hear(&mut self) {
        while let Some(press) = &self.press {
            let told = match press.told.try_recv() {
                Ok(told) => told,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.disconnected();
                    break;
                }
            };
            match told {
                Told::Letters(letters) => self.letters = Some(letters),
                Told::Laid(turn, laid) => self.laid(turn, laid),
                Told::Unreadable(turn, why) => {
                    if let Some((_, sheets)) = self.asked.take_if(|a| a.0 == turn) {
                        self.failed = Some(sheets.revision);
                        self.drawing = false;
                        self.says = Some(format!("the page can't be laid out: {why}"));
                    }
                }
                Told::Drawn(turn, drawn) => self.drawn(turn, drawn),
                Told::Gone(why) => self.stopped(format!("{why} · your words are safe")),
            }
        }
    }

    fn laid(&mut self, turn: u64, laid: Laid) {
        let Some((_, mut sheets)) = self.asked.take_if(|a| a.0 == turn) else {
            return;
        };
        sheets.places = Places::new(&sheets.chapter, &laid.letters);
        sheets.pages = laid.pages;
        self.failed = None;
        self.coming = Some((turn, sheets));
        self.drawing = false;
    }

    /// Pictures of the page that is coming, or of the one there is.
    fn drawn(&mut self, turn: u64, drawn: Vec<(Cut, Vec<u8>)>) {
        self.drawing = false;
        if let Some((_, mut sheets)) = self.coming.take_if(|c| c.0 == turn) {
            // What didn't change isn't copied again.
            let mut old = self.shown.take().map(|s| s.parts).unwrap_or_default();
            let mut fresh = Vec::new();
            for (cut, rgba) in drawn {
                let looks = hash_of(&rgba);
                match old.iter().position(|p| p.looks == looks && p.cut == cut) {
                    Some(i) => sheets.parts.push(old.swap_remove(i)),
                    None => fresh.push((cut, looks, rgba)),
                }
            }
            // Those that did make room first.
            drop(old);
            self.echo = None;
            for (cut, looks, rgba) in fresh {
                if let Some(bitmap) = picture(cut, &rgba) {
                    sheets.parts.push(Part { cut, looks, bitmap });
                }
            }
            self.shown = Some(sheets);
        } else if let Some(sheets) = &mut self.shown
            && turn == self.turn
        {
            for (cut, rgba) in drawn {
                if sheets.part(cut).is_none()
                    && let Some(bitmap) = picture(cut, &rgba)
                {
                    let looks = hash_of(&rgba);
                    sheets.parts.push(Part { cut, looks, bitmap });
                }
            }
        }
    }

    /// Pictures of what is in view and isn't drawn yet.
    fn draws(&mut self, area: Rect) {
        let high = f32::from(area.height) * CELL.1;
        if self.drawing || self.press.is_none() {
            return;
        }
        if self.coming.is_none()
            && let Some(sheets) = &mut self.shown
        {
            // Those far out of sight make room for the others.
            let near = sheets.in_view(self.scroll - high / 2.0, high * 2.0);
            sheets.parts.retain(|p| near.contains(&p.cut));
        }
        let (turn, sheets) = match (&self.coming, &self.shown) {
            (Some((turn, sheets)), _) => (*turn, sheets),
            (None, Some(sheets)) if self.asked.is_none() => (self.turn, sheets),
            _ => return,
        };
        let scroll = sheets.clamp_scroll(self.scroll, high);
        let cuts = sheets.missing(&sheets.in_view(scroll, high));
        if cuts.is_empty() {
            // A page with nothing in view would never be shown.
            if let Some((_, sheets)) = self.coming.take() {
                self.scroll = scroll;
                self.shown = Some(sheets);
                self.echo = None;
            }
            return;
        }
        self.drawing = self.ask(Ask::Draw { turn, cuts });
    }
}

/// Where the cursor of a scene is.
fn here(scene: usize, editor: &Editor) -> At {
    At {
        scene,
        line: editor.cy,
        col: editor.cx,
    }
}

impl App {
    pub(crate) fn page_busy(&self) -> bool {
        self.page_view.busy() || self.big_letters.busy() || self.text_pictures.busy()
    }

    pub(crate) fn page_beside(&self) -> bool {
        self.page_view.beside
    }

    /// *View › Writing view › Page*.
    pub(crate) fn toggle_page(&mut self) {
        if self.page_view.on {
            self.page_view.close();
            self.last_caret = None;
            self.msg = "back to the text".into();
        } else if self.page_can_open() {
            self.page_view.on = true;
            self.msg = "the page, as it will print · type on it as in the text".into();
        }
    }

    /// *View › Writing view › Page beside*.
    pub(crate) fn toggle_page_beside(&mut self) {
        if self.page_view.beside {
            self.page_view.close();
        } else if self.page_can_open() {
            self.page_view.beside = true;
            self.codex = None;
            self.beside = None;
        }
    }

    /// Start from nothing, or say why not.
    fn page_can_open(&mut self) -> bool {
        // Tests put their own helper in.
        let helper = self.page_view.press.is_some() || crate::page_worker::available();
        let why = if self.open.is_none() {
            "open a scene first, then its page"
        } else if self.linux_console {
            "the page needs the desk · the console has text only"
        } else if !helper {
            "this WrOS came without the page's helper"
        } else {
            let press = self.page_view.press.take();
            self.page_view.close();
            self.page_view.press = press;
            return true;
        };
        self.msg = why.into();
        false
    }

    /// Is the page what the keys and the pointer are for?
    pub(crate) fn on_page(&self) -> bool {
        self.page_view.on
            && self.page_view.drawn
            && !self.page_view.area.is_empty()
            && self.views.active == Pane::Primary
    }

    fn page_revision(&self, open: usize) -> Revision {
        Revision {
            scene: self.project.nodes[open].path.clone(),
            words: hash_of(&self.editor.lines),
            manuscript: leaf::layout_revision(&self.project, open),
            meta: self.project.meta.clone(),
            names: Arc::clone(&self.editor.names),
        }
    }

    /// Ask for the page of what the scene says now, unless it is asked for.
    fn page_asks(&mut self, area: Rect) {
        let Some(open) = self.open else {
            return;
        };
        let line = self.editor.cy;
        let empty = self.editor.lines.get(line);
        let empty = empty.is_some_and(|l| l.trim().is_empty()).then_some(line);
        let view = &self.page_view;
        let newest = (view.asked.as_ref().map(|a| &a.1))
            .or(view.coming.as_ref().map(|c| &c.1))
            .or(view.shown.as_ref());
        let room = f32::from(area.width) * CELL.0 - 2.0 * GAP;
        let wide = newest
            .and_then(|s| s.pages.first())
            .map_or(612.0, |p| p.width);
        let scale = (((room / wide).min(LARGEST) * 50.0).floor() / 50.0).max(0.3);
        if view.asked.is_some() || view.coming.is_some() {
            return;
        }
        let revision = self.page_revision(open);
        let same = newest.is_some_and(|s| {
            s.revision == revision
                && (empty.is_none() || s.empty == empty)
                && (s.pages.is_empty() || s.scale == scale)
        });
        // One at a time: the next is for what the scene says then.
        if (same && view.press.is_some()) || view.failed.as_ref() == Some(&revision) {
            return;
        }
        let names = Arc::clone(&self.editor.names);
        let root = self.project.root.clone();
        let album = RefCell::new(std::mem::take(&mut self.page_view.album));
        // Those that are on this page, and their dots together.
        let used = RefCell::new((HashMap::new(), 0));
        let held = |file: &str| {
            let (held, at) = album.borrow_mut().find(&root, file)?;
            let mut used = used.borrow_mut();
            if !used.0.contains_key(&held.name) {
                if used.1 + held.facts.dots() > CHAPTER_DOTS {
                    return None;
                }
                used.1 += held.facts.dots();
                used.0.insert(held.name.clone(), at);
            }
            Some(held)
        };
        let now = leaf::Open {
            scene: open,
            lines: &self.editor.lines,
            line,
        };
        let name = |key: &str| names.get(key).cloned();
        let chapter = leaf::chapter(&self.project, &now, &name, &held);
        self.page_view.album = album.into_inner();
        let Some(chapter) = chapter else {
            return;
        };
        let (mut files, _) = used.into_inner();
        let pictures = (chapter.pictures.iter())
            .filter_map(|name| files.remove_entry(name))
            .collect();
        let typewriter = chapter.typewriter;
        let typst = chapter.typst.clone();
        let sheets = Sheets {
            revision,
            lines: self.editor.lines.clone(),
            empty,
            scenes: (chapter.scenes.iter())
                .map(|&i| (i, self.project.nodes[i].path.clone()))
                .collect(),
            chapter,
            pages: Vec::new(),
            places: Places::default(),
            scale,
            parts: Vec::new(),
        };
        let view = &mut self.page_view;
        let letters_for = Some((scale.to_bits(), typewriter));
        if view.letters_for != letters_for {
            view.letters_for = letters_for;
            view.letters = None;
            let font = if typewriter {
                "Liberation Mono"
            } else {
                "Liberation Serif"
            };
            if !view.ask(Ask::Letters { font, scale }) {
                view.letters_for = None;
                return;
            }
        }
        view.turn += 1;
        let turn = view.turn;
        if view.ask(Ask::LayOut {
            turn,
            typst,
            pictures,
        }) {
            view.asked = Some((turn, sheets));
        }
    }

    /// The open scene's number on the page that is shown, if it is on it.
    fn on_sheet(&self) -> Option<usize> {
        let path = &self.project.nodes[self.open?].path;
        self.page_view.shown.as_ref()?.index_of(path)
    }

    /// Was the page laid out with this scene open?
    fn page_is_ours(&self) -> bool {
        let path = self.open.map(|i| &self.project.nodes[i].path);
        let shown = self.page_view.shown.as_ref();
        shown.is_some_and(|s| Some(&s.revision.scene) == path)
    }

    /// Does the page show exactly what the scene says?
    pub(crate) fn page_is_new(&self) -> bool {
        self.open
            .zip(self.page_view.shown.as_ref())
            .is_some_and(|(open, shown)| shown.revision == self.page_revision(open))
    }

    /// Draw what was typed into the page there is.
    fn page_echo(&mut self) {
        let (Some(scene), Some(sheets)) = (self.on_sheet(), &self.page_view.shown) else {
            self.page_view.echo = None;
            return;
        };
        if !self.page_is_ours() || self.page_is_new() {
            self.page_view.echo = None;
            return;
        }
        let now = hash_of(&self.editor.lines);
        let echo = self.page_view.echo.as_ref();
        if echo.is_some_and(|e| e.lines_seen == now) {
            return;
        }
        let look = self.editor.look();
        let echo = typed(&sheets.lines, &self.editor.lines).and_then(|typed| {
            let letters = self.page_view.letters.as_ref()?;
            draw_echo(sheets, letters, scene, &typed, look, now)
        });
        // What can't be drawn waits for the page, a blink of an eye away.
        self.page_view.echo = echo;
    }

    /// Where the cursor is on the pages, in points.
    fn page_caret(&self) -> Option<Band> {
        let scene = self.on_sheet()?;
        if self.page_is_new() || !self.page_is_ours() {
            let sheets = self.page_view.shown.as_ref()?;
            return sheets.places.caret(here(scene, &self.editor));
        }
        let echo = self.page_view.echo.as_ref()?;
        (echo.end == here(scene, &self.editor)).then_some(echo.caret)
    }

    /// Keep the cursor in view when it has moved.
    fn page_follows(&mut self, area: Rect) {
        let high = f32::from(area.height) * CELL.1;
        let Some(open) = self.open else {
            return;
        };
        let path = self.project.nodes[open].path.clone();
        let at = Some((path, self.editor.cy, self.editor.cx));
        let caret = self.page_caret();
        let view = &mut self.page_view;
        if view.caret != at {
            view.looking = false;
        }
        let Some(sheets) = &view.shown else {
            return;
        };
        if let Some(caret) = caret.filter(|_| !view.looking) {
            let top = sheets.top_of(caret.page) + caret.top * sheets.scale;
            let bottom = sheets.top_of(caret.page) + caret.bottom * sheets.scale;
            let room = (high / 5.0).min(72.0);
            if top - room < view.scroll {
                view.scroll = top - room;
            } else if bottom + room > view.scroll + high {
                view.scroll = bottom + room - high;
            }
            view.caret = at;
        }
        view.scroll = sheets.clamp_scroll(view.scroll, high);
    }

    /// The page with what was typed last is a blink of an eye away, and its rows
    /// are the ones a writer sees. Wait for it, but not for long.
    fn page_catches_up(&mut self) -> bool {
        let Some(open) = self.open else {
            return false;
        };
        let now = self.page_revision(open);
        let until = Instant::now() + SOON;
        loop {
            let view = &mut self.page_view;
            view.hear();
            if view.shown.as_ref().is_some_and(|s| s.revision == now) {
                return true;
            }
            let area = view.area;
            self.page_asks(area);
            self.page_view.draws(area);
            if !self.page_view.busy() || Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The row the cursor goes to with Up, Down and their like. False: the
    /// text's own rows will do.
    pub(crate) fn page_move(&mut self, key: Key) -> bool {
        if !matches!(
            key,
            Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Home | Key::End
        ) {
            self.page_view.goal = None;
            return false;
        }
        if !self.on_page() || !self.page_catches_up() {
            return false;
        }
        let (Some(scene), Some(sheets)) = (self.on_sheet(), &self.page_view.shown) else {
            return false;
        };
        let at = here(scene, &self.editor);
        let places = &sheets.places;
        let Some(caret) = places.caret(at) else {
            return false;
        };
        // It holds for as long as nothing else moved the cursor.
        let goal = self.page_view.goal.take().filter(|g| g.0 == at);
        let x = goal.map_or(caret.left, |g| g.1);
        let to = match key {
            Key::Home => places.ends(at).map(|e| e.0),
            Key::End => places.ends(at).map(|e| e.1),
            Key::Up => places.row_from(at, -1, x),
            Key::Down => places.row_from(at, 1, x),
            _ => {
                let high = f32::from(self.page_view.area.height) * CELL.1 / sheets.scale;
                // Rows are nearly twice as far apart as they are high.
                let rows = (high * 0.8 / (caret.bottom - caret.top).max(1.0) / 1.8).max(1.0);
                let step = if key == Key::PageUp { -1 } else { 1 };
                let mut to = None;
                for _ in 0..rows as usize {
                    match places.row_from(to.unwrap_or(at), step, x) {
                        Some(next) => to = Some(next),
                        None => break,
                    }
                }
                to
            }
        };
        // Past the first row or the last: as in the text.
        let Some(to) = to else {
            return false;
        };
        if to.scene == scene {
            let col = self.editor.stand(to.line, to.col);
            self.editor.reach(to.line, col);
        } else if self.editor.selection_anchor().is_none() {
            // A selection ends with its scene.
            self.page_goes_to(to);
        }
        if !matches!(key, Key::Home | Key::End) {
            self.page_view.goal = self.on_sheet().map(|s| (here(s, &self.editor), x));
        }
        true
    }

    /// Put the cursor somewhere on the page, in another scene if need be.
    fn page_goes_to(&mut self, to: At) {
        let Some(sheets) = &self.page_view.shown else {
            return;
        };
        let Some((_, path)) = sheets.scenes.iter().find(|s| s.0 == to.scene) else {
            return;
        };
        // The outline may have been read again since.
        let Some(idx) = self.project.nodes.iter().position(|n| n.path == *path) else {
            return;
        };
        if self.open != Some(idx) {
            self.open_scene(idx);
            if self.open != Some(idx) {
                return;
            }
        }
        let col = self.editor.stand(to.line, to.col);
        self.editor.place(to.line, col);
    }

    /// The place on the page under a cell of the screen.
    fn page_place(&self, x: u16, y: u16) -> Option<At> {
        let view = &self.page_view;
        let sheets = view.shown.as_ref()?;
        let area = view.area;
        let x = x.clamp(area.x, area.right().saturating_sub(1)) - area.x;
        let y = y.clamp(area.y, area.bottom().saturating_sub(1)) - area.y;
        let (px, py) = view.in_cell.unwrap_or((4, 8));
        let x = f32::from(x) * CELL.0 + f32::from(px);
        let y = f32::from(y) * CELL.1 + f32::from(py) + view.scroll;
        // In the gap, the page above.
        let page = (0..sheets.pages.len() as u32)
            .rev()
            .find(|&n| sheets.top_of(n) <= y)
            .unwrap_or(0);
        let left = (x - sheets.left(page, area)) / sheets.scale;
        let top = (y - sheets.top_of(page)) / sheets.scale;
        let above = || {
            (0..page)
                .rev()
                .find_map(|n| sheets.places.at(n, left, f32::MAX))
        };
        sheets.places.at(page, left, top).or_else(above)
    }

    /// A click, or a drag, on the page. False: there is no page.
    pub(crate) fn page_pointer(&mut self, x: u16, y: u16, drag: bool) -> bool {
        if !self.on_page() {
            return false;
        }
        self.page_view.goal = None;
        if !self.page_is_new() {
            return true;
        }
        let Some(to) = self.page_place(x, y) else {
            return true;
        };
        if !drag {
            self.page_goes_to(to);
            self.editor.extend_from_here();
        } else if self.on_sheet() == Some(to.scene) {
            self.editor.extend_from_here();
            let col = self.editor.stand(to.line, to.col);
            self.editor.reach(to.line, col);
        }
        true
    }

    pub(crate) fn page_wheel(&mut self, x: u16, y: u16, down: bool) -> bool {
        let view = &mut self.page_view;
        if !view.wanted() || !view.drawn || !hit(view.area, x, y) {
            return false;
        }
        view.scroll += if down { 72.0 } else { -72.0 };
        view.looking = true;
        true
    }

    /// Keys that mean something else on what the page can't change. True: it
    /// is dealt with.
    pub(crate) fn page_keeps(&mut self, key: Option<Key>) -> bool {
        if key.is_some_and(|key| {
            !matches!(
                key,
                Key::Char(_) | Key::Enter | Key::Backspace | Key::Delete
            )
        }) || !self.on_page()
        {
            return false;
        }
        let line = self.editor.cy;
        let selection = self.editor.selection();
        let (first, last) = if let Some(((first, _), (last, _))) = selection {
            (first, last)
        } else {
            let face = self.editor.face(line);
            match key {
                Some(Key::Backspace) if face.slot(self.editor.cx) == 0 => {
                    (line.saturating_sub(1), line)
                }
                Some(Key::Delete)
                    if face.slot(self.editor.cx) == face.cells.len()
                        && line + 1 < self.editor.lines.len() =>
                {
                    (line, line + 1)
                }
                _ => (line, line),
            }
        };
        // Use the current text even if the drawn page is behind it.
        let locked = self.editor.has_source_in(first..=last);
        if locked && key == Some(Key::Enter) && selection.is_none() {
            self.open_source();
        } else if locked {
            self.msg = LOCKED.into();
        }
        locked
    }
}

/// The row with what was typed in it: the letters after it move aside.
fn draw_echo(
    sheets: &Sheets,
    letters: &Letters,
    scene: usize,
    typed: &Typed,
    look: [bool; 2],
    lines_seen: u64,
) -> Option<Echo> {
    if letters.scale != sheets.scale {
        return None;
    }
    let at = |col| At {
        scene,
        line: typed.line,
        col,
    };
    let from = sheets.places.caret(at(typed.at))?;
    let rest = sheets.places.after(at(typed.at + typed.out))?;
    if (rest.page, rest.top) != (from.page, from.top) || rest.left < from.left {
        return None;
    }
    let inks: Vec<_> = typed
        .new
        .chars()
        .map(|c| letters.ink(c, look))
        .collect::<Option<_>>()?;
    let px = |points: f32| (points * sheets.scale).round() as i32;
    let page = sheets.pages.get(from.page as usize)?;
    let (x, y) = (px(from.left), px(from.baseline - letters.above));
    let new: i32 = inks.iter().map(|i| i.width as i32).sum();
    // An italic letter leans a little out of its place.
    let (rest_from, rest_to) = (px(rest.left), px(rest.right) + 2);
    let width = (new + rest_to - rest_from).max(rest_to - x);
    let width = width.min(px(page.width) - x);
    if width <= 0 || y < 0 {
        return None;
    }
    let (wide, high) = (width as usize, letters.height);
    let mut bitmap = Bitmap::allocate(wide as u32, high as u32)?;
    let [r, g, b] = PAPER.0;
    let pixels = bitmap.pixels_mut().as_chunks_mut::<4>().0;
    pixels.fill([r, g, b, 255]);
    let mut left = 0;
    for ink in &inks {
        let rows = ink.rgba.as_chunks::<4>().0.chunks(ink.width.max(1));
        for (row, inked) in rows.enumerate().take(high) {
            for (col, pixel) in inked.iter().enumerate() {
                if left + col < wide {
                    pixels[row * wide + left + col] = *pixel;
                }
            }
        }
        left += ink.width;
    }
    // What stood after it.
    for row in 0..high {
        for col in 0..(rest_to - rest_from).max(0) as usize {
            let to = left + col;
            if to >= wide {
                break;
            }
            let from = (rest_from + col as i32, y + row as i32);
            if let Some(pixel) = sheets.pixel(rest.page, from.0, from.1) {
                pixels[row * wide + to] = pixel;
            }
        }
    }
    let caret = from.left + new as f32 / sheets.scale;
    Some(Echo {
        lines_seen,
        end: at(typed.at + typed.new.chars().count()),
        page: from.page,
        x,
        y,
        bitmap: Arc::new(bitmap),
        caret: Band {
            left: caret,
            right: caret,
            ..from
        },
    })
}

/// The page in `area`. False: there is none to show yet, and the text goes
/// there instead.
pub(crate) fn draw(
    f: &mut Frame,
    app: &mut App,
    area: Rect,
    t: &crate::theme::Theme,
    pictures: &mut FramePictures,
    focused: bool,
) -> bool {
    app.page_view.drawn = false;
    app.page_view.area = area;
    app.page_view.hear();
    app.page_asks(area);
    app.page_echo();
    app.page_follows(area);
    app.page_view.draws(area);
    if let Some(says) = app.page_view.says.take() {
        app.msg = says;
    }
    let typing = app.page_view.on;
    // A box drawn on these cells would be under the page. Where the page is
    // what you type on, the text is there meanwhile.
    let over = app.overlay != Overlay::None;
    let apart = app.bars_apart && app.box_over_the_desk();
    if over && (!apart || matches!(app.overlay, Overlay::Spelling { .. })) {
        return !typing;
    }
    let caret = app.page_caret();
    let selection = app.editor.selection().filter(|_| app.page_is_new());
    let scene = app.on_sheet();
    let Some(sheets) = &app.page_view.shown else {
        if typing {
            return false;
        }
        let words = if app.page_view.failed.is_some() && !app.page_view.busy() {
            "This page can't be laid out. WrOS tries again when the text changes."
        } else {
            "Laying the page out…"
        };
        let wait = Paragraph::new(words)
            .style(Style::default().fg(t.dim))
            .wrap(Wrap { trim: true });
        f.render_widget(wait, area);
        return true;
    };
    // Leave the warning clear of the page pixels, even after the status changes.
    let mut area = area;
    if !app.page_is_new() && area.height > 0 {
        let warning = if app.page_view.failed.is_some() || !app.page_view.busy() {
            "Showing the last good page. Switch to text to see changes."
        } else {
            "Updating the page."
        };
        area.height -= 1;
        f.render_widget(
            Paragraph::new(warning),
            Rect::new(area.x, area.bottom(), area.width, 1),
        );
    }
    app.page_view.drawn = !area.is_empty();
    let scroll = app.page_view.scroll;
    let corner = (
        i32::from(area.x) * CELL.0 as i32,
        i32::from(area.y) * CELL.1 as i32,
    );
    let place = |page: u32, x: i32, y: i32| {
        let left = sheets.left(page, area) as i32;
        let top = (sheets.top_of(page) - scroll) as i32;
        (corner.0 + left + x, corner.1 + top + y)
    };
    let high = f32::from(area.height) * CELL.1;
    for cut in sheets.in_view(scroll, high) {
        let (x, y) = place(cut.page, 0, cut.y as i32);
        pictures.push(match sheets.part(cut) {
            Some(part) => Placement::tile(x, y, area, Arc::clone(&part.bitmap)),
            None => {
                // Paper, until it is drawn.
                let [r, g, b] = PAPER.0;
                Placement::tint(x, y, cut.width, cut.height, [r, g, b, 255], area)
            }
        });
    }
    if let Some(echo) = &app.page_view.echo {
        let (x, y) = place(echo.page, echo.x, echo.y);
        pictures.push(Placement::tile(x, y, area, Arc::clone(&echo.bitmap)));
    }
    let px = |points: f32| (points * sheets.scale).round() as i32;
    let mut band = |band: Band, wide: i32, rgba: [u8; 4]| {
        let (x, y) = place(band.page, px(band.left), px(band.top));
        let high = (px(band.bottom) - px(band.top)).max(1) as u32;
        pictures.push(Placement::tint(x, y, wide.max(1) as u32, high, rgba, area));
    };
    if let (Some(((l0, c0), (l1, c1))), Some(scene)) = (selection, scene) {
        let at = |line, col| At { scene, line, col };
        for taken in sheets.places.between(at(l0, c0), at(l1, c1)) {
            band(taken, px(taken.right) - px(taken.left), SELECTED);
        }
    }
    if let Some(caret) = caret {
        if !typing {
            // Beside the text: a mark in the margin, where the cursor is.
            let margin = Band {
                left: 48.0,
                ..caret
            };
            band(margin, 3, CARET);
        } else if focused && app.overlay == Overlay::None {
            band(caret, 2, CARET);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.split('\n').map(str::to_string).collect()
    }

    #[test]
    fn what_was_typed_is_found() {
        let change =
            |a: &str, b: &str| typed(&lines(a), &lines(b)).map(|t| (t.line, t.at, t.out, t.new));
        let some = |line, at, out, new: &str| Some((line, at, out, new.to_string()));
        assert_eq!(change("a\nlam", "a\nlamp"), some(1, 3, 0, "p"));
        assert_eq!(change("lamp", "lap"), some(0, 2, 1, ""));
        assert_eq!(change("aaa", "aaaa"), some(0, 3, 0, "a"));
        assert_eq!(change("the old lamp", "the lit lamp"), some(0, 4, 3, "lit"));
        assert_eq!(change("a", "a"), None);
        assert_eq!(change("a\nb", "c\nd"), None);
        assert_eq!(change("ab", "a\nb"), None);
    }
}
