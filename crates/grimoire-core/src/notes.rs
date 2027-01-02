//! Notes to yourself that never reach the book.
//!
//! Two kinds, both plain text so the file stays readable anywhere:
//!
//! - `%% … %%` — Obsidian's comment syntax, so a vault shows them as comments
//!   too. One may span lines. A `%%` with no partner closes at the end of its
//!   own line rather than swallowing the rest of the scene (Obsidian would hide
//!   the rest of the file), so one stray `%%` can't drop half a chapter out of
//!   an export.
//! - `TK` — the publishing mark for "to come": a gap to fill later. Standalone
//!   and in capitals (`TKTK` too), so "TKO" or "Atka" are left alone.
//!
//! Neither is counted as words, and neither goes into a compile or export.
//! On disk they are kept exactly as typed.

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
    /// `%% … %%`, fences included.
    Note,
    /// `TK`.
    Tk,
}

/// Byte ranges of every note in `text`, fences included. A note may cross
/// lines; one left open ends with its line. In a block of source the signs are
/// the source's own, as they are on the page.
pub fn note_ranges(text: &str) -> Vec<(usize, usize)> {
    note_ranges_with(text, false)
}

/// The most that is read again to tell code from notes. A book doesn't come near.
/// Past it, code is known by its backticks alone, without the links and tags that
/// can have some of their own.
const MOST_READ_AGAIN: usize = 8 << 20;

/// How much of the code that was found is out of date because of a note.
enum Old {
    No,
    /// What's left of the paragraph after the note, which ends here.
    Paragraph(usize),
    /// Everything after it.
    All(usize),
}

fn note_ranges_with(text: &str, voice_v1: bool) -> Vec<(usize, usize)> {
    if !text.contains("%%") {
        return Vec::new();
    }
    let mut code = VecDeque::new();
    if !voice_v1 && text.contains('`') {
        code.extend(code_spans(text));
    }
    let mut out = Vec::new();
    let mut from = 0;
    let mut closers = None;
    let mut old = Old::No;
    let mut left = Some(MOST_READ_AGAIN);
    let mut signs = None;
    while let Some(a) = text[from..].find("%%").map(|i| from + i) {
        if !voice_v1 && let Some(end) = source_end(text, from, a, &mut closers) {
            from = end;
            continue;
        }
        // Code around it can only begin in between. If there's none, nothing
        // has to be read again yet.
        let between = text[from..a].contains('`');
        let again = match old {
            _ if !between || left.is_none() => None,
            Old::No => None,
            Old::Paragraph(at) => Some(paragraph_around(text, at)),
            Old::All(at) => Some((paragraph_around(text, at).0, text.len())),
        };
        let again = again.filter(|&(_, end)| from < end);
        if let Some((start, end)) = again {
            left = left.and_then(|left| left.checked_sub(end - start));
        }
        if left.is_none() {
            code.clear();
            let signs = signs.get_or_insert_with(|| backticks(text));
            if between && let Some(end) = code_by_signs(text, from, a, signs) {
                from = end;
                continue;
            }
        } else if let Some((start, end)) = again {
            while code.front().is_some_and(|range| range.start < end) {
                code.pop_front();
            }
            let again = code_spans(&without_notes(&text[start..end], start, &out));
            for range in again.into_iter().rev() {
                if start + range.start >= from {
                    code.push_front(start + range.start..start + range.end);
                }
            }
        }
        if between {
            old = Old::No;
        }
        while code
            .front()
            .is_some_and(|range| range.end <= a || range.start < from)
        {
            code.pop_front();
        }
        if between && let Some(span) = code.front().filter(|span| span.contains(&a)) {
            from = span.end;
            continue;
        }
        // Backticks within a private note do not change where the note ends.
        match text[a + 2..].find("%%").map(|i| a + 2 + i) {
            Some(b) => {
                out.push((a, b + 2));
                from = b + 2;
            }
            None => {
                let end = text[a..].find('\n').map_or(text.len(), |i| a + i);
                out.push((a, end));
                from = end;
            }
        }
        if from >= text.len() {
            break;
        }
        // A backtick in a note makes no code with one after it, and half a link
        // in it makes no link. So what is left of the paragraph has to be read
        // again without what the note says, and all of the rest if the note
        // opens a block.
        if !voice_v1 {
            let note = &text[out[out.len() - 1].0..from];
            let opens = |sign: &str| note.contains(sign);
            if note.contains('\n') && (opens("```") || opens("~~~") || opens("<")) {
                old = Old::All(from);
            } else if !matches!(old, Old::All(_)) {
                old = Old::Paragraph(from);
            }
        }
    }
    out
}

