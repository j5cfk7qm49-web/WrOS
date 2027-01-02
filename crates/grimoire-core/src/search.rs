//! Finding and replacing text, in a scene or across the whole book, and
//! catching name drift: near-miss spellings of the names in the notebook.
//!
//! The find bar matches by [`Opts`] — whole words and exact case unless the
//! writer loosens either, because what the bar finds is what "replace all"
//! changes. [`matches`] on its own is "smart case": all-lowercase finds any
//! case, a capital in the query means exactly that. Matches never span
//! paragraphs, and positions are char indices so they line up with the editor.
//!
//! What a keyboard types finds what a printed page shows: a straight quote or
//! a curly one, `...` or `…`, `--` or `—`, and a letter with its accent as one
//! code or as two. What goes in for a match gets the signs that the draft has
//! in that place. See [`Reading`].

use std::collections::HashMap;
use std::iter::once;
use std::path::PathBuf;
use std::sync::Arc;

use unicode_normalization::char::is_combining_mark;
use unicode_normalization::{IsNormalized, UnicodeNormalization, is_nfc_quick};

use crate::clean::{self, At, Block, Side};
use crate::project::{Kind, Project};
use crate::typeset;

/// How the find bar matches. The default is the safe one for replacing:
/// whole words in their exact case, so replacing "ann" never touches
/// "planned" and replacing "the" never touches "The".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Opts {
    /// Only where the query stands as a word of its own.
    pub whole_words: bool,
    /// Capitals count: "Lantern" and "lantern" are different.
    pub match_case: bool,
}

impl Opts {
    /// Anywhere at all: inside longer words, and whatever the capitals.
    pub const LOOSE: Opts = Opts {
        whole_words: false,
        match_case: false,
    };
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            whole_words: true,
            match_case: true,
        }
    }
}

/// Char ranges of `query` in `line`, smart case, inside words too.
pub fn matches(line: &str, query: &str) -> Vec<(usize, usize)> {
    let opts = Opts {
        whole_words: false,
        match_case: query.chars().any(char::is_uppercase),
    };
    matches_with(line, query, opts)
}

/// Char ranges of `query` in `line`, the way `opts` says.
pub fn matches_with(line: &str, query: &str, opts: Opts) -> Vec<(usize, usize)> {
    Wanted::new(query, opts).hits(line, &mut Reading::default())
}

/// Find the writer's words in a scene row, in source coordinates.
pub(crate) fn matches_in(line: &str, at: At, query: &str, opts: Opts) -> Vec<(usize, usize)> {
    Wanted::new(query, opts).hits_in(line, at, &mut Reading::default())
}

/// A line, or the words looked for, the way a search compares them.
///
/// What a keyboard types counts as what a printed page shows: `'` is ’ and ‘,
/// `"` is “ and ”, `...` is … and `--` is —. A draft from a word processor is
/// full of those, and few keyboards have them. A letter and its accent are one
/// sign, whether the file keeps them together or apart.
#[derive(Default)]
pub(crate) struct Reading {
    pub(crate) signs: Vec<char>,
    /// Where in the line each sign begins, in chars, and the end of the line
    /// at the very end. [`INSIDE`] when it is only a part of what the line has
    /// there: nothing found can begin or end at it.
    at: Vec<usize>,
}

const INSIDE: usize = usize::MAX;

impl Reading {
    /// Without `capitals`, every letter reads as a small one.
    pub(crate) fn of(line: &str, capitals: bool) -> Reading {
        let mut r = Reading::default();
        r.read(line, capitals);
        r
    }

    /// Read another line, in the room the last one took.
    fn read(&mut self, line: &str, capitals: bool) {
        self.signs.clear();
        self.at.clear();
        let mut end = 0;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            let at = end;
            end += 1;
            let alone = !chars.peek().is_some_and(|next| leans(*next));
            if alone && (c < '\u{300}' || is_nfc_quick(once(c)) != IsNormalized::No) {
                self.sign(c, at, capitals);
                continue;
            }
            let mut letter = vec![c];
            while let Some(c) = chars.next_if(|next| leans(*next)) {
                letter.push(c);
                end += 1;
            }
            for (k, c) in letter.into_iter().nfc().enumerate() {
                self.sign(c, if k == 0 { at } else { INSIDE }, capitals);
            }
        }
        self.at.push(end);
    }

    fn sign(&mut self, c: char, at: usize, capitals: bool) {
        let mut put = |c: char, at: usize| {
            self.signs.push(c);
            self.at.push(at);
        };
        match c {
            '‘' | '’' | 'ʼ' => put('\'', at),
            '“' | '”' => put('"', at),
            '\u{a0}' | '\u{202f}' => put(' ', at),
            '…' => {
                put('.', at);
                put('.', INSIDE);
                put('.', INSIDE);
            }
            '—' => {
                put('-', at);
                put('-', INSIDE);
            }
            c if capitals => put(c, at),
            c if c.is_ascii() => put(c.to_ascii_lowercase(), at),
            c => {
                for (k, c) in c.to_lowercase().enumerate() {
                    put(c, if k == 0 { at } else { INSIDE });
                }
            }
        }
    }

    /// The first place from `from` on where `wanted` stands, as signs of this
    /// line.
    pub(crate) fn find(&self, wanted: &[char], from: usize) -> Option<usize> {
        let first = *wanted.first()?;
        let last = self.signs.len().checked_sub(wanted.len())?;
        (from..=last).find(|&i| self.signs[i] == first && self.stands_at(i, wanted))
    }

    /// Whether `wanted` stands at `i`, and not as a part of a letter or a sign.
    pub(crate) fn stands_at(&self, i: usize, wanted: &[char]) -> bool {
        let end = i + wanted.len();
        self.signs.get(i..end) == Some(wanted) && self.parts_at(i) && self.parts_at(end)
    }

    /// Whether the line can be cut at sign `i`: not in a letter, not in a sign,
    /// and not between hyphens. Two of them are a dash, three too.
    fn parts_at(&self, i: usize) -> bool {
        let hyphen = |i: usize| {
            self.signs.get(i) == Some(&'-') && self.at[i] != INSIDE && self.at[i + 1] != INSIDE
        };
        self.at[i] != INSIDE && !(i > 0 && hyphen(i - 1) && hyphen(i))
    }

    /// The same place in the line, in chars.
    pub(crate) fn place(&self, from: usize, to: usize) -> (usize, usize) {
        (self.at[from], self.at[to])
    }
}

/// A code that belongs to the letter before it: an accent, or the later parts
/// of a Korean syllable.
fn leans(c: char) -> bool {
    c >= '\u{300}' && (is_combining_mark(c) || ('\u{1160}'..='\u{11ff}').contains(&c))
}

/// The same words, whatever kind of quotes and accents they are kept with.
fn same(a: &str, b: &str) -> bool {
    Reading::of(a, true).signs == Reading::of(b, true).signs
}

pub(crate) fn is_word(c: char) -> bool {
    c.is_alphanumeric()
        || (is_combining_mark(c)
            && !matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}'))
}

/// Whether the sign at `i` belongs to a word. An underscore does between two
/// letters, "file_name". Around a word it says italics: "_Kaelan_".
fn in_word(signs: &[char], i: usize) -> bool {
    let letter = |i: usize| signs.get(i).is_some_and(|c| is_word(*c));
    letter(i) || (signs.get(i) == Some(&'_') && i > 0 && letter(i - 1) && letter(i + 1))
}

