//! The working text of a scene or note as Typst, and back.
//!
//! The book file holds ordinary Typst; the page, the exports and the checks
//! work on lines with a few marks in them (`*italics*`, `%% notes %%`). This is
//! the one place that knows both, and it is exact in both directions:
//!
//! - [`to_working`] of [`to_typst`] is the same text, letter for letter;
//! - [`to_typst`] of [`to_working`] is the same Typst, letter for letter, as
//!   long as Typst itself finds nothing wrong in it.
//!
//! That is checked as each paragraph is turned, not only in the tests. Working
//! text with no exact Typst form is stored as `#md("…")`, and Typst with no
//! exact working form is shown as a block of source:
//!
//! ````text
//! ```typst
//! #table(columns: 2)[a][b]
//! ```
//! ````
//!
//! A block that a writer fences like that, with something in it that has a
//! working form, comes back in that form. One that Typst can't read yet, with
//! a bracket still open, waits as `#md`.
//!
//! One line is one paragraph in working text; in Typst an empty line stands
//! between two. So *n* line ends there are *n + 1* here.

use crate::citations;
use crate::clean::{self, BULLET, Block, Scan, Side};
use crate::prose;
use std::fmt::Write as _;
use typst_syntax::{SyntaxKind, SyntaxNode};

const MAX_MARK_DEPTH: usize = 32;

/// A text turned into Typst, and what couldn't be said in it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Turned {
    pub typst: String,
    /// Paragraphs kept as `#md("…")`: nothing is lost, but Typst doesn't see
    /// what they mean.
    pub kept: Vec<String>,
}

pub fn to_typst(text: &str) -> String {
    turn(text).typst
}

/// [`to_typst`], with the paragraphs that had to be kept as they were.
pub fn turn(text: &str) -> Turned {
    turn_in(text, true, Scan::default())
}

// A paragraph checked on its own still needs its original context.
fn turn_in(text: &str, whole_scene: bool, mut scan: Scan) -> Turned {
    let mut out = Turned::default();
    let inner = text.trim_matches('\n');
    if inner.is_empty() {
        out.typst = text.to_string();
        return out;
    }
    let lead = text.len() - text.trim_start_matches('\n').len();
    out.typst.push_str(&text[..lead]);
    // The last possible closer of each length. An unmatched opener
    // never needs to scan all the other unmatched lines.
    let mut last = std::collections::HashMap::new();
    if inner.contains("```") {
        let mut left = inner.len();
        for line in inner.split('\n') {
            if line.len() >= 3 && line.bytes().all(|b| b == b'`') {
                last.insert(line.len(), left);
            }
            left = left.saturating_sub(line.len() + 1);
        }
    }
    let mut rest = inner;
    while !rest.is_empty() {
        let len = unit(rest, Some(&last));
        let one = &rest[..len];
        let first = one.split('\n').next().unwrap_or_default();
        let block = scan.kind(first).0;
        if clean::fence(first) > 0 && one.contains('\n') {
            scan.end_line();
        } else {
            scan.advance(first);
            if one.contains('\n') {
                scan.end_line();
            }
        }
        match fenced_source(one, whole_scene && one.len() == inner.len())
            .map(str::to_string)
            .or_else(|| paragraph(one, block))
        {
            Some(typst) => out.typst.push_str(&typst),
            None => {
                let _ = write!(out.typst, "#md({})", string(one));
                out.kept.push(one.to_string());
            }
        }
        rest = &rest[len..];
        let ends = rest.len() - rest.trim_start_matches('\n').len();
        if ends > 0 {
            if ends > 1 {
                scan.end_line();
            }
            out.typst.push('\n');
            out.typst.push_str(&rest[..ends]);
        }
        rest = &rest[ends..];
    }
    out.typst.push_str(&text[lead + inner.len()..]);
    out
}

/// How much of `text` is one paragraph: a line, or the lines that belong
/// together.
fn unit(text: &str, last: Option<&std::collections::HashMap<usize, usize>>) -> usize {
    let line_at = |from: usize| text[from..].find('\n').map_or(text.len(), |n| from + n);
    let first = line_at(0);
    let ticks = fence(&text[..first]);
    if ticks > 0 {
        if last.is_some_and(|ends| ends.get(&ticks).is_none_or(|&left| left >= text.len())) {
            return first;
        }
        let mut at = first;
        while at < text.len() {
            #[cfg(test)]
            STEPS.set(STEPS.get() + 1);
            let end = line_at(at + 1);
            if text[at + 1..end] == text[..ticks] {
                return end;
            }
            at = end;
        }
        // Never closed: a line like any other.
        return first;
    }
    let (side, words) = Side::of(text);
    if words.starts_with('>') {
        let next = format!("\n{}>", side.sign());
        let mut at = first;
        while text[at..].starts_with(&next) {
            at = line_at(at + 1);
        }
        return at;
    }
    let (mut start, mut at) = (0, first);
    while at < text.len()
        && clean::goes_on(&text[start..at], start > 0)
        && !text[at + 1..].starts_with('\n')
    {
        start = at + 1;
        at = line_at(start);
    }
    at
}