#[cfg(test)]
thread_local! {
    /// How much was read to find code.
    static READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How much was read to turn bytes into letters.
    static LETTERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Where the code in `text` stands, backticks included.
fn code_spans(text: &str) -> Vec<Range<usize>> {
    use pulldown_cmark::{Event, Options, Parser};
    #[cfg(test)]
    READ.set(READ.get() + text.len());
    Parser::new_ext(text, Options::ENABLE_FOOTNOTES)
        .into_offset_iter()
        .filter_map(|(event, range)| matches!(event, Event::Code(_)).then_some(range))
        .collect()
}

/// Where the backticks in `text` begin, by how many stand together.
fn backticks(text: &str) -> HashMap<usize, Vec<usize>> {
    #[cfg(test)]
    READ.set(READ.get() + text.len());
    let mut all: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut at = 0;
    while let Some(start) = text[at..].find('`').map(|i| at + i) {
        let count = text[start..].bytes().take_while(|&b| b == b'`').count();
        all.entry(count).or_default().push(start);
        at = start + count;
    }
    all
}

/// The end of the code that begins after `from` and has `to` in it, going by the
/// backticks alone.
fn code_by_signs(
    text: &str,
    from: usize,
    to: usize,
    signs: &HashMap<usize, Vec<usize>>,
) -> Option<usize> {
    let mut at = from;
    while let Some(start) = text[at..to].find('`').map(|i| at + i) {
        let slashes = text[from..start].bytes().rev();
        if slashes.take_while(|&b| b == b'\\').count() % 2 == 1 {
            at = start + 1;
            continue;
        }
        let count = text[start..].bytes().take_while(|&b| b == b'`').count();
        at = start + count;
        let all = signs.get(&count)?;
        let Some(&close) = all.get(all.partition_point(|&sign| sign < at)) else {
            continue;
        };
        // Code ends with its paragraph.
        let mut lines = text[at..close].split_inclusive('\n').skip(1);
        if lines.any(|line| line.ends_with('\n') && line.trim().is_empty()) {
            continue;
        }
        at = close + count;
        if at > to {
            return Some(at);
        }
    }
    None
}

/// The lines around `at` up to the blank ones, from the first sign in them.
fn paragraph_around(text: &str, at: usize) -> (usize, usize) {
    let mut start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    while let Some(above) = text[..start].strip_suffix('\n') {
        let line = above.rfind('\n').map_or(0, |i| i + 1);
        if above[line..].trim().is_empty() {
            break;
        }
        start = line;
    }
    start += text[start..at].len() - text[start..at].trim_start().len();
    let mut end = at;
    for (i, line) in text[at..].split_inclusive('\n').enumerate() {
        if i > 0 && line.trim().is_empty() {
            break;
        }
        end += line.len();
    }
    (start, end)
}

/// `part`, which starts at `start`, with an `x` for every byte in a note.
fn without_notes(part: &str, start: usize, notes: &[(usize, usize)]) -> String {
    let mut bytes = part.as_bytes().to_vec();
    for &(a, b) in notes.iter().rev().take_while(|&&(_, b)| b > start) {
        let from = a.max(start) - start;
        for byte in &mut bytes[from..b - start] {
            if *byte != b'\n' {
                *byte = b'x';
            }
        }
    }
    String::from_utf8(bytes).unwrap_or_default()
}

/// Where the lines with nothing but backticks begin, by how many they have.
fn fences_alone(text: &str) -> HashMap<usize, Vec<usize>> {
    #[cfg(test)]
    READ.set(READ.get() + text.len());
    let mut all: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut at = 0;
    for line in text.split('\n') {
        if line.len() >= 3 && line.bytes().all(|b| b == b'`') {
            all.entry(line.len()).or_default().push(at);
        }
        at += line.len() + 1;
    }
    all
}

/// The end of the first block of source that begins between `from` and `to`, by
/// the rule of [`crate::clean::fence_ends`].
fn source_end(
    text: &str,
    from: usize,
    to: usize,
    closers: &mut Option<HashMap<usize, Vec<usize>>>,
) -> Option<usize> {
    if !text[from..to].contains("```") {
        return None;
    }
    let mut at = from;
    if from > 0 && !text[..from].ends_with('\n') {
        at += text[from..].find('\n')? + 1;
    }
    while at < to {
        let line = text[at..].split('\n').next().unwrap_or_default();
        let next = at + line.len() + 1;
        let ticks = line.bytes().take_while(|&b| b == b'`').count();
        if ticks >= 3 && !line[ticks..].contains('`') {
            let all = closers
                .get_or_insert_with(|| fences_alone(text))
                .get(&ticks);
            let below = all.and_then(|all| all.get(all.partition_point(|&at| at < next)));
            if let Some(end) = below {
                return Some(end + ticks);
            }
        }
        at = next;
    }
    None
}

/// Is this whitespace-separated token a TK, allowing the punctuation around
/// it (`TK.`, `(TK)`, `TKTK,`)?
pub fn is_tk_token(token: &str) -> bool {
    let core = token.trim_matches(|c: char| !c.is_alphanumeric());
    tk_letters(core)
}

fn tk_letters(s: &str) -> bool {
    !s.is_empty() && s.len().is_multiple_of(2) && s.as_bytes().chunks(2).all(|p| p == b"TK")
}

/// Byte ranges of the TKs in `text` that sit outside notes.
pub fn tk_ranges(text: &str) -> Vec<(usize, usize)> {
    if !text.contains("TK") {
        return Vec::new();
    }
    tk_ranges_outside(text, &note_ranges(text))
}

fn tk_ranges_outside(text: &str, notes: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let in_note = |i: usize| notes.iter().any(|&(a, b)| i >= a && i < b);
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while let Some(k) = text[i..].find("TK").map(|k| i + k) {
        // Extend over TKTK…
        let mut end = k + 2;
        while text[end..].starts_with("TK") {
            end += 2;
        }
        let before = text[..k].chars().next_back();
        let after = text[end..].chars().next();
        let standalone = before.is_none_or(|c| !c.is_alphanumeric())
            && after.is_none_or(|c| !c.is_alphanumeric());
        if standalone && !in_note(k) {
            out.push((k, end));
        }
        i = end;
        if i >= bytes.len() {
            break;
        }
    }
    out
}

/// Every note and TK in `text`, in order, as byte ranges.
pub fn ranges(text: &str) -> Vec<(usize, usize, MarkKind)> {
    ranges_with(text, false)
}

/// Keep the original projection for profiles saved as writingdeck-native-1.
pub(crate) fn voice_v1_ranges(text: &str) -> Vec<(usize, usize, MarkKind)> {
    ranges_with(text, true)
}

fn ranges_with(text: &str, voice_v1: bool) -> Vec<(usize, usize, MarkKind)> {
    let notes = note_ranges_with(text, voice_v1);
    let tks = tk_ranges_outside(text, &notes);
    let mut out: Vec<(usize, usize, MarkKind)> = notes
        .into_iter()
        .map(|(a, b)| (a, b, MarkKind::Note))
        .chain(tks.into_iter().map(|(a, b)| (a, b, MarkKind::Tk)))
        .collect();
    out.sort_by_key(|r| r.0);
    out
}

/// Could `text` hold a note or a TK at all? The cheap test that keeps counting
/// ordinary prose as fast as it always was.
fn may_have_marks(text: &str) -> bool {
    text.contains("%%") || text.contains("TK")
}

/// The same text with letters in the place of every closed note, for what looks
/// for code: what a note says starts none. Each place stays where it is.
pub fn covered(text: &str) -> Cow<'_, str> {
    let notes = note_ranges(text);
    let closed = |&&(from, to): &&(usize, usize)| text[from + 2..to].ends_with("%%");
    if !notes.iter().any(|note| closed(&note)) {
        return Cow::Borrowed(text);
    }
    let mut out = text.as_bytes().to_vec();
    for &(from, to) in notes.iter().filter(closed) {
        for byte in &mut out[from..to] {
            if !matches!(byte, b'\n' | b'\r') {
                *byte = b'x';
            }
        }
    }
    Cow::Owned(String::from_utf8_lossy(&out).into_owned())
}

