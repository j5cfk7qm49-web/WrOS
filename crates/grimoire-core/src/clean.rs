//! A line of working text the way the page shows it: the letters, how each
//! looks, and none of the marks that say so.
//!
//! The text keeps its marks (`*italics*`, `%% notes %%`, `> `). Here they are
//! read into [`Cell`]s, one for each thing the cursor can stand beside, and
//! every change is worked out on the cells: which letters should be there
//! afterwards, in which look. The line that comes back is the one that reads as
//! exactly that. The plain change is tried first, so most of the time nothing
//! but the letters typed has changed.

use crate::letters;
use crate::prose::{self, Run};
use crate::typst_text::{self, What};
use std::ops::Range;

#[cfg(test)]
thread_local! {
    pub(crate) static PARAGRAPH_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Italic, bold.
pub type Look = [bool; 2];
pub const PLAIN: Look = [false; 2];
pub const ITALIC: usize = 0;
pub const BOLD: usize = 1;

/// What a paragraph is, by the sign it begins with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Block {
    #[default]
    Text,
    /// `# `, `## `, … six levels at most.
    Heading(u8),
    /// `> `: a letter, a poem, a quotation.
    Quote,
    /// `• `. A hyphen is the start of a line somebody says as often as not,
    /// so it stays a hyphen.
    Bullet,
    /// `1. `, with its number.
    Number(u32),
}

/// Which side a paragraph keeps to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Side {
    #[default]
    Left,
    Centre,
    Right,
}

const CENTRE: &str = "{.center} ";
const RIGHT: &str = "{.right} ";
pub const BULLET: &str = "• ";

impl Side {
    /// The side a line is set to, and the rest of it.
    pub fn of(line: &str) -> (Side, &str) {
        if let Some(rest) = line.strip_prefix(CENTRE) {
            (Side::Centre, rest)
        } else if let Some(rest) = line.strip_prefix(RIGHT) {
            (Side::Right, rest)
        } else {
            (Side::Left, line)
        }
    }

    pub fn sign(self) -> &'static str {
        match self {
            Side::Left => "",
            Side::Centre => CENTRE,
            Side::Right => RIGHT,
        }
    }
}

impl Block {
    /// The signs that carry their meaning by themselves.
    fn signed(line: &str) -> (Block, usize) {
        if let Some((level, end)) = prose::heading_sign(line) {
            return (Block::Heading(level), end);
        }
        if line.starts_with("> ") {
            return (Block::Quote, 2);
        }
        if line == ">" {
            return (Block::Quote, 1);
        }
        if line.starts_with(BULLET) {
            return (Block::Bullet, BULLET.len());
        }
        (Block::Text, 0)
    }

    pub fn sign(self) -> String {
        match self {
            Block::Text => String::new(),
            Block::Heading(n) => format!("{} ", "#".repeat(usize::from(n.clamp(1, 6)))),
            Block::Quote => "> ".into(),
            Block::Bullet => BULLET.into(),
            Block::Number(n) => format!("{n}. "),
        }
    }

    /// The sign as the page shows it.
    pub fn shown(self) -> String {
        match self {
            Block::Text | Block::Heading(_) => String::new(),
            Block::Quote => "│ ".into(),
            Block::Bullet | Block::Number(_) => self.sign(),
        }
    }
}

/// A number and a dot that could be mistaken for the start of an item.
/// This locates the punctuation, whether or not it belongs to a list.
pub(crate) fn number_dot(text: &str) -> Option<usize> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    (digits > 0 && text.as_bytes().get(digits) == Some(&b'.')).then_some(digits)
}

pub(crate) fn number_escape(text: &str) -> Option<usize> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    (digits > 0 && text[digits..].starts_with(r"\.")).then_some(digits)
}

/// Protect a literal leading number so the same text can be pasted in a list.
pub(crate) fn protect_number(text: &mut String) -> Option<usize> {
    let (side, words) = Side::of(text);
    let dot = number_dot(words)?;
    if !words[dot..].starts_with(". ") {
        return None;
    }
    let dot = side.sign().len() + dot;
    text.insert(dot, '\\');
    Some(dot)
}

fn number(text: &str) -> Option<(u32, usize)> {
    let dot = number_dot(text)?;
    // "02." is the writer's own, and a list would show it as "2."
    (text[dot..].starts_with(". ") && !text.starts_with('0')).then_some(())?;
    Some((text[..dot].parse().ok()?, dot))
}

/// The state before reading a paragraph. Prose, quotations and pictures
/// leave a list open. A heading or scene break closes it. A list starts with
/// "1. " and only its exact successor continues it, even past item 999.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Scan {
    last: u32,
    continued: bool,
}

impl Scan {
    pub(crate) fn next(self) -> u32 {
        self.last.saturating_add(1)
    }

    /// Read a synthetic line whose block is already known, as when a split
    /// or a style change rebuilds an item without the rest of its scene.
    pub(crate) fn for_block(block: Block) -> Self {
        Self {
            last: match block {
                Block::Number(n) => n.saturating_sub(1),
                _ => 0,
            },
            continued: false,
        }
    }

    /// Its block and the byte length of its sign, after any side sign.
    pub(crate) fn kind(self, text: &str) -> (Block, usize) {
        #[cfg(test)]
        PARAGRAPH_READS.set(PARAGRAPH_READS.get() + 1);
        let (_, words) = Side::of(text);
        if !self.continued
            && let Some((n, dot)) = number(words)
            && (words.starts_with("1. ") || n > 1 && self.last.checked_add(1) == Some(n))
        {
            return (Block::Number(n), dot + 2);
        }
        Block::signed(words)
    }

    pub(crate) fn advance(&mut self, text: &str) {
        let (_, words) = Side::of(text);
        let (kind, sign) = self.kind(text);
        match kind {
            Block::Number(n) => self.last = n,
            Block::Heading(_) if !self.continued => self.last = 0,
            _ if !self.continued && prose::is_scene_break(words) => self.last = 0,
            _ => {}
        }
        self.continued = goes_on(&words[sign..], self.continued);
    }

    pub(crate) fn after(mut self, text: &str) -> Self {
        self.advance(text);
        self
    }

    pub(crate) fn is_continued(self) -> bool {
        self.continued
    }

    pub(crate) fn end_line(&mut self) {
        self.continued = false;
    }

    /// Keep an ordinary paragraph ordinary if its number now fits the list.
    /// Returns the character position of the inserted escape.
    pub(crate) fn keep_prose(self, text: &mut String) -> Option<usize> {
        if matches!(self.kind(text).0, Block::Number(_)) {
            return protect_number(text);
        }
        None
    }
}

/// A backslash of its own continues a paragraph. An otherwise empty line
/// can carry on only when it is already inside the paragraph.
pub(crate) fn goes_on(text: &str, continued: bool) -> bool {
    let slashes = text.bytes().rev().take_while(|&b| b == b'\\').count();
    slashes % 2 == 1 && (continued || text.len() > 1)
}

/// An existing continuation sign can be carried to an empty line only
/// when the line is still inside the paragraph.
pub(crate) fn can_carry_break(words: &str, scan: Scan) -> bool {
    scan.is_continued() || Side::of(words).1.len() > scan.kind(words).1
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct At {
    pub(crate) scan: Scan,
    pub(crate) source: bool,
    pub(crate) noted: Noted,
}

/// The notes of a line that go on beyond it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Noted {
    /// It begins in a note that was opened above.
    pub(crate) from: bool,
    /// It ends in one that is closed further down.
    pub(crate) on: bool,
}

/// What [`crate::notes::note_ranges`] says about each of these lines.
pub(crate) fn noted<T: AsRef<str>>(lines: &[T]) -> Vec<Noted> {
    let mut noted = vec![Noted::default(); lines.len()];
    if !lines.iter().any(|line| line.as_ref().contains("%%")) {
        return noted;
    }
    let text = lines.iter().map(AsRef::as_ref).collect::<Vec<_>>();
    let notes = crate::notes::note_ranges(&text.join("\n"));
    let mut notes = notes.into_iter().peekable();
    let mut start = 0;
    for (line, noted) in text.iter().zip(&mut noted) {
        let end = start + line.len();
        while let Some(&(a, b)) = notes.peek().filter(|&&(a, _)| a < end.max(start + 1)) {
            noted.from |= a < start;
            noted.on = b > end;
            if noted.on {
                break;
            }
            notes.next();
        }
        start = end + 1;
    }
    noted
}

impl At {
    pub(crate) fn for_words() -> Self {
        Self {
            scan: Scan {
                continued: true,
                ..Scan::default()
            },
            ..Self::default()
        }
    }

    pub(crate) fn noted(self, from: bool, on: bool) -> Self {
        Self {
            noted: Noted { from, on },
            ..self
        }
    }

    pub(crate) fn for_block(block: Block) -> Self {
        if block == Block::Text {
            Self::for_words()
        } else {
            Self {
                scan: Scan::for_block(block),
                ..Self::default()
            }
        }
    }

    pub(crate) fn kind(self, text: &str) -> (Block, usize) {
        if self.source {
            (Block::Text, 0)
        } else {
            self.scan.kind(text)
        }
    }

    pub(crate) fn after(self, text: &str) -> Scan {
        if self.source {
            let mut scan = self.scan;
            scan.end_line();
            scan
        } else {
            let mut scan = self.scan.after(text);
            // No export has the heading of a private note, so it ends no list.
            if self.noted.from && scan.last == 0 {
                scan.last = self.scan.last;
            }
            scan
        }
    }
}

/// The context of each paragraph, read once from the start of the scene.
pub(crate) fn paragraphs<T: AsRef<str>>(lines: &[T]) -> Vec<At> {
    let mut scan = Scan::default();
    source_lines(lines)
        .into_iter()
        .zip(noted(lines))
        .zip(lines)
        .map(|((source, noted), text)| {
            let at = At {
                scan,
                source,
                noted,
            };
            scan = at.after(text.as_ref());
            at
        })
        .collect()
}

/// The width of a possible source fence.
pub(crate) fn fence(line: &str) -> usize {
    #[cfg(test)]
    PARAGRAPH_READS.set(PARAGRAPH_READS.get() + 1);
    let ticks = line.bytes().take_while(|&b| b == b'`').count();
    if ticks >= 3 && !line[ticks..].contains('`') {
        ticks
    } else {
        0
    }
}