/// The number of backticks a fence line starts with, or none.
fn fence(line: &str) -> usize {
    let ticks = line.bytes().take_while(|&b| b == b'`').count();
    if ticks >= 3 && !line[ticks..].contains('`') {
        ticks
    } else {
        0
    }
}

/// One paragraph of working text as Typst, if it comes back as it was.
fn paragraph(text: &str, block: Block) -> Option<String> {
    let typst = say(text, block)?;
    (hear(&typst).as_deref() == Some(text) && whole(&typst)).then_some(typst)
}

/// The Typst in a block of source, once Typst can read it. A line that begins
/// a scene can't be one: the book file has those.
fn fenced_source(text: &str, alone: bool) -> Option<&str> {
    let ticks = fence(text.lines().next()?);
    let inside = text
        .get(ticks..)?
        .strip_prefix("typst\n")?
        .strip_suffix(&text[..ticks])?
        .strip_suffix('\n')?;
    let fits = ticks > 0
        && !inside.is_empty()
        // Between paragraphs, boundary spaces can merge with a paragraph
        // break. A whole source block has only the outer newlines to preserve.
        && (inside.trim() == inside || alone && inside.trim_matches('\n') == inside)
        && !inside.lines().any(|line|line.starts_with("#scene("))
        && !wrong(&typst_syntax::parse(inside));
    fits.then_some(inside)
}

/// Something is wrong here, or a comment that never ends hides the rest.
fn wrong(node: &SyntaxNode) -> bool {
    let last = last_leaf(node);
    node.diagnosis().errors
        || last.kind() == SyntaxKind::BlockComment && !is_closed(last.leaf_text())
}

fn last_leaf(node: &SyntaxNode) -> &SyntaxNode {
    let mut last = node;
    while let Some(n) = last.children().next_back() {
        last = n;
    }
    last
}

/// Does this comment end? The ones inside it have to end first.
pub(crate) fn is_closed(comment: &str) -> bool {
    let mut open = 0;
    let mut before = '_';
    for c in comment.chars() {
        before = match (before, c) {
            ('*', '/') => {
                open -= 1;
                '_'
            }
            ('/', '*') => {
                open += 1;
                '_'
            }
            _ => c,
        };
    }
    open == 0
}

/// Does Typst read this as one paragraph, with nothing wrong in it?
fn whole(typst: &str) -> bool {
    let root = typst_syntax::parse(typst);
    !wrong(&root)
        && !typst.starts_with(char::is_whitespace)
        && !typst.ends_with(char::is_whitespace)
        && root.children().all(|n| n.kind() != SyntaxKind::Parbreak)
}

fn say(text: &str, block: Block) -> Option<String> {
    let ticks = fence(text.lines().next()?);
    if ticks > 0 && text.contains('\n') {
        let mut lines = text.split('\n');
        lines.next();
        if lines.next_back()? != &text[..ticks] {
            return None;
        }
        // Source goes in as itself, or waits until it's whole. A line like the
        // ones that begin a scene in the book file never stands in a text.
        let fits = !text[ticks..].starts_with("typst\n") && !text.contains("\n#scene(");
        return fits.then(|| text.to_string());
    }
    if prose::is_scene_break(text) {
        return Some(format!("#scene-break({})", string(text)));
    }
    let (side, words) = Side::of(text);
    let to = match side {
        Side::Left => return say_block(text, block),
        Side::Centre => "center",
        Side::Right => "right",
    };
    let said = if words.is_empty() {
        String::new()
    } else if words.starts_with('>') {
        // The lines of a poem say each for itself where they stand.
        let mut lines = Vec::new();
        for line in text.split('\n') {
            lines.push(line.strip_prefix(side.sign())?);
        }
        say_quote(&lines.join("\n"))?
    } else {
        say_block(words, block)?
    };
    Some(format!("#align({to})[{said}]"))
}

/// A paragraph that nothing sets to a side.
fn say_block(text: &str, block: Block) -> Option<String> {
    if text.starts_with('>') {
        return say_quote(text);
    }
    let hashes = text.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) && text[hashes..].starts_with(' ') {
        let words = say_line(&text[hashes + 1..])?;
        return Some(format!("{} {words}", "=".repeat(hashes)));
    }
    if let Some(rest) = text.strip_prefix("[^")
        && let Some((label, words)) = rest.split_once("]: ")
        && plain_label(label)
    {
        let words = say_line(words)?;
        return Some(format!("#footnote-text({})[{words}]", string(label)));
    }
    if let Some(words) = text.strip_prefix(BULLET)
        && !words.trim().is_empty()
    {
        return Some(format!("- {}", say_line(words)?));
    }
    if matches!(block, Block::Number(_)) {
        let mark = clean::number_dot(text)? + 2;
        if !text.get(mark..)?.trim().is_empty() {
            return Some(format!("{}{}", &text[..mark], say_line(&text[mark..])?));
        }
    }
    say_line(text)
}

/// `> lines` that stand together: a poem, a letter.
fn say_quote(text: &str) -> Option<String> {
    let mut out = String::from("#quote(block: true)[\n");
    let mut lines = text.split('\n').peekable();
    while let Some(line) = lines.next() {
        let more = lines.peek().is_some();
        if line == ">" {
            if !more {
                return None;
            }
            out.push_str("  \\\n");
            continue;
        }
        let said = say_line(line.strip_prefix("> ")?)?;
        let _ = writeln!(out, "  {said}{}", if more { " \\" } else { "" });
    }
    out.push(']');
    Some(out)
}