/// The endings an apostrophe hangs on a whole word: "he'd", "Kaelan's".
const ENDINGS: [&str; 6] = ["s", "d", "m", "ll", "re", "ve"];

/// Whether a word begins or ends at `i`.
///
/// An apostrophe ends a word like any other sign: "Kaelan" is one in
/// "Kaelan's", "he" in "he'd" and "homme" in "l'homme". But some words it holds
/// together: "Bob" in the place of "Don" must not make a "Bob't" of "Don't".
pub(crate) fn border(signs: &[char], i: usize) -> bool {
    if i == 0 || i >= signs.len() {
        return true;
    }
    let word = |i: usize| in_word(signs, i);
    let apostrophe = match (signs[i - 1], signs[i]) {
        _ if word(i - 1) && word(i) => return false,
        (_, '\'') if word(i - 1) => i,
        ('\'', _) if word(i) => i - 1,
        _ => return true,
    };
    // In Ukrainian and Belarusian it is as good as a letter: "об'єкт".
    let cyrillic = |i: usize| matches!(signs.get(i), Some('\u{400}'..='\u{52f}'));
    if apostrophe > 0 && cyrillic(apostrophe - 1) && cyrillic(apostrophe + 1) {
        return false;
    }
    let left = (0..apostrophe).rev().take_while(|i| word(*i));
    let left: String = left.map(|i| signs[i]).collect();
    let right = (apostrophe + 1..signs.len()).take_while(|i| word(*i));
    let right: String = right.map(|i| signs[i]).collect();
    // The left piece is read backwards.
    let (left, right) = (left.to_lowercase(), right.to_lowercase());
    match (left.as_str(), right.as_str()) {
        ("", _) | (_, "") => true,
        // don't, o'clock, O'Brien, y'all, ma'am, cap'n
        (_, "t") | ("o" | "y", _) | ("am", "am") | ("pac", "n") => false,
        // An ending is no word of its own.
        (_, right) => i == apostrophe || !ENDINGS.contains(&right),
    }
}

/// What is looked for, and how.
struct Wanted {
    signs: Vec<char>,
    opts: Opts,
}

impl Wanted {
    fn new(query: &str, opts: Opts) -> Wanted {
        Wanted {
            signs: Reading::of(query, opts.match_case).signs,
            opts,
        }
    }

    /// Whether a whole word is asked for, and `from` to `to` is only a part of
    /// one. At an end that is no letter it can't be: "Mr." needs no space.
    fn cuts_a_word(&self, signs: &[char], from: usize, to: usize) -> bool {
        self.opts.whole_words
            && ((is_word(signs[from]) && !border(signs, from))
                || (is_word(signs[to - 1]) && !border(signs, to)))
    }

    /// Where it is in `line`, in chars. `room` is there to be used again for
    /// the next line.
    fn hits(&self, line: &str, room: &mut Reading) -> Vec<(usize, usize)> {
        let mut out = self.hits_words(line, room);
        // A scene break is one sign, however it's drawn. Without that, "all the
        // `--`" would take in a piece of every `---` in the book.
        if !out.is_empty() && crate::prose::is_scene_break(line) {
            let from = line.chars().take_while(|c| c.is_whitespace()).count();
            let to = from + line.trim().chars().count();
            out.retain(|hit| *hit == (from, to));
        }
        out
    }

    fn hits_words(&self, line: &str, room: &mut Reading) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        if self.signs.is_empty() {
            return out;
        }
        room.read(line, self.opts.match_case);
        let mut from = 0;
        while let Some(i) = room.find(&self.signs, from) {
            let end = i + self.signs.len();
            if self.cuts_a_word(&room.signs, i, end) {
                from = i + 1;
            } else {
                out.push(room.place(i, end));
                from = end;
            }
        }
        out
    }

    fn hits_in(&self, line: &str, at: At, room: &mut Reading) -> Vec<(usize, usize)> {
        if !at.source && line.contains(['*', '_']) {
            let face = clean::Line::read(line, at);
            if !face.cells.iter().any(|cell| cell.look != clean::PLAIN) {
                return self.raw_hits_in(line, at, room);
            }
            let word = |cell: &clean::Cell| cell.kind == clean::Kind::Word;
            let mut shown = Vec::new();
            // The signs round a note or a link are out of sight, and part it
            // from the words beside it.
            for cells in face.cells.chunk_by(|a, b| word(a) && word(b)) {
                if word(&cells[0]) {
                    let visible: String = cells.iter().map(|cell| cell.c).collect();
                    let hits = self.hits_words(&visible, room);
                    shown.extend(hits.iter().map(|&(a, b)| (cells[a].from, cells[b - 1].to)));
                }
            }
            // Keep raw matches inside notes and links. A raw word boundary
            // between emphasized and ordinary letters is not a word boundary.
            let raw = self.raw_hits_in(line, at, room);
            shown.extend(raw.into_iter().filter(|&(a, b)| {
                let cells = &face.cells[face.between(a, b)];
                !cells.is_empty() && cells.iter().all(|c| c.kind != clean::Kind::Word)
            }));
            shown.sort_unstable();
            shown.dedup();
            return shown;
        }
        self.raw_hits_in(line, at, room)
    }

    fn raw_hits_in(&self, line: &str, at: At, room: &mut Reading) -> Vec<(usize, usize)> {
        let (block, sign) = at.kind(line);
        let (side, words) = Side::of(line);
        let front = side.sign().len();
        if matches!(block, Block::Number(_)) {
            let start = front + sign;
            let mut hits = self.hits_words(&line[start..], room);
            for (a, b) in &mut hits {
                *a += start;
                *b += start;
            }
            return hits;
        }
        let Some(digits) = clean::number_escape(words).filter(|_| !at.source) else {
            return self.hits(line, room);
        };
        // Include the escape when the match includes the literal dot.
        let escape = front + digits;
        let mut shown = line.to_string();
        shown.remove(escape);
        let mut hits = self.hits(&shown, room);
        for (a, b) in &mut hits {
            *a += usize::from(*a > escape);
            *b += usize::from(*b > escape);
        }
        hits
    }
}

/// Replace every match in `text` (paragraph by paragraph). Returns the new
/// text and how many were replaced.
pub fn replace_all(text: &str, query: &str, with: &str, opts: Opts) -> (String, usize) {
    let wanted = Wanted::new(query, opts);
    let mut room = Reading::default();
    in_each_line(text, query, with, |line| wanted.hits(line, &mut room))
}

/// Put `with` in the place of all that `hits` finds in each line.
fn in_each_line(
    text: &str,
    query: &str,
    with: &str,
    mut hits: impl FnMut(&str) -> Vec<(usize, usize)>,
) -> (String, usize) {
    let mut count = 0;
    let mut out = String::with_capacity(text.len());
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let hits = hits(line);
        if hits.is_empty() {
            out.push_str(line);
        } else {
            count += hits.len();
            out.push_str(&splice(line, &hits, query, with));
        }
    }
    (out, count)
}

fn splice(line: &str, hits: &[(usize, usize)], query: &str, with: &str) -> String {
    spliced(line, hits, query, with).0
}