/// Words, not counting notes or TKs.
pub fn count_words(text: &str) -> usize {
    if !may_have_marks(text) {
        return text.split_whitespace().filter(|t| !is_sign(t)).count();
    }
    strip_notes(text)
        .split_whitespace()
        .filter(|t| !is_sign(t) && !is_tk_token(t))
        .count()
}

/// The dot of a list, or what sets a paragraph in the middle or on the right.
fn is_sign(token: &str) -> bool {
    token.starts_with(['•', '{']) && matches!(token, "•" | "{.center}" | "{.right}")
}

/// A scene without its private notes, line for line as it was, and where each
/// of its places is in the scene. Spaces in a note's stead would make code of
/// a line that starts with one.
pub(crate) struct Public {
    pub text: String,
    /// Where each piece starts, here and in the scene.
    pieces: Vec<(usize, usize)>,
    notes: Vec<(usize, usize)>,
}

impl Public {
    pub fn of(scene: &str) -> Self {
        let mut public = Self {
            text: String::with_capacity(scene.len()),
            pieces: Vec::new(),
            notes: note_ranges(scene),
        };
        let mut from = 0;
        for (a, b) in public.notes.clone() {
            public.add(scene, from..a);
            for (i, _) in scene[a..b].match_indices(['\n', '\r']) {
                public.add(scene, a + i..a + i + 1);
            }
            from = b;
        }
        public.add(scene, from..scene.len());
        // The end of both, also when a note is the last thing.
        public.pieces.push((public.text.len(), scene.len()));
        public
    }