/// A string in Typst's own quotes.
fn string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if ends_a_line(c) => out.push_str(&hex(c)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A sign no text needs, or one that Typst would start a new line at.
fn ends_a_line(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

fn hex(c: char) -> String {
    format!("\\u{{{:x}}}", c as u32)
}

fn plain_label(label: &str) -> bool {
    !label.is_empty()
        && label
            .chars()
            .all(|c| !c.is_whitespace() && !matches!(c, '[' | ']' | '^'))
}

/// Something in a line that is one thing, whatever signs are in it.
pub(crate) struct Atom {
    pub start: usize,
    pub end: usize,
    typst: String,
    pub what: What,
}

/// What an [`Atom`] is, for the page that shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum What {
    /// A note to yourself, with both its fences.
    Note,
    /// One that never ends in this line.
    OpenNote,
    Cite,
    Footnote,
    Picture,
    /// `[words](place)`.
    Link,
    /// `[[name]]` or `[[name|words]]`.
    Name,
}

impl Atom {
    pub(crate) fn mask_marks(&self, chars: &mut [char]) {
        for c in chars.iter_mut() {
            if matches!(c, '*' | '_' | '\\') {
                *c = 'a';
            }
        }
        if self.what == What::Note {
            // Two neighboring notes have distinct opening and closing signs
            // when finding the marks between them. Both are still punctuation.
            chars[0] = '﹪';
        }
    }
}

/// Is all of `start..end` still outside the atoms found so far?
fn free(found: &[Atom], start: usize, end: usize) -> bool {
    let i = found.partition_point(|a| {
        #[cfg(test)]
        STEPS.set(STEPS.get() + 1);
        a.end <= start
    });
    found.get(i).is_none_or(|a| end <= a.start)
}

/// The same for a line that is in a note as far as `above`.
pub(crate) fn atoms_after(line: &str, above: usize) -> Vec<Atom> {
    let note = Atom {
        start: 0,
        end: above,
        typst: String::new(),
        what: What::Note,
    };
    let mut out: Vec<Atom> = (above > 0).then_some(note).into_iter().collect();
    out.extend(atoms(&line[above..]).into_iter().map(|atom| Atom {
        start: atom.start + above,
        end: atom.end + above,
        ..atom
    }));
    out
}

/// Notes, links, footnotes, citations and pictures, by their place in `line`.
pub(crate) fn atoms(line: &str) -> Vec<Atom> {
    let mut out: Vec<Atom> = Vec::new();
    for (start, end) in crate::notes::note_ranges(line) {
        let closed = end - start >= 4 && line[start..end].ends_with("%%");
        let (name, inside) = if closed {
            ("note", &line[start + 2..end - 2])
        } else {
            ("open-note", &line[start + 2..end])
        };
        out.push(Atom {
            start,
            end,
            typst: format!("#{name}[{}]", literal(inside)),
            what: if closed { What::Note } else { What::OpenNote },
        });
    }
    // Each pass visits its own candidates in order, without overlap.
    // Only earlier passes can block them.
    let notes = out.len();
    if line.contains("[@") || line.contains("[-@") {
        for m in citations::markers(line) {
            let (start, end) = (m.range.start, m.range.end);
            let Ok(items) = m.items else { continue };
            if !free(&out[..notes], start, end) {
                continue;
            }
            let inside = &line[start + 1..end - 1];
            let typst = native_cite(inside, &items, line[end..].chars().next())
                .unwrap_or_else(|| format!("#cites({})", string(inside)));
            out.push(Atom {
                start,
                end,
                typst,
                what: What::Cite,
            });
        }
    }
    out.sort_by_key(|a| a.start);
    let reserved = out.len();
    let mut from = 0;
    while let Some(start) = line[from..].find('[').map(|n| from + n) {
        from = start + 1;
        if escaped(line, start) || !free(&out[..reserved], start, start + 1) {
            continue;
        }
        if let Some(a) = bracketed(line, start)
            && free(&out[..reserved], a.start, a.end)
        {
            from = a.end;
            out.push(a);
        }
    }
    out.sort_by_key(|a| a.start);
    out
}

/// One source, the way Typst cites it: `@key` or `@key[194]`.
fn native_cite(inside: &str, items: &[citations::Cite], after: Option<char>) -> Option<String> {
    let [one] = items else { return None };
    match one.page {
        Some(p) => (inside == format!("@{}, p. {p}", one.key))
            .then(|| format!("@{}[{}]", one.key, literal(p))),
        None => {
            let runs_on = after.is_some_and(|c| c.is_alphanumeric() || "_-:.".contains(c));
            (inside == format!("@{}", one.key) && !runs_on).then(|| inside.to_string())
        }
    }
}

/// What the bracket at `start` belongs to, if it's more than a bracket.
fn bracketed(line: &str, start: usize) -> Option<Atom> {
    let rest = &line[start..];
    let picture = line[..start].ends_with('!') && !escaped(line, start - 1);
    let atom = |start: usize, len: usize, typst: String, what: What| {
        Some(Atom {
            start,
            end: start + len,
            typst,
            what,
        })
    };
    if let Some(inside) = rest.strip_prefix("[[") {
        let (inside, tail) = inside.split_at(inside.find(['[', ']'])?);
        if inside.is_empty() || !tail.starts_with("]]") || picture {
            return None;
        }
        let typst = match inside.split_once('|') {
            Some((to, words)) => format!("#to({}, {})", string(to), string(words)),
            None => format!("#to({})", string(inside)),
        };
        return atom(start, inside.len() + 4, typst, What::Name);
    }
    if let Some(label) = rest.strip_prefix("[^") {
        let (label, tail) = label.split_at(label.find(['[', ']'])?);
        tail.strip_prefix(']')?;
        return plain_label(label).then(|| {
            atom(
                start,
                label.len() + 3,
                format!("#footnote-mark({})", string(label)),
                What::Footnote,
            )
        })?;
    }
    let (words, tail) = rest[1..].split_at(rest[1..].find(['[', ']'])?);
    let to = tail.strip_prefix("](")?;
    let (to, tail) = to.split_at(to.find(['(', ')'])?);
    tail.strip_prefix(')')?;
    if words.contains(['[', ']', '*', '_', '\\', '%'])
        || to.is_empty()
        || to.contains(|c: char| c.is_whitespace() || "()<>\\".contains(c))
    {
        return None;
    }
    let len = words.len() + to.len() + 4;
    if picture {
        let typst = format!("#picture({}, {})", string(to), string(words));
        atom(start - 1, len + 1, typst, What::Picture)
    } else {
        let typst = format!("#link({})[{}]", string(to), literal(words));
        atom(start, len, typst, What::Link)
    }
}

fn escaped(line: &str, at: usize) -> bool {
    line[..at].bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1
}

/// Words with no marks of ours in them, safe between two brackets.
fn literal(words: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = words.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let next = chars.get(i + 1).copied();
        let beside = next == Some('-') || (i > 0 && chars[i - 1] == '-');
        if c == '-' && beside {
            out.push_str("\\-");
        } else {
            sign(&mut out, c, next);
        }
    }
    shield_marker(&mut out, 0);
    keep_ends(out)
}