/// The line with every one of `hits` replaced, and what went in for each.
pub(crate) fn spliced(
    line: &str,
    hits: &[(usize, usize)],
    query: &str,
    with: &str,
) -> (String, Vec<String>) {
    let chars: Vec<char> = line.chars().collect();
    // Only the kind of sign changes, ' to ’ say: then that's what is wanted.
    let as_typed = same(query, with);
    let mut out = String::with_capacity(line.len());
    let mut put = Vec::with_capacity(hits.len());
    let mut at = 0;
    for &(s, e) in hits {
        out.extend(&chars[at..s]);
        let from = out.len();
        if as_typed {
            out.push_str(with);
        } else {
            put_in(&mut out, &chars[s..e], &chars[e..], with);
        }
        put.push(out[from..].to_string());
        at = e;
    }
    out.extend(&chars[at..]);
    (out, put)
}

/// What goes in for one match, where [`replace_all`] would put it in.
pub fn replaced(line: &str, (start, end): (usize, usize), query: &str, with: &str) -> String {
    spliced(line, &[(start, end)], query, with).1.concat()
}

/// Write `with` behind `out`, in the place of `found`, with the signs that the
/// draft has there: a page of curly quotes gets no straight one only because a
/// keyboard has no other.
fn put_in(out: &mut String, found: &[char], after: &[char], with: &str) {
    let has = |signs: &[char]| found.iter().any(|c| signs.contains(c));
    let (curly, dots, dash) = (has(&['‘', '’', '“', '”']), has(&['…']), has(&['—']));
    let modifier = has(&['ʼ']);
    let spaces: Vec<char> = found.iter().copied().filter(|c| is_space(*c)).collect();
    let paired = spaces.len() == with.chars().filter(|c| *c == ' ').count();
    let mut spaces = spaces.into_iter();
    let len = with.chars().count();
    // A quote looks at the word after it, and that can be the line's. All that
    // counts is whether it's one of a few short ones, so no more is copied.
    let ahead = if curly && with.contains(['"', '\'']) {
        after.iter().take_while(|c| typeset::is_mark(**c)).count() + 16
    } else {
        0
    };
    let after = after.iter().take(ahead);
    let text: Vec<char> = with.chars().chain(after.copied()).collect();
    // Quotes around a name are no part of it, unless they were.
    let quotes = if modifier {
        let mut all = quotes_in(&text[..len]);
        if found.first() == Some(&'ʼ') {
            all.retain(|(open, _)| *open != 0);
        }
        all
    } else {
        Vec::new()
    };
    let mut quotes = quotes.into_iter().flat_map(|(a, b)| [a, b]).peekable();
    let mut i = 0;
    while i < len {
        let c = text[i];
        let run = if c == '-' {
            text[i..len].iter().take_while(|x| **x == c).count()
        } else {
            1
        };
        let (sign, took) = match c {
            '\'' if modifier && quotes.next_if_eq(&i).is_none() => ('ʼ', 1),
            '"' | '\'' if curly => (typeset::curly(c, out, &text[i + 1..]), 1),
            '.' if dots && text[i..len].starts_with(&['.'; 3]) => ('…', 3),
            '-' if dash && (run == 2 || run == 3) => ('—', run),
            // The end of a longer row is no dash of its own.
            '-' => {
                out.extend(&text[i..i + run]);
                i += run;
                continue;
            }
            ' ' if paired => (spaces.next().unwrap_or(' '), 1),
            c => (c, 1),
        };
        out.push(sign);
        i += took;
    }
}

/// The single quotes that stand around words, two by two: one right before a
/// word and the next right behind one. Any other is an apostrophe.
fn quotes_in(text: &[char]) -> Vec<(usize, usize)> {
    let mut all = Vec::new();
    let mut open = None;
    for i in (0..text.len()).filter(|i| text[*i] == '\'') {
        let visible = |c: &&char| !typeset::is_mark(**c) && !is_combining_mark(**c);
        let before = text[..i].iter().rev().find(visible);
        let after = text[i + 1..].iter().find(visible);
        if after.is_some_and(|c| c.is_alphanumeric()) {
            if !before.is_some_and(|c| c.is_alphanumeric()) {
                open = Some(i);
            }
        } else if before.is_some_and(|c| !is_space(*c))
            && let Some(from) = open.take()
        {
            all.push((from, i));
        }
    }
    all
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\u{a0}' | '\u{202f}')
}

/// One match somewhere in the book.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: PathBuf,
    /// "Act One › Chapter Three › The Lantern", or "Characters › Kaelen".
    pub place: String,
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub text: Arc<str>,
}

/// Where a node lives, by its containers' names.
pub fn place_of(p: &Project, parents: &[Option<usize>], idx: usize) -> String {
    let mut trail = vec![p.nodes[idx].title.clone()];
    let mut up = parents[idx];
    while let Some(pi) = up {
        if p.nodes[pi].kind == Kind::Container {
            trail.push(p.nodes[pi].title.clone());
        }
        up = parents[pi];
    }
    trail.reverse();
    trail.join(" › ")
}

/// Every match in the manuscript and notebook, in book order. The trash is
/// left out.
pub fn book(p: &Project, parents: &[Option<usize>], query: &str, opts: Opts) -> Vec<Hit> {
    let mut out = Vec::new();
    let wanted = Wanted::new(query, opts);
    if !query.is_empty() {
        let mut room = Reading::default();
        for &r in &p.roots {
            walk(p, parents, r, &wanted, &mut room, &mut out);
        }
    }
    out
}

fn walk(
    p: &Project,
    parents: &[Option<usize>],
    idx: usize,
    wanted: &Wanted,
    room: &mut Reading,
    out: &mut Vec<Hit>,
) {
    let n = &p.nodes[idx];
    if p.in_trash(idx) {
        return;
    }
    if n.kind == Kind::Scene {
        let mut place = None;
        let lines: Vec<_> = n.body.split('\n').collect();
        let places = clean::paragraphs(&lines);
        for (li, (line, at)) in lines.into_iter().zip(places).enumerate() {
            let mut shared = None;
            for (s, e) in wanted.hits_in(line, at, room) {
                out.push(Hit {
                    path: n.path.clone(),
                    place: place
                        .get_or_insert_with(|| place_of(p, parents, idx))
                        .clone(),
                    line: li,
                    start: s,
                    end: e,
                    text: shared.get_or_insert_with(|| Arc::<str>::from(line)).clone(),
                });
            }
        }
    }
    for &c in &n.children {
        walk(p, parents, c, wanted, room, out);
    }
}

// ── name drift ───────────────────────────────────────────────────────

/// A name the notebook knows: a note's title, and which section it's in.
#[derive(Debug, Clone, PartialEq)]
pub struct Name {
    pub name: String,
    pub section: String,
}