    fn add(&mut self, scene: &str, piece: Range<usize>) {
        if !piece.is_empty() {
            self.pieces.push((self.text.len(), piece.start));
            self.text.push_str(&scene[piece]);
        }
    }

    /// Whether this place in the scene is inside a private note.
    pub fn in_a_note(&self, at: usize) -> bool {
        let next = self.notes.partition_point(|&(_, end)| end <= at);
        self.notes.get(next).is_some_and(|&(start, _)| start <= at)
    }

    /// Where the byte at `at` is in the scene: after a note that comes before it.
    pub fn start(&self, at: usize) -> usize {
        let next = self.pieces.partition_point(|&(here, _)| here <= at);
        let (here, there) = self.pieces[next - 1];
        there + at - here
    }

    /// Where something that ends at `at` ends in the scene: before a note that
    /// comes after it.
    pub fn end(&self, at: usize) -> usize {
        at.checked_sub(1).map_or(0, |last| self.start(last) + 1)
    }
}

/// `text` with the notes taken out. A line that held nothing but a note goes
/// with it (and one blank line beside it, so no empty paragraph is left), and
/// the gap a note leaves mid-sentence is closed to one space.
pub fn strip_notes(text: &str) -> Cow<'_, str> {
    strip_notes_with_seams(text, |_, _, _| {})
}

/// Also report the source piece directly before each removed note and the
/// piece's end in the output, after trimming and dropping private lines. A
/// piece that lost the spaces at its end isn't reported.
pub(crate) fn strip_notes_with_seams(
    text: &str,
    mut seam: impl FnMut(Range<usize>, Range<usize>, usize),
) -> Cow<'_, str> {
    let notes = note_ranges(text);
    if notes.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut public = String::new();
    let mut first_line = true;
    let mut last_blank = true;
    let mut dropped = false;
    let mut notes = notes.into_iter().peekable();
    let mut seams = Vec::new();
    let mut start = 0;
    for line in text.split('\n') {
        let end = start + line.len();
        while notes.next_if(|&(_, b)| b <= start).is_some() {}
        let mut out = String::new();
        let mut touched = false;
        let mut pos = start;
        while let Some(&(a, b)) = notes.peek().filter(|&&(a, _)| a < end) {
            touched = true;
            if a > pos {
                let skipped = join(&mut out, &text[pos..a], &mut seams);
                seams.push((pos + skipped..a, a..b, out.len()));
            }
            pos = b.min(end);
            if b > end {
                break;
            }
            notes.next();
        }
        let kept = if touched {
            join(&mut out, &text[pos..end], &mut seams);
            out.trim_end()
        } else {
            line
        };
        let blank = kept.trim().is_empty();
        if touched && blank {
            dropped = true;
        } else if !(dropped && blank && last_blank) {
            if !first_line {
                public.push('\n');
            }
            for (piece, note, end) in seams.drain(..) {
                if end <= kept.len() {
                    seam(piece, note, public.len() + end);
                }
            }
            public.push_str(kept);
            first_line = false;
            last_blank = blank;
            dropped &= blank;
        }
        seams.clear();
        start = end + 1;
    }
    Cow::Owned(public)
}

/// The piece before a removed note, the note, and where the piece ends.
type Seam = (Range<usize>, Range<usize>, usize);

/// Append `piece` after a removed note, keeping a single space at the seam,
/// and none where the piece goes on with the end of a sentence. Gives back
/// how much of the piece was left off its front, and forgets the seams whose
/// words were cut short.
fn join(out: &mut String, piece: &str, seams: &mut Vec<Seam>) -> usize {
    let kept = if out.ends_with(' ') {
        piece.trim_start_matches(' ')
    } else {
        piece
    };
    if kept.len() == piece.len() && goes_on(piece) && !out.trim_end_matches(' ').is_empty() {
        out.truncate(out.trim_end_matches(' ').len());
        while seams.pop_if(|(_, _, end)| *end > out.len()).is_some() {}
    }
    out.push_str(kept);
    piece.len() - kept.len()
}