/// Spaces at either end count, and Typst would drop them.
fn keep_ends(said: String) -> String {
    let space = |c: char| c.is_whitespace() && c != '\n';
    let inner = said.trim_matches(space);
    if inner.len() == said.len() {
        return said;
    }
    let all_hex = |s: &str| s.chars().map(hex).collect::<String>();
    if inner.is_empty() {
        return all_hex(&said);
    }
    let start = said.len() - said.trim_start_matches(space).len();
    let end = start + inner.len();
    format!(
        "{}{inner}{}",
        all_hex(&said[..start]),
        all_hex(&said[end..])
    )
}

/// One letter as it's meant, before `next`.
fn sign(out: &mut String, c: char, next: Option<char>) {
    match c {
        '\\' | '#' | '$' | '*' | '_' | '`' | '<' | '@' | '~' | '[' | ']' => {
            out.push('\\');
            out.push(c);
        }
        '/' if matches!(next, Some('/' | '*')) => out.push_str("\\/"),
        '-' if next.is_some_and(|n| n.is_ascii_digit() || n == '?') => out.push_str("\\-"),
        '\t' => out.push(c),
        c if ends_a_line(c) => out.push_str(&hex(c)),
        c => out.push(c),
    }
}

/// A line being written, that knows when a call has just ended: Typst would
/// take a bracket right after one for its own.
#[derive(Default)]
struct Line {
    out: String,
    called: bool,
}

impl Line {
    fn put(&mut self, s: &str) {
        if self.called && s.starts_with(['(', '[', '.', ';']) {
            self.out.push(';');
        }
        self.called = false;
        self.out.push_str(s);
    }

    fn call(&mut self, s: &str) {
        self.put(s);
        self.called = true;
    }
}