/// For each line that opens a fence of three backticks, the last one of it, if
/// it ends. What stands in between is source. One pass from the end finds all.
pub(crate) fn fence_ends<T: AsRef<str>>(lines: &[T]) -> Vec<Option<usize>> {
    let mut found = std::collections::HashMap::new();
    let mut ends = Vec::with_capacity(lines.len());
    for (y, text) in lines.iter().enumerate().rev() {
        let text = text.as_ref();
        let width = fence(text);
        ends.push(if width > 0 {
            let end = found.get(&width).copied();
            if width == text.len() {
                found.insert(width, y);
            }
            end
        } else {
            None
        });
    }
    ends.reverse();
    ends
}

/// Is a line source?
pub(crate) fn source_lines<T: AsRef<str>>(lines: &[T]) -> Vec<bool> {
    let ends = fence_ends(lines);
    let mut source = vec![false; lines.len()];
    let mut y = 0;
    while y < lines.len() {
        if let Some(end) = ends[y] {
            source[y..=end].fill(true);
            y = end;
        }
        y += 1;
    }
    source
}

/// What a cell stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Word,
    Note,
    Link,
    Cite,
    Footnote,
    Picture,
}

impl Kind {
    /// One thing, however many signs it takes to write.
    pub fn whole(self) -> bool {
        matches!(self, Kind::Cite | Kind::Footnote | Kind::Picture)
    }
}

/// One thing the page shows: a letter, or a citation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// Its chars in the line, with the backslash that may stand before it.
    pub from: usize,
    pub to: usize,
    pub c: char,
    pub look: Look,
    pub kind: Kind,
    /// Which of the line's wraps it is in.
    wrap: Option<usize>,
}

/// Signs around some words that belong to them: a note's fences, a link's
/// brackets. A note that goes on in another line has a fence less here, or none.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Wrap {
    from: usize,
    open: usize,
    close: usize,
    to: usize,
}

impl Wrap {
    /// Is a fence of it in another line?
    fn goes_on(&self) -> bool {
        self.from == self.open || self.close == self.to
    }
}

/// A line, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub side: Side,
    pub block: Block,
    /// How many chars the signs of both take.
    pub front: usize,
    pub cells: Vec<Cell>,
    /// A backslash ends it: the paragraph goes on in the next line.
    pub goes_on: bool,
    len: usize,
    wraps: Vec<Wrap>,
    /// After each mark, what the letters look like from there.
    looks: Vec<(usize, Look)>,
}

/// Is there nothing in a line that the page shows another way?
pub(crate) fn plain(line: &str, at: At) -> bool {
    !line.contains(['*', '_', '[', '%', '\\'])
        && Side::of(line).0 == Side::Left
        && at.kind(line).1 == 0
        && at.noted == Noted::default()
}

impl Line {
    /// `text` with nothing hidden and nothing styled.
    pub fn as_typed(text: &str) -> Line {
        let cells: Vec<Cell> = text
            .chars()
            .enumerate()
            .map(|(i, c)| Cell {
                from: i,
                to: i + 1,
                c,
                look: PLAIN,
                kind: Kind::Word,
                wrap: None,
            })
            .collect();
        Line {
            side: Side::Left,
            block: Block::Text,
            front: 0,
            len: cells.len(),
            cells,
            goes_on: false,
            wraps: Vec::new(),
            looks: Vec::new(),
        }
    }

    /// A sign that was typed as a sign shows without its backslash.
    fn hide_escapes(&mut self) {
        let mut cells: Vec<Cell> = Vec::with_capacity(self.cells.len());
        for cell in self.cells.drain(..) {
            match cells.last_mut() {
                Some(was) if was.c == '\\' && prose::escapable(cell.c) => {
                    (was.to, was.c) = (cell.to, cell.c);
                }
                _ => cells.push(cell),
            }
        }
        self.cells = cells;
    }

    pub(crate) fn read(text: &str, at: At) -> Line {
        let mut line = Line::as_typed(text);
        if at.source || plain(text, at) {
            return line;
        }
        if !at.noted.from && prose::is_scene_break(text) {
            line.hide_escapes();
            return line;
        }
        let (side, _) = Side::of(text);
        let (block, sign) = at.kind(text);
        let front = side.sign().len() + sign;
        let body = &text[front..];
        line.side = side;
        line.block = block;
        line.front = text[..front].chars().count();
        line.cells.clear();

        let starts: Vec<usize> = body.char_indices().map(|(i, _)| i).collect();
        let index = |byte: usize| starts.partition_point(|&b| b < byte);
        let chars: Vec<char> = body.chars().collect();
        line.goes_on = goes_on(body, at.scan.is_continued());
        let end = chars.len() - usize::from(line.goes_on);

        // Marks are looked for in the line without what is one thing.
        let noted = at.noted;
        let shut = body.find("%%").filter(|_| noted.from);
        let above = if noted.from {
            shut.map_or(body.len(), |i| i + 2)
        } else {
            0
        };
        let pieces = typst_text::atoms_after(body, above);
        let mut bare = chars.clone();
        for p in &pieces {
            p.mask_marks(&mut bare[index(p.start)..index(p.end)]);
        }
        let mut marks = prose::pairs(&bare).into_iter().peekable();
        let mut pieces = pieces.into_iter().peekable();
        let base = line.front;
        let at = |i: usize| i + base;
        // What is open: true for bold.
        let mut open: Vec<bool> = Vec::new();
        let look_of = |open: &[bool]| [open.contains(&false), open.contains(&true)];
        let mut i = 0;
        while i < end {
            let now = look_of(&open);
            let cell = |from: usize, to: usize, c: char, kind: Kind, wrap: Option<usize>| Cell {
                from: at(from),
                to: at(to),
                c,
                look: now,
                kind,
                wrap,
            };
            if let Some(p) = pieces.next_if(|p| index(p.start) == i) {
                let (from, to) = (i, index(p.end));
                let find = |c: char| chars[from..to].iter().position(|&d| d == c);
                let (before, after, kind) = match p.what {
                    What::Cite => (0, 0, Kind::Cite),
                    What::Footnote => (0, 0, Kind::Footnote),
                    What::Picture => (0, 0, Kind::Picture),
                    What::Note if from == 0 && noted.from => {
                        (0, if shut.is_some() { 2 } else { 0 }, Kind::Note)
                    }
                    What::OpenNote if noted.on => (2, 0, Kind::Note),
                    What::OpenNote => (0, 0, Kind::Note),
                    What::Note => (2, 2, Kind::Note),
                    What::Name => (find('|').map_or(2, |b| b + 1), 2, Kind::Link),
                    What::Link => (1, to - from - find(']').unwrap_or(1), Kind::Link),
                };
                let apart = kind == Kind::Note
                    && (from == 0 && noted.from || p.what == What::OpenNote && noted.on);
                let to = if apart { to.min(end) } else { to };
                // A note with nothing in it is its fences, or nobody would
                // find it.
                let empty = to - from <= before + after;
                if kind.whole() {
                    line.cells.push(cell(from, to, '\u{fffc}', kind, None));
                } else {
                    let wrap = (!empty && (before > 0 || apart)).then_some(line.wraps.len());
                    if wrap.is_some() || apart {
                        line.wraps.push(Wrap {
                            from: at(from),
                            open: at(from + before),
                            close: at(to - after),
                            to: at(to),
                        });
                    }
                    let (before, after) = if empty { (0, 0) } else { (before, after) };
                    for (n, &c) in chars
                        .iter()
                        .enumerate()
                        .take(to - after)
                        .skip(from + before)
                    {
                        line.cells.push(cell(n, n + 1, c, kind, wrap));
                    }
                }
                i = to;
                continue;
            }
            if let Some(m) = marks.next_if(|m| m.at == i) {
                for _ in 0..m.closes {
                    open.pop();
                }
                let signs = i + m.shut;
                let now = look_of(&open);
                if m.closes > 0 {
                    line.looks.push((at(signs), now));
                }
                for n in signs..signs + m.left {
                    line.cells.push(Cell {
                        from: at(n),
                        to: at(n + 1),
                        c: m.c,
                        look: now,
                        kind: Kind::Word,
                        wrap: None,
                    });
                }
                open.extend(m.opens.iter().map(|&(bold, _, _)| bold));
                i += m.len;
                if !m.opens.is_empty() {
                    line.looks.push((at(i), look_of(&open)));
                }
                continue;
            }
            let escaped = chars[i] == '\\'
                && i + 1 < end
                && prose::escapable(chars[i + 1])
                && pieces.peek().is_none_or(|p| index(p.start) != i + 1);
            let to = i + 1 + usize::from(escaped);
            line.cells
                .push(cell(i, to, chars[to - 1], Kind::Word, None));
            i = to;
        }
        if noted.from && end == 0 {
            // An empty line in a note is in it too.
            let here = at(0);
            line.wraps.push(Wrap {
                from: here,
                open: here,
                close: here,
                to: here,
            });
        }
        line
    }

    /// The letters, with one sign for each thing that isn't one.
    pub fn letters(&self) -> Vec<char> {
        self.cells.iter().map(|c| c.c).collect()
    }

    /// The place after the last thing in the line, outside every mark.
    pub fn end(&self) -> usize {
        self.len - usize::from(self.goes_on)
    }

    /// How many cells stand before char `x`.
    pub fn slot(&self, x: usize) -> usize {
        self.cells.partition_point(|c| c.to <= x)
    }

    /// Where the cursor stands with `k` cells before it. It belongs to the
    /// letter before it, except at the start; and at the end it is outside.
    pub fn place(&self, k: usize) -> usize {
        let k = k.min(self.cells.len());
        if k == self.cells.len() {
            return self.end();
        }
        if k == 0 {
            let first = &self.cells[0];
            return first.wrap.map_or(first.from, |w| self.wraps[w].from);
        }
        let last = &self.cells[k - 1];
        match last.wrap {
            // Beside a note, not in it: what comes after it is prose.
            Some(w) if self.cells[k].wrap != Some(w) => self.wraps[w].to,
            _ => last.to,
        }
    }