/// Does `piece` begin with a sign that ends the words before it? One right
/// before a letter belongs to the next word: “’twas”, “.45”.
fn goes_on(piece: &str) -> bool {
    let sign = |c: char| !c.is_alphanumeric() && !c.is_whitespace();
    piece.starts_with(|c| ",.;:!?…)]}’”»\"'".contains(c))
        && !(piece.trim_start_matches(sign)).starts_with(char::is_alphanumeric)
}

/// Lines back into text; `None` is a line that held only a note, dropped with
/// the blank line after it when that would leave two in a row.
fn assemble(lines: Vec<Option<String>>) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut dropped = false;
    for l in lines {
        match l {
            None => dropped = true,
            Some(s) => {
                let blank = s.trim().is_empty();
                let last_blank = out.last().is_none_or(|p| p.trim().is_empty());
                if dropped && blank && last_blank {
                    continue;
                }
                if !blank {
                    dropped = false;
                }
                out.push(s);
            }
        }
    }
    out.join("\n")
}

/// The text as it goes into the book: notes and TKs out. A TK takes the space
/// before it along, and leaves any closing punctuation on the word before
/// ("to TK." becomes "to.").
pub fn strip(text: &str) -> Cow<'_, str> {
    if !may_have_marks(text) {
        return Cow::Borrowed(text);
    }
    let noted = strip_notes(text);
    if !noted.contains("TK") {
        return noted;
    }
    let lines: Vec<Option<String>> = noted
        .split('\n')
        .map(|line| {
            if tk_ranges(line).is_empty() {
                return Some(line.to_string());
            }
            let kept = strip_tks(line);
            (!kept.trim().is_empty()).then_some(kept)
        })
        .collect();
    Cow::Owned(assemble(lines))
}

fn strip_tks(line: &str) -> String {
    let lead: String = line.chars().take_while(|c| c.is_whitespace()).collect();
    let mut words: Vec<String> = Vec::new();
    // An opening mark from a TK, waiting for the word it belongs to.
    let mut opening = String::new();
    for token in line.split_whitespace() {
        if !is_tk_token(token) {
            words.push(std::mem::take(&mut opening) + token);
            continue;
        }
        // Only the TK letters go; every mark around them is the writer's.
        let core = token.trim_start_matches(|c: char| !c.is_alphanumeric());
        let before = &token[..token.len() - core.len()];
        let after = core.trim_start_matches(['T', 'K']);
        match (before.is_empty(), after.is_empty(), words.last_mut()) {
            (true, true, _) => {}
            // Closing marks sit tight against the word before.
            (true, false, Some(prev)) if opening.is_empty() => prev.push_str(after),
            // Opening marks wait for the next word.
            (false, true, _) => opening.push_str(before),
            _ => words.push(std::mem::take(&mut opening) + before + after),
        }
    }
    if !opening.is_empty() {
        words.push(opening);
    }
    // A line that was only a placeholder (`TK.`) goes, marks and all.
    if !words.iter().any(|w| w.chars().any(char::is_alphanumeric)) {
        return String::new();
    }
    format!("{lead}{}", words.join(" "))
}

/// For the editor: per line, the char ranges (start, end) of notes and TKs,
/// following notes across lines.
pub fn line_spans(lines: &[String]) -> Vec<Vec<(usize, usize, MarkKind)>> {
    let mut out = vec![Vec::new(); lines.len()];
    if !lines.iter().any(|l| may_have_marks(l)) {
        return out;
    }
    let text = lines.join("\n");
    // Byte offset of each line's start.
    let mut starts = Vec::with_capacity(lines.len());
    let mut at = 0;
    for l in lines {
        starts.push(at);
        at += l.len() + 1;
    }
    let (mut first, mut counted) = (0, (0, (0, 0)));
    for (a, b, kind) in ranges(&text) {
        while starts[first] + lines[first].len() < a {
            first += 1;
        }
        for (i, l) in lines.iter().enumerate().skip(first) {
            #[cfg(test)]
            READ.set(READ.get() + 1);
            let (ls, le) = (starts[i], starts[i] + l.len());
            if b <= ls {
                break;
            }
            if a == le && b > le {
                continue;
            }
            let (from, to) = (a.max(ls) - ls, b.min(le) - ls);
            if to > from || (kind == MarkKind::Note && a <= ls && b > le) {
                // Counted on from the one before it on this line.
                let (byte, char) = if counted.0 == i { counted.1 } else { (0, 0) };
                let start = char + letters(&l[byte..from]);
                let end = start + letters(&l[from..to]);
                out[i].push((start, end, kind));
                counted = (i, (to, end));
            }
        }
    }
    out
}