/// A line, or lines with breaks of the writer's between them, as Typst.
fn say_line(line: &str) -> Option<String> {
    let atoms = atoms(line);
    let starts: Vec<usize> = line.char_indices().map(|(i, _)| i).collect();
    let index = |byte: usize| starts.partition_point(|&b| b < byte);
    let whole: Vec<char> = line.chars().collect();
    // The marks are looked for in the line without what's inside an atom.
    let mut chars = whole.clone();
    for a in &atoms {
        a.mask_marks(&mut chars[index(a.start)..index(a.end)]);
    }
    let mut marks = prose::pairs(&chars).into_iter().peekable();
    let mut atoms = atoms.into_iter().peekable();
    let letter = |i: Option<usize>| {
        i.and_then(|i| whole.get(i))
            .is_some_and(|c| c.is_alphanumeric())
    };
    // Between two letters Typst reads neither mark.
    let in_word = |at: usize, len: usize| letter(at.checked_sub(1)) && letter(Some(at + len));
    let mut out = Line::default();
    let mut open = Vec::new();
    let mut i = 0;
    while i < whole.len() {
        if let Some(a) = atoms.next_if(|a| a.start == starts[i]) {
            if a.typst.starts_with('@') {
                // A source isn't a call: a `;` after it would be printed.
                out.put(&a.typst);
            } else {
                out.call(&a.typst);
            }
            i = index(a.end);
            continue;
        }
        if let Some(m) = marks.next_if(|m| m.at == i) {
            for _ in 0..m.closes {
                let (mark, start) = open.pop()?;
                match mark {
                    "]" => {
                        shield_marker(&mut out.out, start);
                        out.called = false;
                        out.call("]");
                    }
                    mark => out.put(mark),
                }
            }
            for _ in 0..m.left {
                out.put(if m.c == '*' { "\\*" } else { "\\_" });
            }
            for &(bold, end, len) in &m.opens {
                let inside = in_word(m.at, m.len) || in_word(end, len);
                let (start, close) = match (m.c, bold, inside) {
                    ('*', false, false) => ("_", "_"),
                    ('*', true, false) => ("*", "*"),
                    ('*', false, true) => ("#text(style: \"italic\")[", "]"),
                    ('*', true, true) => ("#text(weight: \"bold\")[", "]"),
                    (_, false, _) => ("#emph[", "]"),
                    (_, true, _) => ("#strong[", "]"),
                };
                out.put(start);
                // The reverse reader and Typst both recurse through
                // nested marks. Keep deeper input verbatim as #md.
                if open.len() >= MAX_MARK_DEPTH {
                    return None;
                }
                open.push((close, out.out.len()));
            }
            i += m.len;
            continue;
        }
        let (c, next) = (whole[i], whole.get(i + 1).copied());
        if c == '\\' && next == Some('\n') {
            out.put("\\\n");
            i += 2;
            #[cfg(test)]
            STEPS.set(STEPS.get() + 1);
            let more = &line[starts.get(i).copied().unwrap_or(line.len())..];
            // Typst also reads a list's sign after spaces.
            let words = more.trim_start_matches(|c: char| c.is_whitespace() && c != '\n');
            if marker(words) {
                let mut spaces = String::new();
                for c in more[..more.len() - words.len()].chars() {
                    sign(&mut spaces, c, None);
                    i += 1;
                }
                out.put(&spaces);
                out.put("\\");
                out.put(&whole[i].to_string());
                i += 1;
            }
        } else if c == '\n' {
            return None;
        } else if c == '\\' && next.is_some_and(prose::escapable) {
            out.put(&hex(next?));
            i += 2;
        } else if c == '-' && next == Some('-') {
            let run = whole[i..].iter().take_while(|&&c| c == '-').count();
            if run == 2 {
                out.put("---");
            } else {
                out.call(&format!("#dash({run})"));
            }
            i += run;
        } else {
            if c == '.' && !next.is_some_and(|n| n.is_alphabetic() || n == '_') {
                // Only a full stop, not the name of something.
                out.called = false;
            }
            let mut one = String::new();
            sign(&mut one, c, next);
            out.put(&one);
            i += 1;
        }
    }
    if !open.is_empty() {
        return None;
    }
    let mut out = out.out;
    shield_marker(&mut out, 0);
    Some(keep_ends(out))
}

fn shield_marker(out: &mut String, start: usize) {
    if marker(&out[start..]) {
        out.insert(start, '\\');
    }
}