/// Names from the notebook: each note's title, and each capitalised word of a
/// multi-word title ("Ashen Reach" gives "Ashen Reach", "Ashen" and "Reach").
pub fn names(p: &Project, parents: &[Option<usize>]) -> Vec<Name> {
    let mut out: Vec<Name> = Vec::new();
    for (i, n) in p.nodes.iter().enumerate() {
        if n.kind != Kind::Scene || !n.area.is_notebook() || p.in_trash(i) {
            continue;
        }
        // The top-level folder the note sits in: Characters, Regions…
        let mut section = String::new();
        let mut up = parents[i];
        while let Some(pi) = up {
            if p.nodes[pi].kind == Kind::Container {
                section = p.nodes[pi].title.clone();
            }
            up = parents[pi];
        }
        let mut add = |name: &str| {
            if !out.iter().any(|x| x.name == name) {
                out.push(Name {
                    name: name.to_string(),
                    section: section.clone(),
                });
            }
        };
        add(n.title.trim());
        let words: Vec<&str> = n.title.split_whitespace().collect();
        if words.len() > 1 {
            for w in words {
                let w = name_in(w);
                if w.chars().next().is_some_and(char::is_uppercase) && w.chars().count() >= 4 {
                    add(w);
                }
            }
        }
    }
    out
}

/// A word of a title without what stands around it: commas, brackets, dots.
pub(crate) fn name_in(word: &str) -> &str {
    word.trim_matches(|c: char| !(is_word(c) || matches!(c, '\'' | '’')))
}

/// A spelling in the manuscript that is probably a slip for a notebook name.
#[derive(Debug, Clone, PartialEq)]
pub struct Drift {
    pub variant: String,
    pub name: Name,
    pub hits: Vec<Hit>,
}

/// Capitalised words in the manuscript that are one or two letters away from
/// a notebook name but aren't that name. `known` says whether a word is an
/// ordinary word (from the spellchecker's dictionary), so "Reach" and "Peach"
/// never get flagged against each other.
pub fn drift(
    p: &Project,
    parents: &[Option<usize>],
    names: &[Name],
    known: &dyn Fn(&str) -> bool,
) -> Vec<Drift> {
    // How each name reads, and the same without capitals.
    let single: Vec<(&Name, Vec<char>, Vec<char>)> = names
        .iter()
        .filter(|n| !n.name.contains(' ') && n.name.chars().count() >= 4)
        .map(|n| {
            let small = Reading::of(&n.name, false).signs;
            (n, Reading::of(&n.name, true).signs, small)
        })
        .collect();
    let slip = |word: &str, signs: &[char]| -> Option<&Name> {
        if signs.len() < 4 || single.iter().any(|(_, name, _)| name == signs) || known(word) {
            return None;
        }
        let small = Reading::of(word, false).signs;
        single
            .iter()
            .filter(|(_, _, name)| close(name, &small))
            .min_by_key(|(_, _, name)| edits(name, &small))
            .map(|(name, _, _)| *name)
    };
    let mut out: Vec<Drift> = Vec::new();
    // Each word of the book is looked at once: where its slip is in `out`.
    let mut seen: HashMap<String, Option<usize>> = HashMap::new();
    // The same slip can be written in more than one way.
    let mut slips: HashMap<Vec<char>, usize> = HashMap::new();
    for (i, n) in p.nodes.iter().enumerate() {
        if n.kind != Kind::Scene || !n.in_manuscript || p.in_trash(i) {
            continue;
        }
        let place = place_of(p, parents, i);
        for (li, line) in n.body.split('\n').enumerate() {
            let mut shared = None;
            for (s, e, word) in capitalised_words(line) {
                let at = match seen.get(&word) {
                    Some(at) => *at,
                    None => {
                        let signs = Reading::of(&word, true).signs;
                        let at = slip(&word, &signs).map(|name| {
                            *slips.entry(signs).or_insert_with(|| {
                                out.push(Drift {
                                    variant: word.clone(),
                                    name: name.clone(),
                                    hits: Vec::new(),
                                });
                                out.len() - 1
                            })
                        });
                        seen.insert(word, at);
                        at
                    }
                };
                let Some(at) = at else { continue };
                out[at].hits.push(Hit {
                    path: n.path.clone(),
                    place: place.clone(),
                    line: li,
                    start: s,
                    end: e,
                    text: shared.get_or_insert_with(|| Arc::<str>::from(line)).clone(),
                });
            }
        }
    }
    out
}

/// Close enough to be a slip: one edit for short names, two for long ones,
/// and never just a difference in case.
fn close(name: &[char], word: &[char]) -> bool {
    let len = name.len().max(word.len());
    let most = if len >= 7 { 2 } else { 1 };
    name.len().abs_diff(word.len()) <= most && (1..=most).contains(&edits(name, word))
}

/// Capitalised words with their char ranges; what an apostrophe hangs on a name
/// is left off ("Kaelan's" and "Kaelan'd" → "Kaelan").
fn capitalised_words(line: &str) -> Vec<(usize, usize, String)> {
    let chars: Vec<char> = line.chars().collect();
    let apostrophe = |c| matches!(c, '\'' | '’' | '‘' | 'ʼ');
    let letter = |i: usize| {
        chars
            .get(i)
            .is_some_and(|&c| !apostrophe(c) && (c.is_alphabetic() || is_combining_mark(c)))
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !letter(i) {
            i += 1;
            continue;
        }
        let start = i;
        let mut end = None;
        loop {
            while letter(i) {
                i += 1;
            }
            if !(chars.get(i).copied().is_some_and(apostrophe) && letter(i + 1)) {
                break;
            }
            let piece = (i + 1..).take_while(|k| letter(*k)).map(|k| chars[k]);
            let piece: String = piece.collect();
            // Only what nothing but endings come after is one.
            end = ENDINGS
                .contains(&piece.to_lowercase().as_str())
                .then(|| end.unwrap_or(i));
            i += 1;
        }
        let end = end.unwrap_or(i);
        if chars[start].is_uppercase() {
            out.push((start, end, chars[start..end].iter().collect()));
        }
    }
    out
}

/// Damerau–Levenshtein distance (adjacent swaps count as one edit).
pub fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    edits(&a, &b)
}

fn edits(a: &[char], b: &[char]) -> usize {
    let (n, m) = (a.len(), b.len());
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[n][m]
}

/// Replace a whole word, exactly as spelled, keeping a possessive intact.
pub fn replace_word(text: &str, from: &str, to: &str) -> (String, usize) {
    in_each_line(text, from, to, |line| exact_name_matches(line, from))
}