fn letters(part: &str) -> usize {
    #[cfg(test)]
    LETTERS.set(LETTERS.get() + part.len());
    part.chars().count()
}

/// One note or TK found in a scene.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub kind: MarkKind,
    /// Line and char column where it starts, in the scene's prose, and the
    /// column where it ends on that same line.
    pub line: usize,
    pub col: usize,
    pub end: usize,
    /// A one-line glimpse: the note's words, or the prose around a TK.
    pub snippet: String,
}

/// Every note and TK in one scene's prose, in order.
pub fn marks(text: &str) -> Vec<Mark> {
    if !may_have_marks(text) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let (mut previous, mut line, mut col) = (0, 0, 0);
    for (a, b, kind) in ranges(text) {
        for ch in text[previous..a].chars() {
            if ch == '\n' {
                line += 1;
                col = 0;
            } else {
                col += 1;
            }
        }
        previous = a;
        let first_end = text[a..b].find('\n').map_or(b, |i| a + i);
        let end = col + text[a..first_end].chars().count();
        let snippet = match kind {
            MarkKind::Note => {
                let inner = text[a..b].trim_start_matches("%%").trim_end_matches("%%");
                one_line(inner)
            }
            MarkKind::Tk => {
                // Bound both the scan and the owned preview even on a pasted
                // paragraph with thousands of TK marks.
                let start = text[..a]
                    .char_indices()
                    .rev()
                    .take(96)
                    .take_while(|(_, c)| *c != '\n')
                    .last()
                    .map_or(a, |(i, _)| i);
                let limit = text[a..]
                    .char_indices()
                    .take(160)
                    .take_while(|(_, c)| *c != '\n')
                    .last()
                    .map_or(a, |(i, c)| a + i + c.len_utf8());
                one_line(&text[start..limit])
            }
        };
        out.push(Mark {
            kind,
            line,
            col,
            end,
            snippet,
        });
    }
    out
}