    /// The places at the two ends of the words of a note or a link, where
    /// more can be written in it.
    fn inner(&self) -> impl Iterator<Item = usize> + '_ {
        self.wraps.iter().flat_map(|w| [w.open, w.close])
    }

    /// The place the cursor goes to from `x`, on or back. None: out of the
    /// line.
    pub fn step(&self, x: usize, on: bool) -> Option<usize> {
        let shown = self.letters();
        let k = self.slot(x);
        let to = if on {
            (k < shown.len()).then(|| self.place(letters::after(&shown, k)))
        } else {
            (k > 0).then(|| self.place(letters::before(&shown, k)))
        };
        // Out of a note comes the place beside it, before what comes next.
        let out = self.wrap_at(x).map(|w| &self.wraps[w]);
        let near = if on {
            self.inner()
                .chain(out.map(|w| w.to))
                .filter(|&p| p > x && to.is_none_or(|to| p < to))
                .min()
        } else {
            self.inner()
                .chain(out.map(|w| w.from))
                .filter(|&p| p < x && to.is_none_or(|to| p > to))
                .max()
        };
        near.or(to)
    }

    /// The nearest place to `x` where the cursor may stand.
    pub fn stand(&self, x: usize) -> usize {
        if self.inner().any(|p| p == x) {
            return x;
        }
        self.place(crate::letters::start_of(&self.letters(), self.slot(x)))
    }

    pub(crate) fn wrap_at(&self, x: usize) -> Option<usize> {
        self.wraps.iter().position(|w| w.open <= x && x <= w.close)
    }

    /// The words at `x` in a note that goes on in another line: where a line
    /// parted there is parted, and whether that's in the note.
    pub(crate) fn in_noted(&self, x: usize) -> (usize, Option<usize>) {
        let here = |w: &Wrap| w.goes_on() && w.from <= x && x <= w.to;
        // The one that opens here, where another ends.
        let Some(n) = self.wraps.iter().rposition(here) else {
            return (x, None);
        };
        let w = &self.wraps[n];
        if w.from < w.open && x <= w.open {
            (w.from, None)
        } else if w.close < w.to && x >= w.close {
            (w.to, None)
        } else {
            (x, Some(n))
        }
    }

    /// Is what stands at `x` in a note that goes on in another line?
    pub(crate) fn noted_at(&self, x: usize) -> bool {
        self.in_noted(x).1.is_some()
    }

    /// The char where a note begins that is never closed. It ends with the line.
    fn open_note(&self) -> Option<usize> {
        let fence = |c: &Cell| c.kind == Kind::Note && c.wrap.is_none();
        let first = self
            .cells
            .iter()
            .rposition(|c| !fence(c))
            .map_or(0, |n| n + 1);
        let note = &self.cells[first..];
        let empty = note.len() == 4 && note.iter().all(|c| c.c == '%');
        let on = self
            .wraps
            .last()
            .is_some_and(|w| w.goes_on() && w.to == self.end());
        (!empty && !on).then(|| note.first().map(|c| c.from))?
    }

    /// The cells without those at either end that are in such a note. Marks
    /// around them would have their other half out of reach.
    pub(crate) fn not_noted(&self, mut cells: Range<usize>) -> Range<usize> {
        let noted = |n: usize| self.cells[n].wrap.is_some_and(|w| self.wraps[w].goes_on());
        while !cells.is_empty() && noted(cells.start) {
            cells.start += 1;
        }
        while !cells.is_empty() && noted(cells.end - 1) {
            cells.end -= 1;
        }
        cells
    }

    /// What a letter typed at `x` would look like.
    pub fn look_at(&self, x: usize) -> Look {
        let n = self.looks.partition_point(|&(at, _)| at <= x);
        n.checked_sub(1).map_or(PLAIN, |n| self.looks[n].1)
    }

    /// The cells between two places.
    pub fn between(&self, a: usize, b: usize) -> Range<usize> {
        let from = self.cells.partition_point(|c| c.from < a);
        let to = self.slot(b);
        from..to.max(from)
    }

    pub fn signs(&self) -> String {
        format!("{}{}", self.side.sign(), self.block.sign())
    }
}

/// A line after a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    pub line: String,
    /// Where the cursor is.
    pub x: usize,
    /// What is typed next looks like this, if the place itself says
    /// otherwise.
    pub look: Option<Look>,
}

impl Changed {
    fn at(line: String, x: usize, look: Look, at: At) -> Changed {
        let same = Line::read(&line, at).look_at(x) == look;
        Changed {
            line,
            x,
            look: (!same).then_some(look),
        }
    }
}

/// Do two rows of cells say the same? Nobody sees a space in italics.
fn same(a: &[Cell], b: &[Cell]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.c == b.c && a.kind == b.kind && (a.look == b.look || !a.c.is_alphanumeric())
        })
}

/// Is `now` what `want` says, but for stars that are marks again? They show when
/// what stands beside them takes them for a part of a word, as in
/// `old*Mary Rose*`. Nobody typed them as signs.
fn woken(now: &[Cell], want: &[Cell]) -> bool {
    let star = |c: &Cell| c.kind == Kind::Word && c.to - c.from == 1 && matches!(c.c, '*' | '_');
    let more = |now: Look, was: Look| now != was && now[0] >= was[0] && now[1] >= was[1];
    let mut left = now.iter().peekable();
    // Words that they mark, or else a pair has come apart.
    let (mut gone, mut marked) = (false, false);
    for w in want {
        let it = left.next_if(|n| {
            let look = n.look == w.look || !n.c.is_alphanumeric() || gone && more(n.look, w.look);
            n.c == w.c && n.kind == w.kind && look
        });
        match it {
            Some(n) => marked |= n.c.is_alphanumeric() && n.look != w.look,
            None if star(w) => gone = true,
            None => return false,
        }
    }
    marked && left.next().is_none()
}

/// Some cells of a line that was read, in the order they're to stand in.
struct Part<'a> {
    of: &'a Line,
    chars: &'a [char],
    cells: &'a [Cell],
}

fn raw(chars: &[char], from: usize, to: usize) -> String {
    chars[from..to].iter().collect()
}