pub(crate) fn exact_name_matches(line: &str, name: &str) -> Vec<(usize, usize)> {
    let slip = Reading::of(name, true).signs;
    capitalised_words(line)
        .into_iter()
        .filter(|(_, _, word)| Reading::of(word, true).signs == slip)
        .map(|(start, end, _)| (start, end))
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn r5_name_replacement_keeps_the_modifier_apostrophe_ending() {
        for mark in ['\'', '’', '‘', 'ʼ'] {
            let text = format!("Kaelan{mark}s coat beside Kaelan{mark}ron.");
            assert_eq!(
                super::replace_word(&text, "Kaelan", "Kaelen"),
                (format!("Kaelen{mark}s coat beside Kaelan{mark}ron."), 1)
            );
        }
    }
    use super::*;
    use crate::dice::{Dice, many};
    use std::fs;

    #[test]
    fn lowercase_finds_any_case_and_a_capital_means_exactly() {
        assert_eq!(
            matches("The lantern, the Lantern", "lantern"),
            vec![(4, 11), (17, 24)]
        );
        assert_eq!(
            matches("The lantern, the Lantern", "Lantern"),
            vec![(17, 24)]
        );
        assert_eq!(matches("aaa", "aa"), vec![(0, 2)], "matches don't overlap");
        assert!(matches("anything", "").is_empty());
    }

    #[test]
    fn positions_are_chars_not_bytes() {
        // Curly quotes and an em dash are multi-byte.
        let line = "“Kaelen”—the lantern";
        assert_eq!(matches(line, "lantern"), vec![(13, 20)]);
        assert_eq!(line.chars().skip(13).take(7).collect::<String>(), "lantern");
    }

    #[test]
    fn replacing_counts_and_keeps_paragraphs() {
        let loose = Opts {
            whole_words: false,
            match_case: false,
        };
        let (out, n) = replace_all(
            "a lantern\nno match\nLantern lantern",
            "lantern",
            "lamp",
            loose,
        );
        assert_eq!(out, "a lamp\nno match\nlamp lamp");
        assert_eq!(n, 3);
    }

    #[test]
    fn replacing_by_default_touches_only_whole_words_in_their_case() {
        let text = "Ann planned it. ann's too. The ANN banner. Ann's coat.";
        let (out, n) = replace_all(text, "Ann", "Mara", Opts::default());
        assert_eq!(
            out,
            "Mara planned it. ann's too. The ANN banner. Mara's coat."
        );
        assert_eq!(n, 2);
        let (out, _) = replace_all("the theme. The end.", "the", "a", Opts::default());
        assert_eq!(
            out, "a theme. The end.",
            "neither inside a word nor a capital"
        );
        // Loosened on purpose, it does what it says.
        let inside = Opts {
            whole_words: false,
            ..Opts::default()
        };
        assert_eq!(replace_all("planned", "ann", "X", inside).0, "plXed");
        let any_case = Opts {
            match_case: false,
            ..Opts::default()
        };
        assert_eq!(replace_all("The end", "the", "a", any_case).0, "a end");
        // Punctuation at the query's edge needs no boundary.
        assert_eq!(
            matches_with("Mr.Holt", "Mr.", Opts::default()),
            vec![(0, 3)]
        );
    }

    #[test]
    fn swaps_and_slips_are_close_but_different_names_are_not() {
        let read = |word: &str| Reading::of(word, false).signs;
        let close = |name: &str, word: &str| close(&read(name), &read(word));
        assert!(close("Kaelen", "Kaelan"));
        assert!(close("Kaelen", "Kealen"), "a swap is one edit");
        assert!(!close("Kaelen", "Kaelen"));
        assert!(!close("Wren", "Oren's"), "short names allow one edit only");
        assert!(close("Vael'thar", "Vaelthar"));
        assert!(!close("Kaelen", "Darren"));
    }

    fn book_with(tag: &str, scene: &str, note_title: &str) -> (PathBuf, Project) {
        let d = std::env::temp_dir().join(format!("grimoire-search-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("manuscript/01-Act-One/01-Chapter-One")).unwrap();
        fs::create_dir_all(d.join("notes/01-Characters")).unwrap();
        fs::write(
            d.join("manuscript/01-Act-One/01-Chapter-One/01-Ashfall.md"),
            scene,
        )
        .unwrap();
        fs::write(
            d.join(format!(
                "notes/01-Characters/01-{}.md",
                note_title.replace(' ', "-")
            )),
            format!("---\ntitle: {note_title}\n---\n\nFerryman's son.\n"),
        )
        .unwrap();
        let p = Project::load(&d).unwrap();
        (d, p)
    }

    #[test]
    fn drift_finds_a_misspelt_name_and_where_it_is() {
        let (d, p) = book_with(
            "drift",
            "Kaelen lifted it.\nThen Kaelan's hand shook. Kaelan ran.\nDarren watched.",
            "Kaelen",
        );
        let parents = p.parents();
        let names = names(&p, &parents);
        let found = drift(&p, &parents, &names, &|_| false);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].variant, "Kaelan");
        assert_eq!(found[0].name.name, "Kaelen");
        assert_eq!(found[0].name.section, "Characters");
        assert_eq!(found[0].hits.len(), 2);
        assert_eq!(found[0].hits[0].place, "Act One › Chapter One › Ashfall");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_name_with_an_ending_in_its_middle_is_looked_at_whole() {
        let (d, p) = book_with("middle", "O're'lly ran. Rei'll'an's hat.", "Reillan");
        let words: Vec<_> = (capitalised_words("O'Re'lly ran. O'Reilly's. Kaelan'd've."))
            .into_iter()
            .map(|(_, _, word)| word)
            .collect();
        assert_eq!(words, ["O'Re'lly", "O'Reilly", "Kaelan"]);
        let parents = p.parents();
        let found = drift(&p, &parents, &names(&p, &parents), &|_| false);
        let found: Vec<_> = found.iter().map(|d| d.variant.as_str()).collect();
        assert_eq!(found, ["Rei'll'an"]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn ordinary_words_are_never_drift() {
        let (d, p) = book_with("ordinary", "The Peach tree.", "Ashen Reach");
        let parents = p.parents();
        let names = names(&p, &parents);
        assert!(names.iter().any(|n| n.name == "Reach"));
        let known = |w: &str| w == "Peach";
        assert!(drift(&p, &parents, &names, &known).is_empty());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn r8_a_known_word_is_no_drift_however_its_accent_is_written() {
        let (d, p) = book_with("accent", "Chloe\u{308} came. Chlo\u{eb} left.", "Chloe");
        let parents = p.parents();
        let names = names(&p, &parents);
        let found = drift(&p, &parents, &names, &|w| w == "Chlo\u{eb}");
        let hits: Vec<usize> = found.iter().map(|d| d.hits.len()).collect();
        assert_eq!(hits, [1]);
        // When neither is known, they are one slip.
        let found = drift(&p, &parents, &names, &|_| false);
        let hits: Vec<usize> = found.iter().map(|d| d.hits.len()).collect();
        assert_eq!(hits, [2]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn r13_long_quoted_replacement() {
        crate::dice::ends_within(15, || {
            let words = "'a' ".repeat(200_000);
            assert!(replaced("Dʼawn", (0, 5), "D'awn", &words) == words);
        });
    }

    #[test]
    fn r15_quotes_around_decomposed_names() {
        for first in ["É", "E\u{301}", "E\u{301}\u{323}"] {
            assert_eq!(
                replaced("“Dʼawn”", (0, 7), "D'awn", &format!("'{first}'usk'")),
                format!("‘{first}ʼusk’")
            );
        }
    }

    #[test]
    fn r13_quotes_around_formatted_names() {
        for mark in ["*", "**", "_"] {
            let with = format!("'{mark}D'usk{mark}'");
            let want = format!("‘{mark}Dʼusk{mark}’");
            assert_eq!(replaced("“Dʼawn”", (0, 7), "D'awn", &with), want);
        }
    }

    #[test]
    fn quotes_around_a_name_with_a_modifier_apostrophe_stay_quotes() {
        let put = |line: &str, with| replaced(line, (0, line.chars().count()), line, with);
        assert_eq!(put("“Dʼawn”", "'D'usk'"), "‘Dʼusk’");
        assert_eq!(put("Dʼawn", "'D'usk'"), "'Dʼusk'");
        // These two are the name's own.
        assert_eq!(put("ʼAliʼ", "'Oli'"), "ʼOliʼ");
        assert_eq!(put("Dʼawnʼ", "D'usk'"), "Dʼuskʼ");
        // Words in quotes further on are in quotes, too.
        let said = "D'usk said 'hello' to 'O'Neil'.";
        assert_eq!(put("Dʼawn", said), "Dʼusk said 'hello' to 'OʼNeil'.");
        assert_eq!(put("“Dʼawn”", said), "Dʼusk said ‘hello’ to ‘OʼNeil’.");
        assert_eq!(put("ʼAliʼ", "'Oli' said 'hi'"), "ʼOliʼ said 'hi'");
        // One alone is no quotation.
        assert_eq!(put("Dʼawn", "the dogs' D'usk"), "the dogsʼ Dʼusk");
    }

    #[test]
    fn r7c_keep_modifier_apostrophes() {
        assert_eq!(replace_word("Dʼawn", "Dʼawn", "D'usk"), ("Dʼusk".into(), 1));
        assert_eq!(replaced("Dʼawn", (0, 5), "Dʼawn", "D'usk"), "Dʼusk");
    }

    #[test]
    fn fixing_a_name_keeps_possessives_and_leaves_other_words() {
        let (out, n) = replace_word("Kaelan's hand. Kaelan ran. Kaelanish.", "Kaelan", "Kaelen");
        assert_eq!(out, "Kaelen's hand. Kaelen ran. Kaelanish.");
        assert_eq!(n, 2);
    }

    #[test]
    fn book_search_skips_the_trash_and_names_the_place() {
        let (d, p) = book_with("book", "the lantern\nand another lantern", "Kaelen");
        let parents = p.parents();
        let hits = book(&p, &parents, "lantern", Opts::default());
        assert_eq!(hits.len(), 2);
        assert_eq!((hits[1].line, hits[1].start), (1, 12));
        assert_eq!(hits[0].place, "Act One › Chapter One › Ashfall");
        fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn dense_hits_share_line() {
        let dir =
            std::env::temp_dir().join(format!("grimoire-search-dense-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let scene = dir.join("manuscript/01-Chapter/01-Scene.md");
        let note = dir.join("notes/Characters/Kaelen.md");
        fs::create_dir_all(scene.parent().unwrap()).unwrap();
        fs::create_dir_all(note.parent().unwrap()).unwrap();

        // Scaled Unicode paragraph with repeated whole-word matches and name drift.
        let chunk = "“café” a Kaelan ";
        let repeat = 200;
        let paragraph = chunk.repeat(repeat);
        fs::write(&scene, &paragraph).unwrap();
        fs::write(
            &note,
            "A notebook entry.
",
        )
        .unwrap();

        let proj = Project::load(&dir).unwrap();
        let parents = proj.parents();
        let hits = book(&proj, &parents, "a", Opts::default());
        assert_eq!(hits.len(), repeat);
        let chunk_chars = chunk.chars().count();
        assert_eq!((hits[0].start, hits[0].end), (7, 8));
        assert_eq!(
            (hits[repeat - 1].start, hits[repeat - 1].end),
            (
                (repeat - 1) * chunk_chars + 7,
                (repeat - 1) * chunk_chars + 8
            )
        );
        assert_eq!(
            hits[0].text.as_ptr(),
            hits[repeat - 1].text.as_ptr(),
            "dense book hits in one paragraph must share one line allocation"
        );

        let ns = names(&proj, &parents);
        let drifts = drift(&proj, &parents, &ns, &|_| false);
        let kaelan = drifts.iter().find(|d| d.variant == "Kaelan").unwrap();
        assert_eq!(kaelan.hits.len(), repeat);
        assert_eq!(
            kaelan.hits[0].text.as_ptr(),
            kaelan.hits[repeat - 1].text.as_ptr(),
            "dense drift hits in one paragraph must share one line allocation"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    /// The page hides the signs round a comment, but a word beside it is still
    /// a word of its own, in bold as in plain letters.
    #[test]
    fn a_word_beside_a_comment_is_found_in_italics_too() {
        for words in [
            "%%later%%rain",
            "rain%%later%%",
            "%%one%%rain%%two%%",
            "%%later%% rain",
        ] {
            for mark in ["", "*", "**", "***"] {
                let line = format!("{mark}{words}{mark}");
                let at = line.find("rain").unwrap();
                let found = matches_in(&line, At::default(), "rain", Opts::default());
                assert_eq!(found, [(at, at + 4)], "{line}");
            }
        }
        // Half a word in italics is still no word.
        assert!(matches_in("un*rain*ed", At::default(), "rain", Opts::default()).is_empty());
    }

    #[test]
    fn what_a_keyboard_types_finds_what_a_printed_page_shows() {
        // (in the draft, typed, where it is)
        let table = [
            ("I don’t know", "don't", (2, 7)),
            ("I don‘t know", "don't", (2, 7)),
            ("I don't know", "don’t", (2, 7)),
            ("“Stop,” she said", "\"Stop,\"", (0, 7)),
            ("\"Stop,\" she said", "“Stop,”", (0, 7)),
            ("‘Stop,’ she said", "'Stop,'", (0, 7)),
            ("and then… nothing", "then...", (4, 9)),
            ("and then... nothing", "then…", (4, 11)),
            ("no—never", "no--never", (0, 8)),
            ("Mr.\u{a0}Finch waits", "Mr. Finch", (0, 9)),
        ];
        for (line, typed, at) in table {
            assert_eq!(matches(line, typed), vec![at], "{typed} in {line}");
            for opts in [Opts::default(), Opts::LOOSE] {
                let found = matches_with(line, typed, opts);
                assert_eq!(found, vec![at], "{typed} in {line}, {opts:?}");
            }
        }
        // One sign on the page is never found by a piece of it.
        for (line, typed) in [("then…", "."), ("then…", ".."), ("no—never", "-")] {
            assert!(matches(line, typed).is_empty(), "{typed} in {line}");
        }
        assert_eq!(matches("then….", "."), vec![(5, 6)]);
    }

    #[test]
    fn a_letter_and_its_accent_are_one_letter_however_they_are_kept() {
        // é as one code, and as an e with the accent behind it, the way a
        // Mac and some web pages spell it.
        let (one, two) = ("the café is shut", "the cafe\u{301} is shut");
        for opts in [Opts::default(), Opts::LOOSE] {
            for typed in ["café", "cafe\u{301}"] {
                assert_eq!(matches_with(one, typed, opts), vec![(4, 8)]);
                assert_eq!(matches_with(two, typed, opts), vec![(4, 9)]);
            }
            // Half a letter is never a match: putting other words in its
            // place would leave a loose accent behind.
            assert!(matches_with(two, "cafe", opts).is_empty(), "{opts:?}");
            assert_eq!(
                replace_all(two, "cafe", "inn", opts),
                (two.to_string(), 0),
                "{opts:?}"
            );
            assert_eq!(
                replace_all(two, "café", "inn", opts),
                ("the inn is shut".to_string(), 1)
            );
        }
        // Capitals still count, or don't, on a letter with an accent.
        let line = "E\u{301}mile and émile";
        assert_eq!(matches_with(line, "émile", Opts::default()), vec![(11, 16)]);
        assert_eq!(
            matches_with(line, "émile", Opts::LOOSE),
            vec![(0, 6), (11, 16)]
        );
        // Vietnamese, Japanese and Korean, taken apart.
        for (whole, apart) in [
            ("Nguyễn", "Nguye\u{302}\u{303}n"),
            ("がっこう", "か\u{3099}っこう"),
            ("한글", "\u{1112}\u{1161}\u{11ab}\u{1100}\u{1173}\u{11af}"),
            ("সম\u{9df}", "সম\u{9af}\u{9bc}"),
        ] {
            let len = apart.chars().count();
            assert_eq!(matches(apart, whole), vec![(0, len)], "{whole}");
            assert_eq!(matches(whole, apart).len(), 1, "{whole}");
        }
    }

    #[test]
    fn a_name_is_not_a_word_of_its_own_inside_a_contraction() {
        // (in the draft, whole word, is it one)
        let table = [
            ("Don’t go", "Don", false),
            ("Don't go", "Don", false),
            ("Don’s coat", "Don", true),
            ("Don'd gone", "Don", true),
            ("the Dons’ house", "Dons", true),
            ("I can’t", "can", false),
            ("Yes, ma’am", "ma", false),
            ("Yes, ma’am", "am", false),
            ("six o’clock", "clock", false),
            ("y’all", "all", false),
            ("he’d go", "he", true),
            ("we’re off", "we", true),
            ("we’re off", "re", false),
            ("l’homme", "homme", true),
            ("d’Artagnan", "Artagnan", true),
            ("Ayşe’nin evi", "Ayşe", true),
            ("5'10 tall", "5", true),
            ("’twas", "twas", true),
            ("runnin’ on", "runnin", true),
            // Italics are no part of the word.
            ("so _Don_ ran", "Don", true),
            ("_Don_’s coat", "Don", true),
            ("_Don’t_ go", "Don", false),
            ("the don_file", "don", false),
            ("Цей об’єкт", "об", false),
            ("Цей об'єкт", "єкт", false),
            ("Цей об’єкт", "об'єкт", true),
        ];
        for (line, word, is) in table {
            let found = matches_with(line, word, Opts::default());
            assert_eq!(!found.is_empty(), is, "{word} in {line}");
            // Inside longer words it is still found when that is asked for.
            assert!(!matches_with(line, word, Opts::LOOSE).is_empty());
        }
        assert_eq!(
            replace_all("Don’t. Don’s coat. Don!", "Don", "Bob", Opts::default()),
            ("Don’t. Bob’s coat. Bob!".to_string(), 2)
        );
    }

    #[test]
    fn a_replacement_keeps_the_kind_of_quotes_the_draft_has() {
        // (in the draft, find, put in, what the draft says then)
        let table = [
            ("I don’t know", "don't", "won't", "I won’t know"),
            ("I don't know", "don't", "won't", "I won't know"),
            ("I do not know", "do not", "don't", "I don't know"),
            (
                "“Stop,” she said",
                "\"Stop,\"",
                "\"Don't,\"",
                "“Don’t,” she said",
            ),
            ("He said “no”.", "\"no\"", "\"yes\"", "He said “yes”."),
            (
                "a “*real*” one",
                "\"*real*\"",
                "\"*true*\"",
                "a “*true*” one",
            ),
            ("O’Brien’s coat", "O'Brien", "O'Hara", "O’Hara’s coat"),
            ("so… then", "so...", "well...", "well… then"),
            ("no—never", "no--", "yes--", "yes—never"),
            // Only the kind of sign changes: that's what was asked for.
            ("It’s his", "’", "'", "It's his"),
            ("It's his", "'", "’", "It’s his"),
            ("so… then", "…", "...", "so... then"),
            ("so... then", "...", "…", "so… then"),
            ("no--never", "--", "—", "no—never"),
            // From double quotes to single ones, each facing its own way.
            ("“No,” he said. “No.”", "\"", "'", "‘No,’ he said. ‘No.’"),
        ];
        for (line, find, with, want) in table {
            let (out, n) = replace_all(line, find, with, Opts::default());
            assert_eq!(out, want, "{find} with {with} in {line}");
            assert!(n > 0);
        }
    }

    #[test]
    fn a_scene_break_is_never_changed_by_a_piece_of_it() {
        // A tidy-up over the whole book: the typed dashes made long ones, the
        // stars of italics taken out, double spaces made single.
        let text = "One--two.\n\n---\n\nThree---*four*.\n\n***\n\nFive.\n\n*  *  *\n\nSix.";
        let breaks = |text: &str| {
            text.split('\n')
                .filter(|l| crate::prose::is_scene_break(l))
                .count()
        };
        for (find, with) in [("--", "—"), ("-", "–"), ("*", ""), ("**", ""), ("  ", " ")] {
            for opts in [Opts::default(), Opts::LOOSE] {
                let (out, _) = replace_all(text, find, with, opts);
                assert_eq!(breaks(&out), 3, "{find} with {with}: {out}");
            }
        }
        assert_eq!(
            replace_all(text, "--", "—", Opts::default()).0,
            text.replace("One--two", "One—two")
        );
        // As a whole it can be changed.
        let (out, n) = replace_all(" ---\nword --- word", "---", "***", Opts::default());
        assert_eq!((out.as_str(), n), (" ***\nword *** word", 2));
        // Hyphens in a row are one dash, long dashes in a row are two.
        assert!(matches("no---never", "--").is_empty());
        assert!(matches("no--never", "-").is_empty());
        assert_eq!(matches("Mr. —— of", "--"), vec![(4, 5), (5, 6)]);
        assert_eq!(matches("Mr. —— of", "—"), vec![(4, 5), (5, 6)]);
    }

    #[test]
    fn a_no_break_space_stays_where_a_draft_has_one() {
        for (line, find, with, want) in [
            ("Mr.\u{a0}Finch", "Mr. Finch", "Mr. Vance", "Mr.\u{a0}Vance"),
            ("Oui\u{202f}! dit", "Oui !", "Non !", "Non\u{202f}! dit"),
            ("Mr. Finch", "Mr. Finch", "Mr. Vance", "Mr. Vance"),
            ("Mr.\u{a0}Finch", "Mr. Finch", "Finch", "Finch"),
        ] {
            assert_eq!(replace_all(line, find, with, Opts::default()).0, want);
        }
    }

    #[test]
    fn a_curly_apostrophe_is_no_slip_in_a_name() {
        let said = "O’Brien left. Then O’Brian’s boat. O'Brian'd gone. O'Brien'll come.";
        let (d, p) = book_with("brien", said, "O'Brien");
        let parents = p.parents();
        let names = names(&p, &parents);
        let slips = drift(&p, &parents, &names, &|_| false);
        assert_eq!(slips.len(), 1, "{slips:?}");
        assert_eq!(slips[0].name.name, "O'Brien");
        let at: Vec<_> = slips[0].hits.iter().map(|h| (h.start, h.end)).collect();
        assert_eq!(at, vec![(19, 26), (35, 42)]);
        let (out, n) = replace_word(said, &slips[0].variant, "O'Brien");
        assert_eq!(n, 2);
        assert_eq!(
            out,
            "O’Brien left. Then O’Brien’s boat. O'Brien'd gone. O'Brien'll come."
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn an_accent_that_stands_apart_is_no_slip_in_a_name() {
        let said = "Chloë came. Chloe\u{308} left. Chloi\u{308} sat.";
        let (d, p) = book_with("chloe", said, "Chloe\u{308} Vance");
        let parents = p.parents();
        let names = names(&p, &parents);
        let slips = drift(&p, &parents, &names, &|_| false);
        assert_eq!(slips.len(), 1, "{slips:?}");
        assert_eq!(slips[0].variant, "Chloi\u{308}");
        let (out, n) = replace_word(said, &slips[0].variant, &slips[0].name.name);
        assert_eq!(n, 1);
        assert_eq!(out, said.replace("Chloi", "Chloe"));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_long_row_of_hyphens_goes_in_whole() {
        for (with, want) in [
            ("----", "a----b"),
            ("-- and -----", "a— and -----b"),
            ("-, --, ---", "a-, —, —b"),
        ] {
            assert_eq!(replace_all("a—b", "--", with, Opts::LOOSE).0, want);
        }
    }

    #[test]
    fn very_many_replacements_in_one_paragraph_are_quick() {
        crate::dice::ends_within(15, || {
            let all = [("a ", "a", "b", "b "), ("‘a’ ", "'a'", "'b'", "‘b’ ")];
            for (line, find, with, want) in all {
                let line = line.repeat(50_000);
                let (out, n) = replace_all(&line, find, with, Opts::LOOSE);
                assert_eq!(n, 50_000);
                assert!(out == want.repeat(50_000), "{find}");
            }
        });
        // A quote still looks at the words after it: the apostrophe of a word
        // cut short is no opening quote.
        for (line, want) in [
            ("“the” twas dark", "’twas dark"),
            ("“the” *twas dark", "’*twas dark"),
            ("“the” was dark", "‘was dark"),
        ] {
            assert_eq!(replace_all(line, "\"the\" ", "'", Opts::LOOSE).0, want);
        }
    }

    /// How a text reads, said a second time and simply.
    fn plain(text: &str, capitals: bool) -> String {
        let text: String = text.nfc().collect();
        let text = text
            .replace(['‘', '’', 'ʼ'], "'")
            .replace(['“', '”'], "\"")
            .replace('…', "...")
            .replace('—', "--")
            .replace(['\u{a0}', '\u{202f}'], " ");
        if capitals {
            return text;
        }
        text.chars().flat_map(char::to_lowercase).collect()
    }

    /// What a search finds, by trying every piece of the line.
    fn slowly(line: &str, query: &str, opts: Opts) -> Vec<(usize, usize)> {
        let c: Vec<char> = line.chars().collect();
        let read = |a: usize, b: usize| {
            let piece: String = c[a..b].iter().collect();
            plain(&piece, opts.match_case)
        };
        let want = plain(query, opts.match_case);
        let whole: Vec<char> = read(0, c.len()).chars().collect();
        let cut =
            |i: usize| i == 0 || i == c.len() || !(leans(c[i]) || (c[i - 1] == '-' && c[i] == '-'));
        let word = |i: usize| border(&whole, read(0, i).chars().count());
        let edge = |c: Option<char>| opts.whole_words && c.is_some_and(is_word);
        let mut out = Vec::new();
        let mut from = 0;
        while from < c.len() {
            let to = (from + 1..=c.len()).find(|&to| {
                cut(from)
                    && cut(to)
                    && read(from, to) == want
                    && (!edge(want.chars().next()) || word(from))
                    && (!edge(want.chars().last()) || word(to))
            });
            match to {
                Some(to) => {
                    out.push((from, to));
                    from = to;
                }
                None => from += 1,
            }
        }
        if crate::prose::is_scene_break(line) {
            out.retain(|(a, b)| {
                let piece: String = c[*a..*b].iter().collect();
                piece == line.trim()
            });
        }
        out
    }

    const PIECES: [&str; 48] = [
        "a",
        "b",
        "s",
        "t",
        "d",
        "o",
        "A",
        "O",
        "am",
        "ma",
        "re",
        "é",
        "e\u{301}",
        "É",
        "E\u{301}",
        "ñ",
        "n\u{303}",
        "x\u{302}",
        "o\u{323}\u{302}",
        "が",
        "か\u{3099}",
        "한",
        "\u{1112}\u{1161}\u{11ab}",
        "\u{9df}",
        "\u{9af}\u{9bc}",
        "İ",
        "ß",
        "5",
        "_",
        "'",
        "'",
        "’",
        "’",
        "‘",
        "\"",
        "“",
        "”",
        "…",
        ".",
        "...",
        "—",
        "-",
        "--",
        " ",
        " ",
        "\u{a0}",
        "*",
        "***",
    ];

    fn some(d: &mut Dice, most: usize) -> String {
        (0..=d.below(most)).map(|_| *d.pick(&PIECES)).collect()
    }

    #[test]
    fn a_search_finds_what_is_there_and_a_replacement_changes_nothing_else() {
        many(40, |seed, d| {
            for step in 0..500 {
                let line = some(d, 12);
                let chars: Vec<char> = line.chars().collect();
                let query = if d.often(40) {
                    some(d, 2)
                } else {
                    // A piece of the line, the way somebody else types it.
                    let a = d.below(chars.len());
                    let b = a + 1 + d.below((chars.len() - a).min(5));
                    let piece: String = chars[a..b].iter().collect();
                    match d.below(3) {
                        0 => piece,
                        1 => plain(&piece, true),
                        _ => piece.nfd().collect(),
                    }
                };
                let with = if d.often(10) {
                    String::new()
                } else {
                    some(d, 3)
                };
                let when = format!("{seed}/{step}: {query:?} with {with:?} in {line:?}");
                let read: String = Reading::of(&line, true).signs.into_iter().collect();
                assert_eq!(read, plain(&line, true), "{when}");
                for (whole_words, match_case) in
                    [(true, true), (true, false), (false, true), (false, false)]
                {
                    let opts = Opts {
                        whole_words,
                        match_case,
                    };
                    let hits = matches_with(&line, &query, opts);
                    assert_eq!(hits, slowly(&line, &query, opts), "{when} {opts:?}");
                    let (all, n) = replace_all(&line, &query, &with, opts);
                    assert_eq!(n, hits.len(), "{when} {opts:?}");
                    // One after the other comes to the same.
                    let mut one = line.clone();
                    let mut moved = 0isize;
                    for (s, e) in hits {
                        let at = |i: usize| i.checked_add_signed(moved).unwrap();
                        let (s, e) = (at(s), at(e));
                        let put = replaced(&one, (s, e), &query, &with);
                        let one_dash = |text: &str| plain(text, true).replace("---", "--");
                        assert_eq!(one_dash(&put), one_dash(&with), "{when} {opts:?}");
                        let c: Vec<char> = one.chars().collect();
                        one = c[..s]
                            .iter()
                            .chain(&put.chars().collect::<Vec<_>>())
                            .collect();
                        one.extend(&c[e..]);
                        moved += put.chars().count() as isize - (e - s) as isize;
                    }
                    assert_eq!(all, one, "{when} {opts:?}");
                }
            }
        });
    }
}

#[cfg(test)]
mod r2_tests {
    use super::*;

    #[test]
    fn r2_a_long_replacement_takes_one_pass() {
        crate::dice::ends_within(15, || {
            let word = "a".repeat(150_000);
            assert_eq!(replace_all("x", "x", &word, Opts::LOOSE), (word, 1));
        });
    }
}