/// Would Typst read this start of a line as a heading or an item of a list?
fn marker(line: &str) -> bool {
    let then = |t: &str| t.is_empty() || t.starts_with(char::is_whitespace);
    let t = line.trim_start_matches('=');
    if t.len() < line.len() {
        return then(t);
    }
    if let Some(t) = line.strip_prefix(['-', '+', '/']) {
        return then(t);
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    digits > 0 && line[digits..].strip_prefix('.').is_some_and(then)
}

/// Typst as working text.
pub fn to_working(typst: &str) -> String {
    let inner = typst.trim_matches('\n');
    if inner.is_empty() {
        return typst.to_string();
    }
    let lead = typst.len() - typst.trim_start_matches('\n').len();
    let (before, after) = (&typst[..lead], &typst[lead + inner.len()..]);
    let mut out = before.to_string();
    // What the text says as Typst, if every paragraph stands for itself.
    let mut back = before.to_string();
    let root = typst_syntax::parse(inner);
    // A bracket alone can be wrong and still fit one further up.
    let broken = wrong(&root);
    let mut scan = Scan::default();
    for (gap, piece) in pieces(inner, &root) {
        out.push_str(gap.strip_prefix('\n').unwrap_or_default());
        back.push_str(gap);
        if gap.len() > 2 {
            scan.end_line();
        }
        if broken && wrong(&typst_syntax::parse(piece)) {
            // Source that can't be read yet waits in a block of its own, and
            // the other paragraphs stay what they are.
            let waits = source(piece);
            out.push_str(&waits);
            let _ = write!(back, "#md({})", string(&waits));
        } else {
            let (text, said) = shown(piece, piece.len() == inner.len(), scan);
            if clean::fence(text.lines().next().unwrap_or_default()) > 0 && text.contains('\n') {
                scan.end_line();
            } else {
                scan.advance(text.lines().next().unwrap_or_default());
                if text.contains('\n') {
                    scan.end_line();
                }
            }
            out.push_str(&text);
            back.push_str(said.as_deref().unwrap_or(piece));
        }
    }
    out.push_str(after);
    back.push_str(after);
    if to_typst(&out) == back {
        return out;
    }
    // A piece of it leans on another. All of it as source, then.
    format!("{before}{}{after}", source(inner))
}

/// One paragraph of Typst as working text.
fn shown(piece: &str, whole_scene: bool, scan: Scan) -> (String, Option<String>) {
    if let Some(text) = hear(piece)
        && !text.is_empty()
        && unit(&text, None) == text.len()
    {
        let said = turn_in(&text, whole_scene, scan).typst;
        if said == piece {
            return (text, None);
        }
        if said == source_without_redundant_signs(piece) {
            return (text, Some(said));
        }
    }
    (source(piece), None)
}

/// The signs a line starts with and what stands after them, as far as
/// `marker` has to see. A bracket that closes here ends the line as well.
fn line_start(text: &str) -> String {
    let signs = (text.bytes())
        .take_while(|b| *b == b'=' || b.is_ascii_digit())
        .count();
    let space = r"\u{20}";
    let after = text[signs..].char_indices().nth(1 + space.len());
    let start = &text[..after.map_or(text.len(), |(n, _)| signs + n)];
    let line = start.split([']', '\n']).next().unwrap_or_default();
    line.replacen(space, " ", 1)
}

/// The shield of a list or a heading can be left in the middle of a paragraph
/// by typing before it in Source. Source also trims the indentation of blank
/// verse lines.
/// Accept these two spellings when the rest is exactly what we generate.
fn source_without_redundant_signs(piece: &str) -> String {
    let mut out = String::with_capacity(piece.len());
    let mut has_words = false;
    fn copy(
        node: &SyntaxNode,
        piece: &str,
        at: &mut usize,
        out: &mut String,
        has_words: &mut bool,
    ) {
        if node.children().next().is_some() {
            for child in node.children() {
                copy(child, piece, at, out, has_words);
            }
            return;
        }
        let end = *at + node.len();
        let leaf = &piece[*at..end];
        if node.kind() == SyntaxKind::Escape
            && leaf.len() == 2
            && *has_words
            && marker(&line_start(&piece[*at + 1..]))
        {
            out.push_str(&leaf[1..]);
        } else {
            out.push_str(leaf);
        }
        if leaf == "[" {
            *has_words = false;
        } else if let Some((_, tail)) = leaf.rsplit_once('\n') {
            *has_words = !tail.trim().is_empty();
        } else {
            *has_words |= !leaf.trim().is_empty();
        }
        *at = end;
    }
    if piece
        .as_bytes()
        .windows(2)
        .any(|w| w[0] == b'\\' && (w[1].is_ascii_digit() || b"-+/=".contains(&w[1])))
    {
        copy(
            &typst_syntax::parse(piece),
            piece,
            &mut 0,
            &mut out,
            &mut has_words,
        );
    } else {
        out.push_str(piece);
    }
    let quote = out.starts_with("#quote(block: true)[\n")
        || out.starts_with("#align(center)[#quote(block: true)[\n")
        || out.starts_with("#align(right)[#quote(block: true)[\n");
    if quote {
        out = out.replace("\n\n]", "\n  \n]");
    }
    out
}

/// A block of Typst source, with a fence that nothing in it closes.
fn source(typst: &str) -> String {
    let longest = typst.split(|c| c != '`').map(str::len).max();
    let ticks = "`".repeat(longest.unwrap_or_default().max(2) + 1);
    format!("{ticks}typst\n{typst}\n{ticks}")
}

/// The paragraphs of `typst`, each with the empty lines before it.
fn pieces<'a>(typst: &'a str, root: &SyntaxNode) -> Vec<(&'a str, &'a str)> {
    let mut out: Vec<(&str, &str)> = Vec::new();
    let (mut at, mut start, mut gap) = (0, 0, "");
    for n in root.children() {
        let end = at + n.len();
        // A star without its second one is over with its paragraph, and has
        // the empty lines after it in it.
        let last = last_leaf(n);
        let from = end - last.len();
        // Only line ends: spaces in there have to stay with something.
        if last.kind() == SyntaxKind::Parbreak && typst[from..end].bytes().all(|b| b == b'\n') {
            out.push((gap, &typst[start..from]));
            gap = &typst[from..end];
            start = end;
        }
        at = end;
    }
    out.push((gap, &typst[start..]));
    out
}

/// What `typst` says, if it is one of the forms made here. The caller checks
/// that it is said the same way.
fn hear(typst: &str) -> Option<String> {
    for call in ["#md(", "#scene-break("] {
        if let Some(rest) = typst.strip_prefix(call) {
            let (text, rest) = hear_string(rest)?;
            return (rest == ")").then_some(text);
        }
    }
    if typst.starts_with("```") {
        return Some(typst.to_string());
    }
    for (call, side) in [
        ("#align(center)[", Side::Centre),
        ("#align(right)[", Side::Right),
    ] {
        if let Some(rest) = typst.strip_prefix(call) {
            let said = hear_block(rest.strip_suffix(']')?)?;
            let sign = side.sign();
            return Some(if said.starts_with('>') {
                format!("{sign}{}", said.replace("\n>", &format!("\n{sign}>")))
            } else {
                format!("{sign}{said}")
            });
        }
    }
    hear_block(typst)
}