/// A line that reads as these cells, one part after the other.
fn build(front: &str, parts: &[Part<'_>]) -> String {
    // What is one thing goes through as one odd sign, and comes back as it
    // was written.
    const FIRST: u32 = 0xf_0000;
    let atom = |c| (FIRST..0xf_fffe).contains(&(c as u32));
    fn hold(held: &mut Vec<String>, raw: String) -> String {
        let sign = char::from_u32(FIRST + held.len() as u32).unwrap_or('\u{fffd}');
        held.push(raw);
        sign.to_string()
    }
    let mut held: Vec<String> = Vec::new();
    let mut runs: Vec<Run> = Vec::new();
    let mut put = |text: String, [italic, bold]: Look| match runs.last_mut() {
        Some(r) if r.italic == italic && r.bold == bold => r.text.push_str(&text),
        _ => runs.push(Run { text, italic, bold }),
    };
    for (n, part) in parts.iter().enumerate() {
        let after = parts[n + 1..].iter().find_map(|p| p.cells.first());
        let mut i = 0;
        while i < part.cells.len() {
            let cell = &part.cells[i];
            if let Some(w) = cell.wrap {
                let end = (i..part.cells.len())
                    .find(|&n| part.cells[n].wrap != Some(w) || part.cells[n].look != cell.look)
                    .unwrap_or(part.cells.len());
                let wrap = &part.of.wraps[w];
                let words: String = part.cells[i..end].iter().map(|c| c.c).collect();
                let mut said = raw(part.chars, wrap.from, wrap.open);
                if said == "[[" && (cell.from != wrap.open || part.cells[end - 1].to != wrap.close)
                {
                    said.push_str(&raw(part.chars, wrap.open, wrap.close));
                    said.push('|');
                }
                said.push_str(&words);
                said.push_str(&raw(part.chars, wrap.close, wrap.to));
                put(hold(&mut held, said), cell.look);
                i = end;
                continue;
            }
            let next = part.cells.get(i + 1).or(after);
            let sign = |n: &Cell| n.wrap.is_some() || !n.c.is_alphanumeric() && n.c != ' ';
            let fence = cell.kind == Kind::Note;
            let text = if cell.kind.whole() || cell.to - cell.from > 1 || fence || atom(cell.c) {
                hold(&mut held, raw(part.chars, cell.from, cell.to))
            } else if cell.c == '\\' && next.is_some_and(sign) {
                hold(&mut held, "\\\\".into())
            } else {
                cell.c.to_string()
            };
            put(text, cell.look);
            i += 1;
        }
    }
    let mut out = String::from(front);
    // A sign that was typed as a sign is no word.
    let word = |c: char| {
        let n = (c as u32).wrapping_sub(FIRST) as usize;
        atom(c) && held.get(n).is_none_or(|raw| !raw.starts_with('\\'))
    };
    for c in prose::written_with_atoms(&runs, word).chars() {
        let n = (c as u32).checked_sub(FIRST).map(|n| n as usize);
        match n.and_then(|n| held.get(n)) {
            Some(raw) => out.push_str(raw),
            None => out.push(c),
        }
    }
    out
}

/// Replace visible spans together when a span crosses an emphasis mark.
/// A replacement takes the look of its first letter. Other cells keep theirs.
pub(crate) fn replace_marked(
    text: &str,
    at: At,
    matches: &[(usize, usize)],
    put: &[String],
) -> Option<Vec<String>> {
    if at.source || !text.contains(['*', '_']) {
        return None;
    }
    let face = Line::read(text, at);
    let spans: Vec<_> = matches.iter().map(|&(a, b)| face.between(a, b)).collect();
    if !spans.iter().any(|span| {
        face.cells[span.clone()].windows(2).any(|pair| {
            pair[0].kind == Kind::Word && pair[1].kind == Kind::Word && pair[0].look != pair[1].look
        })
    }) {
        return None;
    }
    // A raw match inside a note or link must not force a raw splice
    // across emphasis elsewhere. Apply those edits first, translating
    // the remaining ranges in characters, not bytes.
    let chars: Vec<_> = text.chars().collect();
    let visible = |span: &Range<usize>, (a, b): (usize, usize)| {
        let cells = &face.cells[span.clone()];
        cells.first().is_some_and(|cell| cell.from == a)
            && cells.last().is_some_and(|cell| cell.to == b)
            && cells.iter().all(|cell| cell.kind == Kind::Word)
    };
    if spans
        .iter()
        .zip(matches)
        .any(|(span, &hit)| !visible(span, hit))
    {
        let mut changed = String::new();
        let mut remaining = Vec::new();
        let mut words = Vec::new();
        let (mut from, mut offset) = (0, 0);
        for ((span, &(a, b)), replacement) in spans.iter().zip(matches).zip(put) {
            if visible(span, (a, b)) {
                remaining.push((offset + (a - from), offset + (b - from)));
                words.push(replacement.clone());
            } else {
                changed.extend(&chars[from..a]);
                changed.push_str(replacement);
                offset += a - from + replacement.chars().count();
                from = b;
            }
        }
        changed.extend(&chars[from..]);
        return replace_marked(&changed, at, &remaining, &words);
    }
    let replacement: Vec<Vec<_>> = put
        .iter()
        .zip(&spans)
        .map(|(words, span)| {
            words
                .split('\n')
                .map(|words| {
                    let mut line = Line::as_typed(words);
                    for cell in &mut line.cells {
                        cell.look = face.cells[span.start].look;
                    }
                    (line, words.chars().collect::<Vec<_>>())
                })
                .collect()
        })
        .collect();
    let mut rows = Vec::new();
    let mut parts = Vec::new();
    let front: String = chars[..face.front].iter().collect();
    let mut from = 0;
    for (span, replacement) in spans.iter().zip(&replacement) {
        parts.push(Part {
            of: &face,
            chars: &chars,
            cells: &face.cells[from..span.start],
        });
        for (i, (line, chars)) in replacement.iter().enumerate() {
            if i > 0 {
                let first = rows.is_empty();
                rows.push(build(if first { &front } else { "" }, &parts));
                parts.clear();
            }
            parts.push(Part {
                of: line,
                chars,
                cells: &line.cells,
            });
        }
        from = span.end;
    }
    parts.push(Part {
        of: &face,
        chars: &chars,
        cells: &face.cells[from..],
    });
    let first = rows.is_empty();
    let mut last = build(if first { &front } else { "" }, &parts);
    if face.goes_on {
        last.push('\\');
    }
    rows.push(last);
    Some(rows)
}

/// Signs that make marks. Typed by hand they do what they always did.
fn makes_marks(c: char) -> bool {
    matches!(c, '*' | '_' | '%' | '[' | ']' | '\\' | '{' | '}' | '`')
}

/// Keep the words of an ordinary paragraph from beginning like something else.
/// Returns the character position of the backslash that does it.
pub(crate) fn protect(line: &Line, text: &mut String, at: At) -> Option<usize> {
    // A scene break shows all it's made of, and so would the backslash.
    if line.block != Block::Text || prose::is_scene_break(text) {
        return None;
    }
    let (side, _) = Side::of(text);
    if line.side != side && line.side == Side::Left {
        text.insert(0, '\\');
        return Some(0);
    }
    match at.kind(text).0 {
        Block::Number(_) => protect_number(text),
        Block::Heading(_) | Block::Bullet | Block::Quote => {
            let start = side.sign().len();
            text.insert(start, '\\');
            Some(start)
        }
        Block::Text => None,
    }
}

/// `typed` put in at `x`, in `look`.
pub(crate) fn insert(text: &str, x: usize, typed: &str, look: Look, at: At) -> Changed {
    let line = Line::read(text, at);
    let chars: Vec<char> = text.chars().collect();
    let x = x.min(chars.len());
    let n = typed.chars().count();
    let mut spliced = raw(&chars, 0, x) + typed + &raw(&chars, x, chars.len());
    let mut cursor = x + n;
    let escape = protect(&line, &mut spliced, at);
    cursor += usize::from(escape.is_some_and(|at| at < cursor));
    let after = Line::read(&spliced, at);
    // As the marks around it have it.
    let simply = || Changed::at(spliced.clone(), cursor, after.look_at(cursor), at);
    if typed.chars().any(makes_marks) || x < line.front || line.wrap_at(x).is_some() {
        return simply();
    }
    let k = line.slot(x);
    let fresh: Vec<Cell> = typed
        .chars()
        .map(|c| Cell {
            from: 0,
            to: 1,
            c,
            look,
            kind: Kind::Word,
            wrap: None,
        })
        .collect();
    let want: Vec<Cell> = [&line.cells[..k], &fresh, &line.cells[k..]].concat();
    let typed_so = |cells: &[Cell]| {
        let before = after.slot(cursor);
        let new = &cells[before.saturating_sub(n)..before];
        new.iter().all(|c| c.look == look || !c.c.is_alphanumeric())
    };
    if same(&after.cells, &want) || woken(&after.cells, &want) && typed_so(&after.cells) {
        return Changed::at(spliced, cursor, look, at);
    }
    let mut made = build(
        &raw(&chars, 0, line.front),
        &[Part {
            of: &line,
            chars: &chars,
            cells: &want,
        }],
    );
    if line.goes_on {
        made.push('\\');
    }
    protect(&line, &mut made, at);
    let read = Line::read(&made, at);
    if n > 0 && same(&read.cells, &want) {
        return Changed::at(made, read.cells[k + n - 1].to, look, at);
    }
    // No line says it. The marks show themselves until one does.
    Changed::at(spliced, cursor, look, at)
}

/// The line without what stands between two places.
pub(crate) fn delete(text: &str, a: usize, b: usize, at: At) -> Changed {
    let line = Line::read(text, at);
    let kept = At {
        noted: at.noted,
        ..At::for_block(line.block)
    };
    let gone = line.between(a, b);
    let x = line.stand(a);
    if gone.is_empty() {
        return Changed::at(text.to_string(), x, line.look_at(x), kept);
    }
    let first = &line.cells[gone.start];
    // Words typed over others look like them.
    let look = if first.kind == Kind::Word {
        first.look
    } else {
        line.look_at(x)
    };
    // A fence with its other half in another line stays, and shows itself when
    // nothing else is left of the note here.
    let left = |w: usize| {
        let is = |c: &Cell| c.wrap == Some(w);
        line.cells[gone.clone()].iter().any(is)
            && !line.cells[..gone.start].iter().any(is)
            && !line.cells[gone.end..].iter().any(is)
    };
    let fences: Vec<Cell> = (line.wraps.iter().enumerate())
        .filter(|&(n, w)| w.goes_on() && left(n))
        .flat_map(|(_, w)| (w.from..w.open).chain(w.close..w.to))
        .map(|from| Cell {
            from,
            to: from + 1,
            c: '%',
            look: PLAIN,
            kind: Kind::Note,
            wrap: None,
        })
        .collect();
    let want = [&line.cells[..gone.start], &fences, &line.cells[gone.end..]].concat();
    // Their own letters, and the fences of a note with nothing left in it.
    let mut drop = vec![false; line.len];
    for c in &line.cells[gone.clone()] {
        drop[c.from..c.to].fill(true);
    }
    let mut wraps = vec![false; line.wraps.len()];
    for w in want.iter().filter_map(|c| c.wrap) {
        wraps[w] = true;
    }
    for (wrap, kept) in line.wraps.iter().zip(wraps) {
        if !kept && !wrap.goes_on() {
            drop[wrap.from..wrap.open].fill(true);
            drop[wrap.close..wrap.to].fill(true);
        }
    }
    let simple: String = text
        .chars()
        .zip(&drop)
        .filter(|(_, dropped)| !**dropped)
        .map(|(c, _)| c)
        .collect();
    let stray = line.goes_on && want.is_empty() && !can_carry_break("", at.scan);
    let read = Line::read(&simple, kept);
    if !stray && (same(&read.cells, &want) || woken(&read.cells, &want)) {
        let before = &drop[..first.from];
        let mut x = before.iter().filter(|dropped| !**dropped).count();
        // A star that stayed can change places with the marks beside it.
        if read.cells.len() == want.len() && read.slot(x) != gone.start {
            x = read.place(gone.start);
        }
        return Changed::at(simple, x, look, kept);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut made = build(
        &raw(&chars, 0, line.front),
        &[Part {
            of: &line,
            chars: &chars,
            cells: &want,
        }],
    );
    if line.goes_on && (!want.is_empty() || can_carry_break("", at.scan)) {
        made.push('\\');
    }
    // What's left was words, and begins like a sign.
    protect(&line, &mut made, kept);
    let read = Line::read(&made, kept);
    // With only signs left the page can show them all, and then there are more.
    let x = if read.cells.len() == want.len() {
        read.place(gone.start)
    } else {
        let before = build(
            &raw(&chars, 0, line.front),
            &[Part {
                of: &line,
                chars: &chars,
                cells: &want[..gone.start],
            }],
        );
        before.chars().count().min(read.len)
    };
    Changed::at(made, x, look, kept)
}

/// `text` with a fence to end the note whose words begin at char `words`.
pub(crate) fn shut_note(text: &str, words: usize) -> String {
    // A percent sign at its end would be half of the fence.
    let percent = text.ends_with('%') && text.chars().count() > words;
    let space = if percent { " " } else { "" };
    format!("{text}{space}%%")
}

/// The two lines that `text` makes when it's parted at `x`, and the look that
/// goes on in the second. That one has no sign in front of it: it's for the
/// one who asked to say what it is.
pub(crate) fn split(text: &str, x: usize, at: At) -> (String, String, Look) {
    split_as(text, x, at, false)
}

/// The same. With `wake`, stars that mark words again in one of the two do so.
fn split_as(text: &str, x: usize, at: At, wake: bool) -> (String, String, Look) {
    let line = Line::read(text, at);
    let chars: Vec<char> = text.chars().collect();
    let (x, inside) = line.in_noted(x.clamp(line.front, chars.len()));
    let look = line.look_at(x);
    let (left, right) = line.cells.split_at(line.slot(x));
    let (side, words) = Side::of(text);
    let before_dot = number_escape(words).is_some_and(|dot| {
        right
            .first()
            .is_some_and(|c| c.from == side.sign().len() + dot)
    });
    let unprotect = |mut tail: String| {
        if before_dot && tail.starts_with("\\.") {
            tail.remove(0);
        }
        tail
    };
    let (one, two) = (raw(&chars, 0, x), unprotect(raw(&chars, x, chars.len())));
    let fits = |s: &str, want: &[Cell], at| {
        let read = Line::read(s, at);
        same(&read.cells, want) || wake && woken(&read.cells, want)
    };
    // A note that goes on does so in both, without a fence more.
    let on = at.noted.on;
    let for_words = At::for_words().noted(inside.is_some(), on);
    let at = at.noted(at.noted.from, inside.is_some());
    if (inside.is_some() || line.wrap_at(x).is_none())
        && !Line::read(&one, at).goes_on
        && fits(&one, left, at)
        && fits(&two, right, for_words)
    {
        return (one, two, look);
    }
    // Nor does one that is never closed stop being one.
    let end = line.end();
    if let Some(open) = line.open_note().filter(|&open| open < x && x < end) {
        if x <= open + 2 {
            return (raw(&chars, 0, open), raw(&chars, open, chars.len()), look);
        }
        let more = if line.goes_on { "\\" } else { "" };
        return (
            shut_note(&raw(&chars, 0, x), open + 2),
            shut_note(&format!("%%{}", raw(&chars, x, end)), 2) + more,
            look,
        );
    }
    let part = |front: &str, cells: &[Cell], first: bool| {
        let mut line = line.clone();
        if let Some(w) = inside.map(|w| &mut line.wraps[w]) {
            if first {
                w.to = w.close;
            } else {
                w.from = w.open;
            }
        }
        build(
            front,
            &[Part {
                of: &line,
                chars: &chars,
                cells,
            }],
        )
    };
    let mut two = unprotect(part("", right, false));
    if line.goes_on {
        two.push('\\');
    }
    let mut one = part(&line.signs(), left, true);
    protect(&line, &mut one, at);
    (one, two, look)
}

/// The same letters, and some in other italics or bold.
fn restyled(now: &[Cell], was: &[Cell]) -> bool {
    now.len() == was.len()
        && now.iter().zip(was).all(|(n, w)| n.c == w.c)
        && now
            .iter()
            .zip(was)
            .any(|(n, w)| n.c.is_alphanumeric() && n.look != w.look)
}

/// Words that come to stand before others. Alone they could be a scene break,
/// and would be read as typed.
fn before_words(text: &str, at: At) -> Line {
    if !prose::is_scene_break(text) {
        return Line::read(text, at);
    }
    let mut line = Line::read(&format!("{text}x"), at);
    line.cells.pop();
    line.len -= 1;
    line
}

/// Words that come to stand behind others. A sign they begin with, `from` that
/// many letters on, is one no more.
fn behind_words(text: &str, from: usize, noted: Noted) -> Line {
    let at = At::for_words().noted(noted.from, noted.on);
    if prose::is_scene_break(text) {
        let mut line = Line::read(&format!("x{text}"), at);
        line.cells.remove(0);
        for cell in &mut line.cells {
            (cell.from, cell.to) = (cell.from - 1, cell.to - 1);
        }
        line.looks.clear();
        return line;
    }
    let mut line = Line::read(text, at);
    let cells = Line::as_typed(text).cells;
    let from = from.min(line.front);
    let signs = cells[from..line.front].to_vec();
    line.cells.splice(0..0, signs);
    line.front = from;
    line.block = Block::Text;
    line
}

/// The second of two sides, as it stands behind the first.
fn second_side(text: &str, noted: Noted) -> Line {
    behind_words(text, Side::of(text).0.sign().len(), noted)
}

/// [`split`], for a line that was just made of two `sides`. What the line
/// couldn't say about one of them is still in that side.
pub(crate) fn split_sides(
    text: &str,
    x: usize,
    at: At,
    sides: Option<&(String, String)>,
) -> (String, String, Look) {
    let (mut one, mut two, look) = split_as(text, x, at, true);
    if let Some((a, b)) = sides {
        for (now, was, at) in [(&mut one, a, at), (&mut two, b, At::for_words())] {
            if restyled(&Line::read(now, at).cells, &Line::read(was, at).cells) {
                now.clone_from(was);
            }
        }
        // With no words left the line couldn't go on in the next one.
        if b == "\\" {
            two.clone_from(b);
        }
    }
    (one, two, look)
}

/// [`insert`] or [`insert_pasted`].
pub(crate) type Insert = fn(&str, usize, &str, Look, At) -> Changed;

/// Put in between two `sides` that were just made one line, so that they keep
/// their own look and their place.
pub(crate) fn insert_sides(
    insert: Insert,
    (text, x): (&str, usize),
    typed: &str,
    look: Look,
    at: At,
    sides: Option<&(String, String)>,
) -> Changed {
    let now = insert(text, x, typed, look, at);
    let Some((a, b)) = sides else {
        return now;
    };
    let left = insert(a, a.chars().count(), typed, look, at);
    let made = join_words(&left.line, b, at);
    let right = second_side(b, Noted::default());
    let want = [&Line::read(&left.line, at).cells[..], &right.cells].concat();
    let read = |line: &str| Line::read(line, at).cells;
    let (is, other) = (read(&now.line), read(&made.line));
    let mut now = if restyled(&is, &want) && !restyled(&other, &want) {
        made
    } else {
        now
    };
    // With no words left the line couldn't go on in the next one.
    if b == "\\"
        && !Line::read(&now.line, at).goes_on
        && can_carry_break(&now.line, at.scan)
        && !prose::is_scene_break(&now.line)
    {
        now.line.push('\\');
    }
    now
}

/// What is pasted into a note, as words of it: another note's fences would end
/// this one, and the rest of it would be in the book.
fn words_of_note(typed: &str) -> String {
    let mut words = typed.replace("%%", "");
    while words.contains("%%") {
        words = words.replace("%%", "");
    }
    words
}

/// The note that the cursor is in at `x`, if it's in one, and whether it goes
/// on in another line.
fn note_at(line: &Line, chars: &[char], x: usize) -> Option<(Wrap, bool)> {
    let here = |w: &Wrap| w.open <= x && x <= w.close;
    let note = |w: &&Wrap| here(w) && (w.goes_on() || chars[w.from] == '%');
    if let Some(w) = line.wraps.iter().find(note) {
        return Some((w.clone(), w.goes_on()));
    }
    let end = line.end();
    let open = line.open_note().map(|from| Wrap {
        from,
        open: from + 2,
        close: end,
        to: end,
    });
    open.filter(here).map(|w| (w, false))
}

/// Words put into a note between two places of it, and the char after them. A
/// percent sign of theirs makes no fence with one beside it.
fn into_note(before: &[char], words: &str, after: &[char]) -> (String, usize) {
    let apart = |a: Option<char>, b: Option<char>| {
        let both = a == Some('%') && b == Some('%');
        if both { " " } else { "" }
    };
    let fence = before.ends_with(&['%', '%']);
    let first = apart(
        before.last().copied().filter(|_| !fence),
        words.chars().next(),
    );
    let last = apart(words.chars().last(), after.first().copied());
    let made = format!("{first}{words}");
    let x = before.len() + made.chars().count();
    let (before, after) = (raw(before, 0, before.len()), raw(after, 0, after.len()));
    (format!("{before}{made}{last}{after}"), x)
}

/// Lines pasted at `x`, when that's in a note: each is private too. None: it's
/// not in one. True: they all stand before the line, which stays as it was.
pub(crate) fn paste_into_note(
    text: &str,
    x: usize,
    parts: &[&str],
    at: At,
) -> Option<(Vec<String>, usize, bool)> {
    let line = Line::read(text, at);
    let chars: Vec<char> = text.chars().collect();
    let (note, goes_on) = note_at(&line, &chars, x)?;
    let words: Vec<String> = parts.iter().map(|part| words_of_note(part)).collect();
    let [first, middle @ .., last] = &words[..] else {
        return None;
    };
    if goes_on {
        let mut lines = vec![into_note(&chars[..x], first, &[]).0];
        lines.extend_from_slice(middle);
        let (last, x) = into_note(&[], last, &chars[x..]);
        lines.push(last);
        return Some((lines, x, false));
    }
    // Each line gets fences of its own, as Enter has it, and the sign of a line
    // break stands behind them.
    let fenced = |words: String| match words.trim() {
        "" | "\\" => words,
        said if self::goes_on(said, false) => {
            let words = words.trim_end();
            shut_note(&format!("%%{}", &words[..words.len() - 1]), 2) + "\\"
        }
        _ => shut_note(&format!("%%{words}"), 2),
    };
    if last.is_empty() && line.slot(x) == 0 {
        let before = std::iter::once(first).chain(middle).cloned().map(fenced);
        let lines = before.chain([text.to_string()]).collect();
        return Some((lines, x, true));
    }
    let first = fenced(into_note(&chars[note.open..x], first, &[]).0);
    let (last, x) = into_note(&[], last, &chars[x..note.close]);
    // Italics and bold around the note end in each line and go on in the next.
    let (front, back) = (raw(&chars, 0, note.from), raw(&chars, note.to, chars.len()));
    let end = |said: &str| (front.clone() + said).chars().count();
    let mut lines = vec![match first.trim() {
        "" | "\\" => split(text, note.from, at).0 + &first,
        _ => {
            let (said, more) = match first.strip_suffix('\\') {
                Some(said) => (said, "\\"),
                None => (&*first, ""),
            };
            split(&format!("{front}{said}{back}"), end(said), at).0 + more
        }
    }];
    lines.extend(middle.iter().cloned().map(fenced));
    let (last, x) = if last.trim().is_empty() {
        (last + &split(text, note.to, at).1, x)
    } else {
        let said = shut_note(&format!("%%{last}"), 2);
        let last = split(&format!("{front}{said}{back}"), note.from, at).1;
        let words = last.find("%%").map_or(0, |n| last[..n].chars().count() + 2);
        (last, words + x)
    };
    lines.push(last);
    Some((lines, x, false))
}

/// Something pasted into a note or the words of a link, which stays one.
fn paste_inside(line: &Line, text: &str, x: usize, typed: &str, look: Look, at: At) -> Changed {
    let chars: Vec<char> = text.chars().collect();
    if note_at(line, &chars, x).is_some() {
        let (made, x) = into_note(&chars[..x], &words_of_note(typed), &chars[x..]);
        let look = Line::read(&made, at).look_at(x);
        return Changed::at(made, x, look, at);
    }
    let new = behind_words(typed, 0, Noted::default());
    let typed_chars: Vec<char> = typed.chars().collect();
    let words: String = (new.cells.iter())
        .map(|c| match c.kind {
            Kind::Link => c.c.to_string(),
            _ => raw(&typed_chars, c.from, c.to),
        })
        .collect();
    let linked = new.cells.iter().any(|c| c.kind == Kind::Link);
    let now = insert(text, x, if linked { &words } else { typed }, look, at);
    let was = line.wrap_at(x).map(|w| &line.wraps[w]);
    let after = Line::read(&now.line, at);
    let now_chars: Vec<char> = now.line.chars().collect();
    let still = after.wrap_at(now.x).map(|w| &after.wraps[w]);
    match (was, still) {
        (Some(was), Some(still))
            if raw(&chars, was.close, was.to) == raw(&now_chars, still.close, still.to)
                && raw(&chars, was.from, was.open) == raw(&now_chars, still.from, still.open) =>
        {
            now
        }
        // It can't stand in there, so it comes after the link.
        (Some(was), _) => insert_pasted(text, was.to, typed, PLAIN, at),
        (None, _) => now,
    }
}

/// [`insert`] for something pasted, which can have italics or bold of its own.
/// Its marks and those around it must not pair up.
pub(crate) fn insert_pasted(text: &str, x: usize, typed: &str, look: Look, at: At) -> Changed {
    let line = Line::read(text, at);
    let chars: Vec<char> = text.chars().collect();
    let inside = line.wrap_at(x).is_some() || note_at(&line, &chars, x).is_some();
    if x >= line.front && inside {
        return paste_inside(&line, text, x, typed, look, at);
    }
    let simply = insert(text, x, typed, look, at);
    let mut new = behind_words(typed, 0, Noted::default());
    if new.cells.is_empty()
        || new.cells.iter().all(|c| c.look == PLAIN)
            && !pairs_up(&line, &new, &simply.line, look, at)
        || x < line.front
    {
        return simply;
    }
    if let Some(words) = typed.strip_suffix('\\').filter(|_| new.goes_on) {
        // The words first. Then the sign that the paragraph goes on.
        let made = insert_pasted(text, x, words, look, at);
        return insert(&made.line, made.x, "\\", look, at);
    }
    for cell in &mut new.cells {
        if cell.look == PLAIN {
            cell.look = look;
        }
    }
    let (left, right) = line.cells.split_at(line.slot(x));
    let want = [left, &new.cells, right].concat();
    if same(&Line::read(&simply.line, at).cells, &want) {
        return simply;
    }
    let (chars, typed): (Vec<char>, Vec<char>) = (text.chars().collect(), typed.chars().collect());
    let part = |cells| Part {
        of: &line,
        chars: &chars,
        cells,
    };
    let mut made = build(
        &raw(&chars, 0, line.front),
        &[
            part(left),
            Part {
                of: &new,
                chars: &typed,
                cells: &new.cells,
            },
            part(right),
        ],
    );
    if line.goes_on {
        made.push('\\');
    }
    protect(&line, &mut made, at);
    let read = Line::read(&made, at);
    if same(&read.cells, &want) {
        let x = read.cells[left.len() + new.cells.len() - 1].to;
        return Changed::at(made, x, look, at);
    }
    simply
}

/// Whether a mark that came in with `new`, which has no italics or bold of its
/// own, made some with one that was there, now that `line` reads as `made`.
fn pairs_up(line: &Line, new: &Line, made: &str, look: Look, at: At) -> bool {
    let styled = |cells: &[Cell]| cells.iter().filter(|c| c.look != PLAIN).count();
    let inside = if look == PLAIN { 0 } else { new.cells.len() };
    new.cells.iter().any(|c| matches!(c.c, '*' | '_'))
        && styled(&Line::read(made, at).cells) > styled(&line.cells) + inside
}

/// `a` with `b` right behind it, each with its own marks, and the place where
/// they meet. They meet in no note that goes on in another line.
pub(crate) fn beside(a: &str, b: &str, at: At) -> (String, usize) {
    let simple = (format!("{a}{b}"), a.chars().count());
    let noted = Noted {
        from: false,
        ..at.noted
    };
    let one = before_words(a, at.noted(at.noted.from, false));
    let two = behind_words(b, 0, noted);
    let want = [&one.cells[..], &two.cells[..]].concat();
    if one.goes_on
        || one.cells.is_empty()
        || two.cells.is_empty()
        || want.iter().all(|c| c.look == PLAIN) && !pairs_up(&one, &two, &simple.0, PLAIN, at)
        || same(&Line::read(&simple.0, at).cells, &want)
    {
        return simple;
    }
    let (left, right): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut made = build(
        &raw(&left, 0, one.front),
        &[
            Part {
                of: &one,
                chars: &left,
                cells: &one.cells,
            },
            Part {
                of: &two,
                chars: &right,
                cells: &two.cells,
            },
        ],
    );
    if two.goes_on {
        made.push('\\');
    }
    let read = Line::read(&made, at);
    if !same(&read.cells, &want) {
        return simple;
    }
    (made, read.cells[one.cells.len() - 1].to)
}

/// Where italics end one line and begin the next, they go on over the spaces
/// between. What Enter parted, Backspace makes whole again. True: they do.
fn bridge(left: &mut [Cell], right: &mut [Cell]) -> bool {
    let word = |c: &&Cell| c.c != ' ' || c.kind != Kind::Word;
    let (Some(a), Some(b)) = (left.iter().rfind(word), right.iter().find(word)) else {
        return false;
    };
    let look = a.look;
    if look == PLAIN || look != b.look || a.kind != Kind::Word || b.kind != Kind::Word {
        return false;
    }
    let spaces = |c: &&mut Cell| c.c == ' ' && c.kind == Kind::Word;
    for c in left.iter_mut().rev().take_while(spaces) {
        c.look = look;
    }
    for c in right.iter_mut().take_while(spaces) {
        c.look = look;
    }
    true
}

/// Two lines as one, and the place where they meet.
pub(crate) fn join(a: &str, b: &str, at_a: At, at_b: At) -> Changed {
    join_read(
        (a, Line::read(a, at_a)),
        (b, Line::read(b, at_b)),
        at_a,
        at_b,
    )
}

/// The same for a second line of nothing but words, however they begin.
pub(crate) fn join_words(a: &str, b: &str, at: At) -> Changed {
    join_read(
        (a, Line::read(a, at)),
        (b, second_side(b, Noted::default())),
        at,
        At::for_words(),
    )
}

/// The same for what a cut leaves of two lines. What's left can look like a
/// scene break, and is still a part of the line it `was`.
pub(crate) fn join_left(
    (a, was_a): (&str, &str),
    (b, was_b): (&str, &str),
    at_a: At,
    at_b: At,
) -> Changed {
    let left = |text: &str, was: &str, at| {
        if prose::is_scene_break(was) {
            Line::read(text, at)
        } else {
            before_words(text, at)
        }
    };
    let one = if Line::read(b, at_b).cells.is_empty() {
        Line::read(a, at_a)
    } else {
        left(a, was_a, at_a)
    };
    let form = |block| At::for_block(block).noted(at_b.noted.from, at_b.noted.on);
    let (two, at_b) = match Line::read(was_b, at_b).block {
        Block::Text => (
            second_side(b, at_b.noted),
            At::for_words().noted(at_b.noted.from, at_b.noted.on),
        ),
        // Nothing stands before it, so it's read as the line it is now.
        block if one.cells.is_empty() => {
            let at = form(block);
            (Line::read(b, at), at)
        }
        block => (left(b, was_b, at_b), form(block)),
    };
    join_read((a, one), (b, two), at_a, at_b)
}

fn join_read((a, one): (&str, Line), (b, two): (&str, Line), at_a: At, at_b: At) -> Changed {
    // A note that nothing closed ended with its line. It does still.
    let open = one
        .open_note()
        .filter(|_| !at_b.noted.from && !two.cells.is_empty());
    if let Some(open) = open {
        let words: String = a.chars().take(one.end()).collect();
        let a = shut_note(&words, open + 2);
        let one = Line::read(&a, at_a);
        return join_read((&a, one), (b, two), at_a, at_b);
    }
    // Whichever has words says what the paragraph is.
    if two.cells.is_empty() && !takes_second(&one, &two) {
        let x = one.end();
        let line = a.chars().take(x).collect();
        return Changed::at(line, x, one.look_at(x), at_a);
    }
    if takes_second(&one, &two) {
        // All of it, with the backslash that has it go on in the next line.
        let x = two.place(0);
        return Changed::at(b.to_string(), x, two.look_at(x), at_b);
    }
    let k = one.cells.len();
    let (left, right): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (mut one, mut two) = (one, two);
    let mended = bridge(&mut one.cells, &mut two.cells);
    let head = raw(&left, 0, one.end());
    let simple = head.clone() + &raw(&right, two.front, right.len());
    let want = [&one.cells[..], &two.cells[..]].concat();
    let look = one.cells[k - 1].look;
    let kept = At::for_block(one.block).noted(at_a.noted.from, at_b.noted.on);
    if !mended && same(&Line::read(&simple, kept).cells, &want) {
        return Changed::at(simple, head.chars().count(), look, kept);
    }
    let mut made = build(
        &one.signs(),
        &[
            Part {
                of: &one,
                chars: &left,
                cells: &one.cells,
            },
            Part {
                of: &two,
                chars: &right,
                cells: &two.cells,
            },
        ],
    );
    if two.goes_on {
        made.push('\\');
    }
    // A dot that was a word of it is no sign of a list now.
    protect(&one, &mut made, kept);
    let x = Line::read(&made, kept).place(k);
    Changed::at(made, x, look, kept)
}

/// A join preserves the second paragraph if the first has neither words nor
/// a form worth keeping. Empty headings, quotes and items still have a form.
pub(crate) fn takes_second(one: &Line, two: &Line) -> bool {
    one.cells.is_empty() && (!two.cells.is_empty() || one.front == 0 && two.front > 0)
}

/// Does everything in these cells look like this already?
pub fn all_look(line: &Line, cells: Range<usize>, which: usize) -> bool {
    let words = || {
        let all = line.cells[cells.clone()].iter();
        all.filter(|c| !c.kind.whole() && c.c.is_alphanumeric())
    };
    // A note beside words in the text doesn't have to look like them.
    let prose = words().any(|c| c.kind != Kind::Note);
    let mut words = words()
        .filter(|c| !prose || c.kind != Kind::Note)
        .peekable();
    if words.peek().is_none() {
        // No words, and maybe a source, which can have a look too.
        let mut whole = (line.cells[cells].iter())
            .filter(|c| c.kind.whole())
            .peekable();
        return whole.peek().is_some() && whole.all(|c| c.look[which]);
    }
    words.all(|c| c.look[which])
}

/// These cells in italics or in bold, or not any more. The line, and where
/// they are now.
pub(crate) fn style(
    text: &str,
    cells: Range<usize>,
    which: usize,
    on: bool,
    at: At,
) -> (String, usize, usize) {
    let line = Line::read(text, at);
    let as_it_was = (
        text.to_string(),
        line.place(cells.start),
        line.place(cells.end),
    );
    if cells.is_empty() {
        return as_it_was;
    }
    let chars: Vec<char> = text.chars().collect();
    let kept = At {
        noted: at.noted,
        ..At::for_block(line.block)
    };
    let styled = |some: Range<usize>| {
        let mut want = line.cells.clone();
        for c in &mut want[some] {
            c.look[which] = on;
        }
        let mut made = build(
            &raw(&chars, 0, line.front),
            &[Part {
                of: &line,
                chars: &chars,
                cells: &want,
            }],
        );
        if line.goes_on {
            made.push('\\');
        }
        protect(&line, &mut made, kept);
        let read = Line::read(&made, kept);
        same(&read.cells, &want).then_some((made, read))
    };
    // Marks can't always stand beside a dash or a note. The words can do
    // without the ones at their ends.
    let word = |k: &usize| {
        let c = &line.cells[*k];
        c.kind != Kind::Note && (c.kind.whole() || c.c.is_alphanumeric())
    };
    let words = || Some(cells.clone().find(word)?..cells.clone().rev().find(word)? + 1);
    // Nor can they stand in a word and then go on to the next one. There the
    // word gets it as a whole.
    let whole = |some: Range<usize>| {
        let shown = line.letters();
        let goes_on = |a: usize, b: usize| {
            let same = line.cells[a].kind == line.cells[b].kind;
            same && !line.cells[a].kind.whole()
                && [a, b].iter().all(|k| letters::in_word(&shown, *k))
        };
        let (mut a, mut b) = (some.start, some.end);
        while a > 0 && goes_on(a - 1, a) {
            a -= 1;
        }
        while b < shown.len() && goes_on(b - 1, b) {
            b += 1;
        }
        a..b
    };
    let Some((made, read)) = styled(cells.clone())
        .or_else(|| styled(words()?))
        .or_else(|| styled(whole(cells.clone())))
        .or_else(|| styled(whole(words()?)))
    else {
        return as_it_was;
    };
    if text.contains("%%wros-locator v1 ") {
        // A citation's locator only counts when its note is still attached.
        let before = crate::citations::PreparedCitations::from_raw(text);
        let after = crate::citations::PreparedCitations::from_raw(&made);
        if before
            .markers()
            .into_iter()
            .map(|m| m.items)
            .ne(after.markers().into_iter().map(|m| m.items))
        {
            return as_it_was;
        }
    }
    let (from, to) = (read.cells[cells.start].from, read.cells[cells.end - 1].to);
    (made, from, to)
}

/// `text` as another kind of paragraph, and how far its words moved.
pub(crate) fn become_block(text: &str, line: &Line, side: Side, block: Block) -> (String, isize) {
    let mut words: String = text.chars().skip(line.front).collect();
    let front = format!("{}{}", side.sign(), block.sign());
    let moved = front.chars().count() as isize - line.front as isize;
    if block == Block::Text {
        let escape = match Block::signed(&words) {
            (Block::Text, _) if number(&words).is_some() => number_dot(&words),
            (Block::Text, _) if side != Side::Left || Side::of(&words).0 == Side::Left => None,
            _ => Some(0),
        };
        if let Some(at) = escape {
            words.insert(at, '\\');
        }
    }
    (format!("{front}{words}"), moved)
}

/// What the page shows for a thing that isn't a letter. `chars` is the line,
/// `names` what a source is called.
pub fn shown(
    cell: &Cell,
    chars: &[char],
    names: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let said: String = chars.get(cell.from..cell.to)?.iter().collect();
    match cell.kind {
        Kind::Footnote => Some(
            said.trim_start_matches("[^")
                .trim_end_matches(']')
                .to_string(),
        ),
        Kind::Picture => {
            let words = said.trim_start_matches("![").split(']').next();
            let words = words.filter(|w| !w.is_empty()).unwrap_or("picture");
            Some(format!("▣ {words}"))
        }
        Kind::Cite => Some(cite(&said, names)),
        _ => None,
    }
}

/// `(Rao 42; Lee)`, the way a reader will meet it, more or less.
fn cite(raw: &str, names: &dyn Fn(&str) -> Option<String>) -> String {
    let Some(Ok(items)) = crate::citations::markers(raw)
        .into_iter()
        .next()
        .map(|m| m.items)
    else {
        return raw.to_string();
    };
    let said: Vec<String> = items
        .iter()
        .map(|c| {
            let name = names(c.key).unwrap_or_else(|| c.key.to_string());
            match (c.suppress_author, c.page) {
                (true, Some(p)) => p.to_string(),
                (false, Some(p)) => format!("{name} {p}"),
                _ => name,
            }
        })
        .collect();
    format!("({})", said.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn read(text: &str) -> Line {
        Line::read(text, At::default())
    }

    fn insert(text: &str, x: usize, typed: &str, look: Look) -> Changed {
        super::insert(text, x, typed, look, At::default())
    }

    fn delete(text: &str, a: usize, b: usize) -> Changed {
        super::delete(text, a, b, At::default())
    }

    fn split(text: &str, x: usize) -> (String, String, Look) {
        super::split(text, x, At::default())
    }

    fn join(a: &str, b: &str) -> Changed {
        super::join(a, b, At::default(), At::default())
    }

    fn style(text: &str, cells: Range<usize>, which: usize, on: bool) -> (String, usize, usize) {
        super::style(text, cells, which, on, At::default())
    }

    fn seen(s: &str) -> String {
        read(s)
            .cells
            .iter()
            .map(|c| if c.kind.whole() { '¤' } else { c.c })
            .collect()
    }

    fn looks(s: &str) -> String {
        read(s)
            .cells
            .iter()
            .map(|c| match c.look {
                [false, false] => '.',
                [true, false] => 'i',
                [false, true] => 'b',
                [true, true] => 'B',
            })
            .collect()
    }

    #[test]
    fn marks_are_out_of_sight_and_do_what_they_say() {
        for (text, shows, look) in [
            ("She *was* here.", "She was here.", "....iii......"),
            ("**No.** Not", "No. Not", "bbb...."),
            ("***All***", "All", "BBB"),
            ("*a **b** c*", "a b c", "iiBii"),
            ("2 * 3 * 4", "2 * 3 * 4", "........."),
            ("f**k that", "f**k that", "........."),
            (r"a \* star", "a * star", "........"),
            ("un*real*ly", "unreally", "..iiii.."),
            ("a %%fix this%% b", "a fix this b", "............"),
            ("see [[Wren|her]] now", "see her now", "..........."),
            (
                "read [this](http://a.b) now",
                "read this now",
                ".............",
            ),
            ("as said [@rao, p. 42].", "as said ¤.", ".........."),
            ("missed it[^1] all", "missed it¤ all", ".............."),
            ("![the weir](weir.png)", "¤", "."),
            ("## The *lot*", "The lot", "....iii"),
            ("> She sang", "She sang", "........"),
            ("• milk", "milk", "...."),
            ("1. eggs", "eggs", "...."),
            ("{.center} # One", "One", "..."),
            ("- Who's there?", "- Who's there?", ".............."),
            ("one line\\", "one line", "........"),
        ] {
            assert_eq!(seen(text), shows, "{text}");
            assert_eq!(looks(text), look, "{text}");
        }
        assert!(read("one line\\").goes_on);
        assert!(!read("two\\\\").goes_on);
        // A break between scenes, and a note with nothing in it, show.
        assert_eq!(seen("* * *"), "* * *");
        assert_eq!(seen("a %%%% b"), "a %%%% b");
    }

    /// Every place the cursor can go to with the arrow keys, there and back.
    #[test]
    fn the_cursor_steps_over_what_isnt_seen() {
        let walk = |s: &str| {
            let line = read(s);
            let mut on = vec![line.place(0)];
            while let Some(x) = line.step(on[on.len() - 1], true) {
                on.push(x);
            }
            let mut back = vec![line.end()];
            while let Some(x) = line.step(back[back.len() - 1], false) {
                back.push(x);
            }
            back.reverse();
            assert_eq!(on, back, "{s}");
            on
        };
        assert_eq!(walk("a *b* c"), [0, 1, 2, 4, 6, 7]);
        assert_eq!(walk("*b*"), [1, 3]);
        assert_eq!(walk("# Hi"), [2, 3, 4]);
        // Two places at each end of a note: in it, and beside it.
        assert_eq!(walk("a%%n%%b"), [0, 1, 3, 4, 6, 7]);
        assert_eq!(walk("%%n%%"), [0, 2, 3, 5]);
        assert_eq!(walk("x[^1]y"), [0, 1, 5, 6]);
    }

    /// What typing `typed` at `|` gives, the cursor shown the same way.
    fn typed(at: &str, typed: &str) -> String {
        let x = at.chars().position(|c| c == '|').unwrap();
        let mut now = Changed {
            line: at.replace('|', ""),
            x,
            look: None,
        };
        for c in typed.chars() {
            let look = now.look.unwrap_or_else(|| read(&now.line).look_at(now.x));
            now = insert(&now.line, now.x, &c.to_string(), look);
        }
        let mut chars: Vec<char> = now.line.chars().collect();
        chars.insert(now.x, '|');
        chars.into_iter().collect()
    }

    #[test]
    fn typing_goes_on_in_the_same_look() {
        assert_eq!(typed("*foo|*", "bar"), "*foobar|*");
        assert_eq!(typed("*foo|* now", " bar"), "*foo bar|* now");
        assert_eq!(typed("*foo*|", " bar"), "*foo* bar|");
        assert_eq!(typed("a|", "bc"), "abc|");
        assert_eq!(typed("**No|** way", ", no"), "**No, no|** way");
    }

    #[test]
    fn marks_typed_by_hand_still_work() {
        assert_eq!(typed("|", "She *was* here"), "She *was* here|");
        assert_eq!(typed("|", "**No.** Not"), "**No.** Not|");
        assert_eq!(typed("|", "2 * 3"), "2 * 3|");
        assert_eq!(typed("|", "a %%fix%% b"), "a %%fix%% b|");
    }

    #[test]
    fn a_new_look_begins_and_ends_where_it_is_asked_for() {
        let mut now = insert("She ", 4, "w", [true, false]);
        for c in "as".chars() {
            let look = now.look.unwrap_or_else(|| read(&now.line).look_at(now.x));
            now = insert(&now.line, now.x, &c.to_string(), look);
        }
        assert_eq!(now.line, "She *was*");
        assert_eq!(now.look, None);
        let now = insert(&now.line, now.x, " ", PLAIN);
        let now = insert(&now.line, now.x, "h", now.look.unwrap_or(PLAIN));
        assert_eq!(now.line, "She *was* h");
    }

    #[test]
    fn deleting_never_leaves_a_mark_behind() {
        let cut = |s: &str| {
            let a = s.chars().position(|c| c == '<').unwrap();
            let b = s.chars().position(|c| c == '>').unwrap() - 1;
            delete(&s.replace(['<', '>'], ""), a, b).line
        };
        for (from, left) in [
            ("a <*b*> c", "a  c"),
            ("a *<b>* c", "a  c"),
            ("a <*b c>d* e", "a *d* e"),
            ("a %%<note>%% b", "a  b"),
            ("a %%no<te%% b>c", "a %%no%%c"),
            ("it<[^1]> was", "it was"),
            (r"a <\*>b", "a b"),
            ("**<bold>**", ""),
        ] {
            assert_eq!(cut(from), left, "{from}");
        }
    }

    #[test]
    fn a_line_parts_and_joins_with_its_marks_whole() {
        let (a, b, look) = split("She *was very* tired", 8);
        assert_eq!((a.as_str(), b.as_str()), ("She *was*", " *very* tired"));
        assert_eq!(look, [true, false]);
        assert_eq!(
            join("She *was* ", "*very* tired").line,
            "She *was very* tired"
        );
        assert_eq!(join("one\\", "two").line, "onetwo");
        assert_eq!(join("", "# Two").line, "# Two");
        assert_eq!(join("One", "# Two").line, "OneTwo");
        let (a, b, _) = split("a %%one two%% b", 8);
        assert_eq!((a.as_str(), b.as_str()), ("a %%one %%", "%%two%% b"));
        let (a, b, _) = split("• milk and eggs", 6);
        assert_eq!((a.as_str(), b.as_str()), ("• milk", " and eggs"));
    }

    #[test]
    fn a_line_that_goes_on_still_does_after_an_empty_one_above_it_goes() {
        let now = join("", "one\\");
        assert_eq!((now.line.as_str(), now.x), ("one\\", 0));
        assert_eq!(join("", "> one\\").line, "> one\\");
        // The other way round it has nothing to go on to.
        assert_eq!(join("one\\", "").line, "one");
    }

    #[test]
    fn a_very_long_paragraph_is_deleted_quickly() {
        crate::dice::ends_within(15, || {
            let text = format!("Kept {}kept", "word ".repeat(40_000));
            let now = delete(&text, 5, 5 + 200_000);
            assert_eq!((now.line.as_str(), now.x), ("Kept kept", 5));
        });
    }

    /// A backslash at the end of what's pasted says that the paragraph goes on,
    /// and nothing about the stars before it.
    #[test]
    fn pasted_stars_stay_stars_before_a_line_that_goes_on() {
        for (text, typed, shown, look) in [
            ("*", "word*\\", "*word*", "......"),
            ("*", "*word*\\", "*word", ".iiii"),
            ("One ", "*word*\\", "One word", "....iiii"),
            ("One ", "two\\", "One two", "......."),
        ] {
            let x = text.chars().count();
            let made = insert_pasted(text, x, typed, PLAIN, At::default());
            assert_eq!(seen(&made.line), shown, "{}", made.line);
            assert_eq!(looks(&made.line), look, "{}", made.line);
            assert!(read(&made.line).goes_on, "{}", made.line);
            assert_eq!(made.x, made.line.chars().count());
        }
    }

    /// Nothing but a source is selected, and the key is pressed twice.
    #[test]
    fn a_source_alone_gets_a_look_and_loses_it_again() {
        let text = "See [@rao] there";
        let bold = style(text, 4..5, BOLD, true).0;
        assert!(!all_look(&read(text), 4..5, BOLD));
        assert!(all_look(&read(&bold), 4..5, BOLD), "{bold}");
        assert_eq!(style(&bold, 4..5, BOLD, false).0, text);
        // Beside words only those count, as before.
        assert!(!all_look(&read(&bold), 0..5, BOLD));
    }

    #[test]
    fn words_change_their_look() {
        let now = |s: &str, cells: Range<usize>, which, on| style(s, cells, which, on).0;
        assert_eq!(now("She was here", 4..7, ITALIC, true), "She *was* here");
        assert_eq!(now("She *was* here", 4..7, ITALIC, false), "She was here");
        assert_eq!(
            now("*She was here*", 4..7, ITALIC, false),
            "*She* was *here*"
        );
        let both = now("She *was* here", 4..7, BOLD, true);
        assert_eq!(looks(&both), "....BBB.....", "{both}");
        let line = read("*She* was");
        assert!(all_look(&line, 0..3, ITALIC) && !all_look(&line, 0..6, ITALIC));
        let (text, from, to) = style("She was here", 4..7, BOLD, true);
        let words: String = text.chars().skip(from).take(to - from).collect();
        assert_eq!(words, "was");
    }

    /// Whatever is done to it, a line keeps every letter it should and gets no
    /// others: thousands of small changes to made-up lines.
    #[test]
    fn no_change_loses_or_adds_a_letter() {
        let mut dice = crate::dice::Dice::new(0x5eed);
        let bits = [
            "a",
            "b",
            " ",
            " ",
            "word",
            "*",
            "**",
            "_",
            "*x*",
            "**y z**",
            "%%n%%",
            "[^1]",
            "[@k, p. 3]",
            "\\*",
            ".",
            ",",
            "“",
            "[[Wren]]",
            "é",
            "中",
        ];
        for round in 0..4000 {
            let mut text = String::new();
            if round % 5 == 0 {
                text.push_str(dice.pick(&["# ", "> ", "• ", "3. ", "{.right} "]));
            }
            for _ in 0..dice.below(9) {
                text.push_str(dice.pick(&bits));
            }
            if prose::is_scene_break(&text) {
                continue;
            }
            let line = read(&text);
            let n = line.cells.len();
            let shown = line.letters();
            for w in line.cells.windows(2) {
                assert!(w[0].to <= w[1].from, "{text}");
            }
            let (i, j) = (dice.below(n + 1), dice.below(n + 1));
            let (i, j) = (i.min(j), i.max(j));
            let gone = line.between(line.place(i), line.place(j));
            let mut left = shown.clone();
            left.drain(gone);
            let after = delete(&text, line.place(i), line.place(j));
            // What is left can be a break between scenes by itself.
            if !prose::is_scene_break(&after.line) {
                let now = read(&after.line);
                let (from, to) = (line.place(i), line.place(j));
                let mut want = line.cells.clone();
                want.drain(line.between(from, to));
                assert!(
                    now.letters() == left || woken(&now.cells, &want),
                    "{text:?} without {i}..{j}: {after:?}"
                );
            }
            let (a, b, _) = split(&text, line.place(i));
            if !prose::is_scene_break(&a) && !prose::is_scene_break(&b) {
                let both = [read(&a).cells, read(&b).cells].concat();
                let letters: Vec<char> = both.iter().map(|c| c.c).collect();
                assert!(
                    letters == shown || woken(&both, &line.cells),
                    "{text:?} at {i}: {a:?} {b:?}"
                );
            }
            if n > 0 {
                let (styled, _, _) = style(&text, i..j, round % 2, round % 3 == 0);
                assert_eq!(
                    read(&styled).letters(),
                    shown,
                    "{text:?} {i}..{j}: {styled:?}"
                );
            }
        }
    }
}

#[cfg(test)]
mod r2_tests {
    use super::tests::read;
    use super::*;

    /// What a private note says is in no export, so the list around it goes on.
    #[test]
    fn a_heading_in_a_private_note_leaves_the_list_open() {
        let kind = |lines: &[&str], y: usize| paragraphs(lines)[y].kind(lines[y]).0;
        for inside in ["# private", "* * *"] {
            let lines = ["1. first", "%%", inside, "%%", "2. second"];
            assert_eq!(kind(&lines, 4), Block::Number(2), "{inside}");
            // In the story it ends the list.
            let lines = ["1. first", inside, "2. second"];
            assert_eq!(kind(&lines, 2), Block::Text, "{inside}");
        }
    }

    #[test]
    fn r2_link_and_note_look() {
        for s in ["*[[lamp]]*", "*%%lamp%%*"] {
            let line = read(s);
            assert!(all_look(&line, 0..line.cells.len(), 0), "{s}");
        }
    }

    #[test]
    fn r2_stand_on_a_letter() {
        assert_eq!(read("e\u{301}").stand(1), 0);
    }
}