fn one_line(s: &str) -> String {
    let joined = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.is_empty() {
        "(empty note)".into()
    } else {
        joined
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r8_a_backtick_in_a_note_never_shows_the_next_one() {
        for (text, out) in [
            (
                "A %% ` %% B `code` C %% secret ` words %% D",
                "A B `code` C D",
            ),
            ("A %% ` %% B %% secret ` words %% D", "A B D"),
            (
                "> A %% ` %% B\n> `code` C %% secret ` words %% D",
                "> A B\n> `code` C D",
            ),
            // The signs in code are still the code's own.
            ("A %% ` %% B `50 %% 7` C %% no %% D", "A B `50 %% 7` C D"),
            (
                "A `50 %% 7` B %% ` %% C `8 %% 9` D",
                "A `50 %% 7` B C `8 %% 9` D",
            ),
            (
                "A %% ` %% B\n\nC `8 %% 9` D %% no %% E",
                "A B\n\nC `8 %% 9` D E",
            ),
            (
                "%%\none `\n\ntwo\n%% B `8 %% 9` C %% no ` %% D",
                " B `8 %% 9` C D",
            ),
        ] {
            assert_eq!(strip(text), out, "{text:?}");
        }
    }

    /// What opens a block of source inside a note opens none outside of it.
    #[test]
    fn a_block_of_source_in_a_note_never_shows_the_next_one() {
        for fence in ["```", "~~~", "<!--"] {
            let t = format!("`%%` %% `\n{fence}\n%%\n\n`50 %% 7` and %% secret %% done.");
            let out = strip_notes(&t).into_owned();
            assert!(!out.contains("secret"), "{out}");
            assert!(out.contains("`50 %% 7` and"), "{out}");
        }
    }

    /// A paragraph isn't read again for every note in it.
    #[test]
    fn many_notes_with_a_backtick_in_one_paragraph_are_found_quickly() {
        READ.set(0);
        let t = "%% ` %% prose ".repeat(500);
        assert_eq!(note_ranges(&t).len(), 500);
        assert!(READ.get() < t.len() * 10, "{} for {}", READ.get(), t.len());
    }

    #[test]
    fn notes_and_tks_are_not_words() {
        assert_eq!(count_words("one two three"), 3);
        assert_eq!(count_words("one %% not these four words %% two"), 2);
        assert_eq!(count_words("She went to TK and back."), 5);
        assert_eq!(count_words("She went to TK."), 3);
        assert_eq!(count_words("TKO in the (TKTK) fourth"), 4);
        assert_eq!(count_words("Atka TKs"), 2);
    }

    #[test]
    fn a_note_can_cross_lines() {
        let t = "First para.\n\n%%\nremember the gravel\nand the dog\n%%\n\nSecond para.";
        assert_eq!(count_words(t), 4);
        assert_eq!(strip(t), "First para.\n\nSecond para.");
    }

    #[test]
    fn the_signs_in_a_block_of_source_hide_nothing() {
        let source = "```\n50 %% 7\n```";
        let t = format!("One two.\n\n{source}\n\nThree %% private %% four.");
        let out = format!("One two.\n\n{source}\n\nThree four.");
        assert_eq!(strip(&t), out);
        let t = format!("One two.\n\n{source}\n\nFour five six.");
        assert_eq!(strip(&t), t);
        // A note with such a block in it hides all of it.
        let t = "One.\n\n%%\n```\nx\n```\n%%\n\nTwo.";
        assert_eq!(strip(t), "One.\n\nTwo.");
        // Without an end it's no block, as on the page.
        assert_eq!(strip("```\nOne %% private %% two."), "```\nOne two.");
    }

    #[test]
    fn a_stray_opening_only_hides_its_own_line() {
        let t = "Kept words %% forgot to close\nNext line counts.";
        assert_eq!(count_words(t), 5);
        assert_eq!(strip(t), "Kept words\nNext line counts.");
    }

    #[test]
    fn a_note_before_a_comma_leaves_no_gap() {
        for (with, without) in [
            (
                "It was dark %% how? %%, and cold.",
                "It was dark, and cold.",
            ),
            ("It was dark %% how? %%.", "It was dark."),
            (
                "“Is it dark %% how? %%?” she said.",
                "“Is it dark?” she said.",
            ),
            (
                "(It was dark %% how? %%) She left.",
                "(It was dark) She left.",
            ),
            ("It was %% how? %%... dark.", "It was... dark."),
            // These belong to the word that comes next.
            (
                "She had a %% check %%.45 with her.",
                "She had a .45 with her.",
            ),
            ("Then %% check %%’twas dark.", "Then ’twas dark."),
            ("He said %% check %%\"Go.\"", "He said \"Go.\""),
            ("It was dark %% how? %%— or not.", "It was dark — or not."),
            // And here the writer has a space before the sign.
            (
                "Il fait noir %% ? %% ; elle part.",
                "Il fait noir ; elle part.",
            ),
        ] {
            assert_eq!(strip_notes(with), without);
        }
    }

    #[test]
    fn stripping_closes_the_gap_and_keeps_punctuation() {
        assert_eq!(strip("She ran %% faster? %% home."), "She ran home.");
        assert_eq!(strip("She drove to TK."), "She drove to.");
        assert_eq!(strip("to TK and back"), "to and back");
        assert_eq!(strip("%% only a note %%\nProse."), "Prose.");
        assert_eq!(strip("  Indented %%x%% line"), "  Indented line");
    }

    #[test]
    fn a_tk_takes_only_its_own_letters_with_it() {
        // Closing quotes and brackets stay, tight against the word before.
        assert_eq!(strip("Ada said \"Go to TK.\""), "Ada said \"Go to.\"");
        assert_eq!(
            strip("Ada said \"Go to TK!\" and ran"),
            "Ada said \"Go to!\" and ran"
        );
        assert_eq!(strip("the year (TK) it fell"), "the year () it fell");
        assert_eq!(strip("the year TK) it fell"), "the year) it fell");
        // An opening mark stays with the word after it.
        assert_eq!(strip("she said \"TK and then\""), "she said \"and then\"");
        assert_eq!(strip("\"TK,\" she said."), "\",\" she said.");
        assert_eq!(strip("dash TK— and on"), "dash— and on");
        assert_eq!(strip("Before.\n(TK.)\nAfter."), "Before.\nAfter.");
    }

    #[test]
    fn plain_prose_is_untouched_and_borrowed() {
        let t = "Nothing to see — here.\n\nAt all.";
        assert!(matches!(strip(t), Cow::Borrowed(_)));
        assert_eq!(strip(t), t);
    }

    #[test]
    fn tks_inside_notes_are_part_of_the_note() {
        let t = "A %% TK later %% B TK";
        let r = ranges(t);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].2, MarkKind::Note);
        assert_eq!(r[1].2, MarkKind::Tk);
        assert_eq!(&t[r[1].0..r[1].1], "TK");
    }

    #[test]
    fn editor_spans_follow_a_note_across_lines() {
        let lines: Vec<String> = ["Before %% open", "inside", "close %% after TK"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let s = line_spans(&lines);
        assert_eq!(s[0], vec![(7, 14, MarkKind::Note)]);
        assert_eq!(s[1], vec![(0, 6, MarkKind::Note)]);
        assert_eq!(s[2], vec![(0, 8, MarkKind::Note), (15, 17, MarkKind::Tk)]);
    }

    #[test]
    fn rc36_risk_c_004_long_tk_lines_keep_bounded_context_and_positions() {
        let text = format!("Intro\n{}end", "é TK ".repeat(4096));
        let found = marks(&text);
        assert_eq!(found.len(), 4096);
        assert!(
            found
                .iter()
                .all(|m| m.snippet.chars().count() <= 256 && m.snippet.contains("TK"))
        );
        assert_eq!((found[4095].line, found[4095].col), (1, 4095 * 5 + 2));
    }

    #[test]
    fn marks_give_line_column_and_a_glimpse() {
        let t = "One.\nTwo %% check the\ndates %% three TK four.";
        let m = marks(t);
        assert_eq!(m.len(), 2);
        assert_eq!((m[0].line, m[0].col, m[0].kind), (1, 4, MarkKind::Note));
        assert_eq!(m[0].end, 16);
        assert_eq!(m[0].snippet, "check the dates");
        assert_eq!((m[1].line, m[1].kind), (2, MarkKind::Tk));
        assert_eq!(m[1].snippet, "dates %% three TK four.");
    }

    #[test]
    fn many_notes_in_many_lines_are_each_looked_for_once() {
        let lines: Vec<String> = (0..2000)
            .map(|i| format!("TK, %% {i} %%"))
            .chain(["a %% over".into(), "two %% b".into()])
            .collect();
        READ.set(0);
        let spans = line_spans(&lines);
        assert!(spans[..2000].iter().all(|l| l.len() == 2), "{spans:?}");
        assert_eq!(spans[2000], [(2, 9, MarkKind::Note)]);
        assert_eq!(spans[2001], [(0, 6, MarkKind::Note)]);
        // Also what was read to find the notes themselves.
        assert!(READ.get() < 10 * lines.len(), "{}", READ.get());
    }

    /// Nobody writes this. A file from someone else can have it, and a scene
    /// has to open. What is private stays private then.
    #[test]
    fn thousands_of_notes_with_code_signs_do_not_stop_the_page() {
        let text = "%%`secret%%`a` ".repeat(1500);
        READ.set(0);
        let notes = note_ranges(&text);
        assert!(READ.get() < 9 << 20, "{}", READ.get());
        assert!(!strip(&text).contains("secret"));
        assert_eq!(notes.len(), 1500);
    }

    /// Also past the most that is read again: what stands in code is no sign of
    /// a note, or the next one would end where it begins.
    #[test]
    fn a_private_note_after_thousands_of_others_stays_private() {
        let text = "%%`secret%%`a` ".repeat(1500)
            + "`50 %% 7` and \\`20 %%not%% and ``a`%%b`` %% PRIVATE `%% done.";
        READ.set(0);
        let said = strip(&text);
        assert!(READ.get() < 9 << 20, "{}", READ.get());
        assert!(!said.contains("PRIVATE") && !said.contains("secret"));
        let end = &said[said.len() - 40..];
        assert!(
            end.ends_with("`50 %% 7` and \\`20 and ``a`%%b`` done."),
            "{end}"
        );
    }

    /// Part of a link or a tag in a private note makes nothing with the words
    /// that come after the note.
    #[test]
    fn half_a_link_in_a_note_leaves_the_next_note_private() {
        for half in ["[x](url \"", "<a b=\"", "[x](<", "\\"] {
            let text = format!("A %% {half} %% B `50 %% 7` C %% PRIVATE %% D\") E");
            let said = strip(&text);
            assert!(!said.contains("PRIVATE"), "{half}: {said}");
            assert!(said.contains("`50 %% 7`"), "{half}: {said}");
        }
    }

    /// Each of these could have its end further on.
    #[test]
    fn thousands_of_open_fences_do_not_stop_the_page() {
        let mut text = String::new();
        for ticks in 3..1500 {
            text += &format!("{}a\n", "`".repeat(ticks));
        }
        text += "%% secret %%";
        READ.set(0);
        assert_eq!(note_ranges(&text).len(), 1);
        assert!(READ.get() < 4 * text.len(), "{}", READ.get());
    }

    #[test]
    fn a_long_line_with_many_notes_is_counted_once() {
        let line = "é %%n%% ".repeat(1000);
        LETTERS.set(0);
        let spans = line_spans(std::slice::from_ref(&line));
        assert_eq!(spans[0].len(), 1000);
        assert_eq!(spans[0][999], (999 * 8 + 2, 999 * 8 + 7, MarkKind::Note));
        assert!(LETTERS.get() <= line.len(), "{}", LETTERS.get());
    }
}