fn hear_block(typst: &str) -> Option<String> {
    if let Some(rest) = typst.strip_prefix("#quote(block: true)[\n") {
        let mut out = Vec::new();
        for line in rest.strip_suffix("\n]")?.split('\n') {
            let line = line
                .strip_prefix("  ")
                .or_else(|| line.is_empty().then_some(line))?;
            if line == "\\" {
                out.push(">".to_string());
                continue;
            }
            let line = line.strip_suffix(" \\").unwrap_or(line);
            out.push(format!("> {}", hear_line(line)?));
        }
        return Some(out.join("\n"));
    }
    if let Some(rest) = typst.strip_prefix("#footnote-text(") {
        let (label, rest) = hear_string(rest)?;
        let words = rest.strip_prefix(")[")?.strip_suffix(']')?;
        return Some(format!("[^{label}]: {}", hear_line(words)?));
    }
    let equals = typst.bytes().take_while(|&b| b == b'=').count();
    if (1..=6).contains(&equals) && typst[equals..].starts_with(' ') {
        let words = hear_line(&typst[equals + 1..])?;
        return Some(format!("{} {words}", "#".repeat(equals)));
    }
    if let Some(words) = typst.strip_prefix("- ") {
        return Some(format!("{BULLET}{}", hear_line(words)?));
    }
    hear_line(typst)
}

fn hear_line(typst: &str) -> Option<String> {
    let mut out = String::new();
    let rest = hear_until(typst, Until::End, &mut out, 0)?;
    rest.is_empty().then_some(out)
}

/// A string and what follows it.
fn hear_string(typst: &str) -> Option<(String, &str)> {
    let mut rest = typst.strip_prefix('"')?;
    let mut out = String::new();
    loop {
        let c = rest.chars().next()?;
        rest = &rest[c.len_utf8()..];
        if c == '"' {
            return Some((out, rest));
        }
        if c != '\\' {
            out.push(c);
            continue;
        }
        let c = rest.chars().next()?;
        rest = &rest[c.len_utf8()..];
        match c {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'u' => {
                let (said, more) = hear_hex(rest)?;
                out.push(said);
                rest = more;
            }
            '"' | '\\' => out.push(c),
            _ => return None,
        }
    }
}

/// `{2a}`, after a `\u`.
fn hear_hex(typst: &str) -> Option<(char, &str)> {
    let hex = typst.strip_prefix('{')?;
    let end = hex.find('}')?;
    let said = char::from_u32(u32::from_str_radix(&hex[..end], 16).ok()?)?;
    Some((said, &hex[end + 1..]))
}

/// Where a stretch of a line ends.
#[derive(Clone, Copy, PartialEq)]
enum Until {
    End,
    Mark(char),
    /// At its bracket, with only words before it: no marks, no calls.
    Words,
}

/// Working text up to where this stretch ends, and what follows it.
fn hear_until<'t>(typst: &'t str, until: Until, out: &mut String, depth: usize) -> Option<&'t str> {
    if depth > MAX_MARK_DEPTH {
        return None;
    }
    let words = until == Until::Words;
    let mut rest = typst;
    loop {
        let Some(c) = rest.chars().next() else {
            return (until == Until::End).then_some(rest);
        };
        rest = &rest[c.len_utf8()..];
        if until == Until::Mark(c) || (words && c == ']') {
            return Some(rest);
        }
        match c {
            '\\' => {
                let n = rest.chars().next()?;
                rest = &rest[n.len_utf8()..];
                match n {
                    'u' => {
                        let (said, more) = hear_hex(rest)?;
                        // A sign the writer said is only a sign.
                        if prose::escapable(said) {
                            out.push('\\');
                        }
                        out.push(said);
                        rest = more;
                    }
                    '\n' => out.push_str("\\\n"),
                    n if n.is_ascii_punctuation() || n.is_ascii_digit() => out.push(n),
                    _ => return None,
                }
            }
            '#' if !words => rest = hear_call(rest, out, depth)?,
            '@' if !words => rest = hear_cite(rest, out)?,
            '_' | '*' if !words => {
                let mark = if c == '_' { "*" } else { "**" };
                out.push_str(mark);
                rest = hear_until(rest, Until::Mark(c), out, depth + 1)?;
                out.push_str(mark);
            }
            '-' if !words && rest.starts_with("--") => {
                rest = &rest[2..];
                out.push_str("--");
            }
            '#' | '@' | '_' | '*' | '$' | '`' | '<' | '~' | '[' | ']' | '\n' => return None,
            c => out.push(c),
        }
    }
}

/// `@key` or `@key[194]`, after the `@`.
fn hear_cite<'t>(typst: &'t str, out: &mut String) -> Option<&'t str> {
    let end = typst
        .find(|c: char| !(c.is_alphanumeric() || "_-:.".contains(c)))
        .unwrap_or(typst.len());
    let key = typst[..end].trim_end_matches(['.', ':']);
    if key.is_empty() {
        return None;
    }
    let mut rest = &typst[key.len()..];
    let _ = write!(out, "[@{key}");
    if let Some(page) = rest.strip_prefix('[') {
        out.push_str(", p. ");
        rest = hear_until(page, Until::Words, out, 0)?;
    }
    out.push(']');
    Some(rest)
}

/// What follows a call, without the `;` that only ends it.
fn called(rest: &str) -> &str {
    match rest.strip_prefix(';') {
        Some(more) if more.starts_with(['(', '[', '.', ';', '\\']) => more,
        _ => rest,
    }
}

/// One of our own calls, after its `#`.
fn hear_call<'t>(typst: &'t str, out: &mut String, depth: usize) -> Option<&'t str> {
    let marked = [
        ("emph[", "_"),
        ("strong[", "__"),
        ("text(style: \"italic\")[", "*"),
        ("text(weight: \"bold\")[", "**"),
    ];
    for (name, mark) in marked {
        if let Some(rest) = typst.strip_prefix(name) {
            out.push_str(mark);
            let rest = hear_until(rest, Until::Mark(']'), out, depth + 1)?;
            out.push_str(mark);
            return Some(called(rest));
        }
    }
    let rest = if let Some(rest) = typst.strip_prefix("note[") {
        out.push_str("%%");
        let rest = hear_until(rest, Until::Words, out, 0)?;
        out.push_str("%%");
        rest
    } else if let Some(rest) = typst.strip_prefix("open-note[") {
        out.push_str("%%");
        hear_until(rest, Until::Words, out, 0)?
    } else if let Some(rest) = typst.strip_prefix("dash(") {
        let end = rest.find(')')?;
        let n: usize = rest[..end].parse().ok()?;
        out.extend(std::iter::repeat_n('-', n.min(10_000)));
        &rest[end + 1..]
    } else if let Some(rest) = typst.strip_prefix("to(") {
        let (to, mut rest) = hear_string(rest)?;
        let _ = write!(out, "[[{to}");
        if let Some(more) = rest.strip_prefix(", ") {
            let (words, more) = hear_string(more)?;
            let _ = write!(out, "|{words}");
            rest = more;
        }
        out.push_str("]]");
        rest.strip_prefix(')')?
    } else if let Some(rest) = typst.strip_prefix("footnote-mark(") {
        let (label, rest) = hear_string(rest)?;
        let _ = write!(out, "[^{label}]");
        rest.strip_prefix(')')?
    } else if let Some(rest) = typst.strip_prefix("cites(") {
        let (inside, rest) = hear_string(rest)?;
        let _ = write!(out, "[{inside}]");
        rest.strip_prefix(')')?
    } else if let Some(rest) = typst.strip_prefix("picture(") {
        let (to, rest) = hear_string(rest)?;
        let (words, rest) = hear_string(rest.strip_prefix(", ")?)?;
        let _ = write!(out, "![{words}]({to})");
        rest.strip_prefix(')')?
    } else {
        let (to, rest) = hear_string(typst.strip_prefix("link(")?)?;
        out.push('[');
        let rest = hear_until(rest.strip_prefix(")[")?, Until::Words, out, 0)?;
        let _ = write!(out, "]({to})");
        rest
    };
    Some(called(rest))
}

#[cfg(test)]
thread_local! { static STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

#[test]
fn r3_text_links() {
    STEPS.set(0);
    assert_eq!(atoms(&"[[x]]".repeat(2000)).len(), 2000);
    assert!(STEPS.get() < 2000 * 32);
}

#[test]
fn r3_text_fences() {
    let scene = "\x60\x60\x60x\n".repeat(2000);
    STEPS.set(0);
    let converted = turn(&scene);
    assert!(STEPS.get() < 2000 * 4);
    assert_eq!(to_working(&converted.typst), scene);
}

#[test]
fn r3_text_deep() {
    if std::env::var_os("R3_DEEP").is_some() {
        let scene = format!("{}x{}", "_a ".repeat(20_000), " a_".repeat(20_000));
        assert_eq!(to_working(&turn(&scene).typst), scene);
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let run = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("r3_text_deep")
        .current_dir(d.path())
        .env("R3_DEEP", "1")
        .status()
        .unwrap();
    assert!(run.success());
}

#[test]
fn r2_text_comments_can_mention_a_scene() {
    let s = "// #scene(";
    assert_eq!(to_typst(&to_working(s)), s);
}
#[test]
fn r2_text_unmatched_brackets_take_one_pass() {
    crate::dice::ends_within(15, || assert!(atoms(&"[".repeat(300_000)).is_empty()));
}

#[test]
fn a_long_paragraph_with_signs_nobody_needs_takes_one_pass() {
    for long in [
        format!("Lamp {}\\- eggs", "a ".repeat(100_000)),
        r"a \- b \1. ".repeat(50_000),
    ] {
        crate::dice::ends_within(15, move || {
            assert_eq!(
                source_without_redundant_signs(&long),
                long.replace('\\', "")
            );
        });
    }
}

#[cfg(test)]
#[path = "typst_text_tests.rs"]
mod tests;
