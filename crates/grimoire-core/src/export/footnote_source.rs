//! Bounded, public-source footnote parsing shared by native publishing adapters.
use super::{Side, empty_sign, side_alone, signs};
use crate::notes;
use anyhow::{Result, ensure};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

/// What the signs before a paragraph's words say about it.
#[derive(Default)]
pub(super) struct Sign {
    pub side: Side,
    /// The dot or number of an item.
    pub mark: Option<String>,
}

impl Sign {
    /// The sign at the start of a paragraph's text, and the rest of the text.
    pub fn take(text: &str) -> Option<(Sign, &str)> {
        // The words may only come after it, in italics.
        let padded = format!("{text}a");
        let kind = crate::clean::At::for_block(crate::clean::Block::Text).kind(&padded);
        let (side, mark, words) = signs(&padded, kind);
        let front = padded.len() - words.len();
        let mark = mark.map(str::to_string);
        (front > 0).then(|| (Sign { side, mark }, &text[front..]))
    }
}

/// The lists an event stands in. A list with hyphens is dialogue as often as
/// not, so a hyphen stays a hyphen.
#[derive(Default)]
pub(super) struct Lists(Vec<Option<u64>>);

impl Lists {
    pub fn open(&mut self, start: Option<u64>) {
        self.0.push(start);
    }

    pub fn close(&mut self) {
        self.0.pop();
    }

    /// What stands before the next item: its sign, or signs to print as typed.
    pub fn next(&mut self) -> (Option<Sign>, String) {
        let Some(Some(n)) = self.0.last_mut() else {
            return (None, "- ".into());
        };
        let mark = format!("{n}.");
        *n += 1;
        (
            Some(Sign {
                side: Side::Left,
                mark: Some(mark),
            }),
            String::new(),
        )
    }
}

/// Ask about successive byte positions in source order. For rich footnotes
/// the Markdown parser owns all code. For standalone picture lines only a
/// closed fence hides a picture, since an unfinished fence is ordinary text.
pub(super) fn in_code(text: &str, all: bool) -> impl FnMut(usize) -> bool + '_ {
    let mut ranges = code_ranges(text)
        .filter_map(move |(range, kind)| (all || kind == Code::Closed).then_some(range))
        .peekable();
    move |at| {
        while ranges.peek().is_some_and(|r| r.end <= at) {
            ranges.next();
        }
        ranges.peek().is_some_and(|r| r.contains(&at))
    }
}

#[derive(PartialEq, Eq)]
enum Code {
    Indented,
    Closed,
    Unfinished,
}

fn code_ranges(text: &str) -> impl Iterator<Item = (Range<usize>, Code)> + '_ {
    let mut events = Parser::new_ext(text, Options::ENABLE_FOOTNOTES | Options::ENABLE_TABLES)
        .into_offset_iter();
    std::iter::from_fn(move || {
        let (range, kind) = events.find_map(|(event, range)| match event {
            Event::Start(Tag::CodeBlock(kind)) => Some((range, kind)),
            _ => None,
        })?;
        if kind == CodeBlockKind::Indented {
            return Some((range, Code::Indented));
        }

        // The parser emits the body, including fence-like lines it read as
        // code. A real closer is in the block's range but outside its body.
        let mut body_end = text[range.clone()]
            .find('\n')
            .map_or(range.end, |line| range.start + line + 1);
        for (event, at) in events.by_ref() {
            match event {
                Event::Text(_) => body_end = body_end.max(at.end),
                Event::End(TagEnd::CodeBlock) => break,
                _ => {}
            }
        }
        let kind = if text[body_end..range.end].trim().is_empty() {
            Code::Unfinished
        } else {
            Code::Closed
        };
        Some((range, kind))
    })
}

fn after_quote(mut line: &str) -> &str {
    line = line.trim_start();
    while let Some(inside) = line.strip_prefix('>') {
        line = inside.trim_start();
    }
    line
}

/// Keep an unfinished fence literal so a Markdown reader still sees the
/// paragraphs and pictures after it. Complete code blocks pass through.
pub(super) fn literal_unclosed_fences(text: &str) -> Cow<'_, str> {
    if !text.contains("```") && !text.contains("~~~") {
        return Cow::Borrowed(text);
    }
    let mut out = String::new();
    let mut last = 0;
    for (range, kind) in code_ranges(text) {
        if kind != Code::Unfinished {
            continue;
        }
        let mut offset = range.start;
        for line in text[range].split_inclusive('\n') {
            let words = after_quote(line);
            if crate::clean::fence(words) > 0 || words.starts_with("~~~") {
                let at = offset + line.len() - words.len();
                out.push_str(&text[last..at]);
                let mark = words.as_bytes()[0];
                let width = words.bytes().take_while(|&byte| byte == mark).count();
                for _ in 0..width {
                    out.push('\\');
                    out.push(char::from(mark));
                }
                last = at + width;
            }
            offset += line.len();
        }
    }
    if out.is_empty() {
        Cow::Borrowed(text)
    } else {
        out.push_str(&text[last..]);
        Cow::Owned(out)
    }
}

/// Each scene numbers its own footnotes. In one Markdown document a label
/// has just one meaning. Change only colliding labels, never examples in code.
#[derive(Default)]
pub(super) struct Labels {
    used: std::collections::HashSet<String>,
    next: usize,
}

impl Labels {
    pub fn scene(&mut self, text: String) -> String {
        if !text.contains("[^") {
            return text;
        }
        let mut labels = HashMap::new();
        let mut out = String::new();
        let mut last = 0;
        for (event, range) in Parser::new_ext(&text, Options::ENABLE_FOOTNOTES).into_offset_iter() {
            let (label, end) = match event {
                Event::Start(Tag::FootnoteDefinition(label)) => {
                    let Some(at) = text[range.clone()].find("]:") else {
                        continue;
                    };
                    (label, range.start + at)
                }
                Event::FootnoteReference(label) => (label, range.end - 1),
                _ => continue,
            };
            if !text[range.clone()].starts_with("[^") {
                continue;
            }
            let key = crate::footnotes::normalize(&label);
            let name = labels.entry(key.clone()).or_insert_with(|| {
                if self.used.insert(key) {
                    return None;
                }
                loop {
                    self.next += 1;
                    let new = format!("wros-{}", self.next);
                    if self.used.insert(new.clone()) {
                        return Some(new);
                    }
                }
            });
            if let Some(name) = name {
                let start = range.start + 2;
                out.push_str(&text[last..start]);
                out.push_str(name);
                last = end;
            }
        }
        if last == 0 {
            return text;
        }
        out.push_str(&text[last..]);
        out
    }
}

/// The Markdown file is in a folder of its own, so its pictures are one up.
pub(super) fn markdown_beside_pictures(text: &str) -> String {
    let text = literal_unclosed_fences(text);
    let mut in_code = in_code(&text, true);
    let mut offset = 0;
    let lines = text.split('\n').map(|line| {
        let mut rest = after_quote(line);
        let code = in_code(offset + line.len() - rest.len());
        offset += line.len() + 1;
        if let Some((_, words)) = Sign::take(rest) {
            rest = words;
        }
        if !code && let Some(found) = crate::pictures::alone(rest) {
            let up = format!("../{}", found.file);
            let prefix = &line[..line.len() - rest.len()];
            Cow::Owned(format!(
                "{prefix}{}",
                crate::pictures::line(found.words, &up)
            ))
        } else {
            Cow::Borrowed(line)
        }
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// Each line and whether its first non-space character belongs to code.
pub(super) fn code_lines(text: &str, all: bool) -> impl Iterator<Item = (&str, bool)> {
    let mut code = in_code(text, all);
    let mut offset = 0;
    text.split('\n').map(move |line| {
        let inside = code(offset + line.len() - line.trim_start().len());
        offset += line.len() + 1;
        (line, inside)
    })
}

/// `text` without the signs that say nothing: a backslash with no line after
/// it, a side with no words, and the side of a picture, which stands in the
/// middle. A scene without footnotes leaves them out too.
fn tidy(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let paragraphs = crate::clean::paragraphs(&lines);
    let mut out: Vec<&str> = Vec::with_capacity(lines.len());
    for (i, ((line, fence), at)) in code_lines(text, true).zip(paragraphs).enumerate() {
        let said = line.trim_end();
        // With spaces behind it a backslash is a word.
        let slashes = line.bytes().rev().take_while(|&b| b == b'\\').count();
        let last = lines.get(i + 1).is_none_or(|next| next.trim().is_empty());
        let dangling = last && slashes % 2 == 1 && slashes < said.len();
        let words = if dangling {
            &said[..said.len() - 1]
        } else {
            said
        };
        out.push(if fence {
            line
        } else if side_alone(words.trim_end()) || empty_sign(words, at.kind(line)) {
            ""
        } else if let (Side::Centre | Side::Right, words) = Side::of(said)
            && crate::pictures::alone(words).is_some()
        {
            words
        } else if dangling {
            words
        } else {
            line
        });
    }
    out.join("\n")
}

/// Where the number sign that ends a heading's words is, if Markdown would take
/// it for the end of the heading. More than one are its end, and never words.
pub(super) fn closing_sign(words: &str) -> Option<usize> {
    let open = words.trim_end().strip_suffix('#')?;
    (open.is_empty() || open.ends_with([' ', '\t'])).then_some(open.len())
}

/// Italics and bold, off and on, where Markdown wouldn't read the stars as the
/// page does. Nobody can type these.
const TURNS: [char; 4] = ['\u{fdd0}', '\u{fdd1}', '\u{fdd2}', '\u{fdd3}'];

/// The same events, with the italics and bold of `literal_marks` as events too.
pub(super) fn with_turns<'a>(events: impl Iterator<Item = Event<'a>>) -> Vec<Event<'a>> {
    let mut out = Vec::new();
    for event in events {
        match event {
            Event::Text(text) if text.contains(TURNS) => {
                for part in text.split_inclusive(TURNS) {
                    let words = part.trim_end_matches(TURNS);
                    if !words.is_empty() {
                        out.push(Event::Text(words.to_string().into()));
                    }
                    let turn = part[words.len()..].chars().next();
                    out.extend(
                        match turn.and_then(|c| TURNS.iter().position(|t| *t == c)) {
                            Some(0) => Some(Event::End(TagEnd::Emphasis)),
                            Some(1) => Some(Event::End(TagEnd::Strong)),
                            Some(2) => Some(Event::Start(Tag::Emphasis)),
                            Some(3) => Some(Event::Start(Tag::Strong)),
                            _ => None,
                        },
                    );
                }
            }
            event => out.push(event),
        }
    }
    out
}

/// From one look to another. What was on goes off first, so that one is always
/// inside the other.
fn turns(was: crate::clean::Look, now: crate::clean::Look) -> String {
    if was == now {
        return String::new();
    }
    let on = [was[1], was[0], now[0], now[1]];
    let turns = [TURNS[1], TURNS[0], TURNS[2], TURNS[3]];
    let turns = turns.into_iter().zip(on);
    turns.filter(|(_, on)| *on).map(|(turn, _)| turn).collect()
}

/// The bytes of a line that Markdown takes for marks of italics or bold.
fn taken(line: &str) -> Vec<usize> {
    // Behind a word no sign starts anything else.
    let words = format!("x {line}");
    let mut out = Vec::new();
    for (event, range) in Parser::new(&words).into_offset_iter() {
        let n = match event {
            Event::Start(Tag::Emphasis) => 1,
            Event::Start(Tag::Strong) => 2,
            _ => continue,
        };
        out.extend((range.start..range.start + n).chain(range.end - n..range.end));
    }
    out.iter().map(|at| at - 2).collect()
}

/// A line that Markdown reads as the page does. Where it would take stars for
/// marks that are words on the page, they get a backslash. `more` says that
/// other lines of the paragraph have some too, which could be their other end.
/// With `turn`, a line it would misread has the page's italics and bold as turns.
pub(super) fn literal_marks(line: &str, at: crate::clean::At, more: bool, turn: bool) -> String {
    use crate::clean::{Kind, Line};

    if at.source || !line.contains(['*', '_', '`']) || crate::prose::is_scene_break(line) {
        return line.to_string();
    }
    let chars: Vec<char> = line.chars().collect();
    let mut signs = vec![false; chars.len()];
    // Backticks, and the next ones of the same number: code, which has no marks.
    let mut ticks = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let n = chars[i..].iter().take_while(|&&c| c == '`').count();
        if n > 0 {
            ticks.push((i, n));
        }
        i += n.max(1 + usize::from(chars[i] == '\\'));
    }
    let mut code = Vec::new();
    let mut k = 0;
    while let Some(&(from, n)) = ticks.get(k) {
        if let Some(next) = ticks[k + 1..].iter().position(|t| t.1 == n) {
            k += next + 1;
            code.push(from..ticks[k].0 + n);
        } else {
            signs[from..from + n].fill(more);
        }
        k += 1;
    }
    let coded = |at: usize| code.iter().any(|c| c.contains(&at));
    let taken: Vec<usize> = {
        let bytes = taken(line);
        let places = line.char_indices().enumerate();
        places
            .filter(|(_, (at, _))| bytes.contains(at))
            .map(|(i, _)| i)
            .collect()
    };
    let cells = Line::read(line, at).cells;
    let words: Vec<usize> = (cells.iter())
        .filter(|cell| {
            let whole = matches!(cell.kind, Kind::Cite | Kind::Footnote | Kind::Picture);
            // Behind a star and a space is a list, in Markdown only.
            let item = cell.from == 0 && chars.get(1) == Some(&' ');
            matches!(cell.c, '*' | '_')
                && cell.to == cell.from + 1
                && !(whole || item || coded(cell.from))
        })
        .map(|cell| cell.from)
        .collect();
    let mut misread = words.iter().any(|at| taken.contains(at));
    // The marks of the page, and what they turn on and off.
    let mut marks: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    if turn {
        let star = |at: &usize| matches!(chars[*at], '*' | '_');
        let first = cells.first().map_or(0, |cell| cell.from);
        let last = cells.last().map_or(0, |cell| cell.to);
        let starts = (0..first).rev().take_while(star).last().unwrap_or(first);
        let ends = (last..chars.len()).take_while(star).last();
        let plain = [false; 2];
        let mut all = vec![(
            starts..first,
            plain,
            cells.first().map_or(plain, |c| c.look),
        )];
        all.extend((cells.windows(2)).map(|c| (c[0].to..c[1].from, c[0].look, c[1].look)));
        let look = cells.last().map_or(plain, |c| c.look);
        all.push((last..ends.map_or(last, |at| at + 1), look, plain));
        // With a sign of a link among them, they stay as they are.
        if (all.iter()).all(|(run, was, now)| was == now || run.clone().all(|at| star(&at))) {
            let runs = all.into_iter().filter(|(run, ..)| {
                !run.is_empty() && !coded(run.start) && run.clone().all(|at| star(&at))
            });
            marks.extend(runs.map(|(run, was, now)| (run, turns(was, now))));
        }
        misread |= (marks.iter()).any(|(run, _)| run.clone().any(|at| !taken.contains(&at)));
    }
    for at in words {
        let letter = |at: Option<usize>| {
            at.and_then(|at| chars.get(at))
                .is_some_and(|c| c.is_alphanumeric())
        };
        let inside = || {
            let first = (0..=at).rev().take_while(|&i| chars[i] == '*').last();
            let last = (at..chars.len()).take_while(|&i| chars[i] == '*').last();
            first
                .zip(last)
                .is_some_and(|(first, last)| letter(first.checked_sub(1)) && letter(Some(last + 1)))
        };
        signs[at] = misread || more && inside();
    }
    let mut out = String::with_capacity(line.len());
    let mut marks = marks.iter().filter(|_| misread).peekable();
    for (i, c) in chars.into_iter().enumerate() {
        while marks.next_if(|(run, _)| run.end <= i).is_some() {}
        if let Some((run, turns)) = marks.peek()
            && run.contains(&i)
        {
            if run.start == i {
                out.push_str(turns);
            }
            continue;
        }
        if signs[i] {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Feed the Markdown adapters the same numbering as the page. The Markdown
/// parser would otherwise treat dates as list items and skip the next number
/// after a paragraph without a blank line.
pub(super) fn markdown_lists(source: &str) -> String {
    use crate::clean::{self, Block};

    let lines: Vec<_> = source.split('\n').collect();
    let at = clean::paragraphs(&lines);
    let lines: Vec<_> = (lines.iter().zip(&at))
        .map(|(line, at)| {
            let mut line = literal_marks(line, *at, true, true);
            if let (Block::Heading(_), sign) = at.kind(&line)
                && let Some(at) = closing_sign(&line).filter(|at| *at >= sign)
            {
                line.insert(at, '\\');
            }
            line
        })
        .collect();
    let lines: Vec<_> = lines.iter().map(String::as_str).collect();
    let mut out = String::with_capacity(source.len());
    let mut previous = None;
    let mut alternate = false;
    for (y, (&line, at)) in lines.iter().zip(at).enumerate() {
        let (block, sign) = at.kind(line);
        let current = match block {
            Block::Number(n) if Side::of(line).0 == Side::Left => Some(n),
            _ => None,
        };
        if y > 0 {
            out.push('\n');
            if !lines[y - 1].trim().is_empty()
                && !line.trim().is_empty()
                && !at.scan.is_continued()
                && previous.is_some() != current.is_some()
                && !at.source
            {
                out.push('\n');
            }
        }
        if let Some(n) = current {
            if previous.is_none() {
                alternate = false;
            } else if n == 1 {
                alternate = !alternate;
            }
            out.push_str(&line[..sign - 2]);
            out.push(if alternate { ')' } else { '.' });
            out.push_str(&line[sign - 1..]);
        } else if at.source {
            out.push_str(line);
        } else {
            // CommonMark treats two trailing spaces as a hard break. Only
            // a backslash has that meaning in the scene.
            let typed = line;
            let line = line.trim_end_matches(' ');
            let words = line.trim_start_matches(|c: char| c.is_whitespace() || c == '>');
            if let Some(dot) = super::md_number_escape(words) {
                let dot = line.len() - words.len() + dot;
                out.push_str(&line[..dot]);
                out.push('\\');
                out.push_str(&line[dot..]);
            } else {
                out.push_str(line);
            }
            if line.len() < typed.len() && crate::clean::goes_on(line, true) {
                // Without its spaces it would go on.
                out.push('\\');
            }
        }
        if !line.trim().is_empty() {
            previous = current;
        }
    }
    out
}

pub(super) fn with_scene<T>(
    source: &str,
    render: impl for<'a> FnOnce(&[Event<'a>], &HashMap<String, Vec<Event<'a>>>) -> Result<T>,
) -> Result<Option<T>> {
    if !source.contains("[^") {
        return Ok(None);
    }
    ensure!(
        source.len() <= 2 * 1024 * 1024 && source.matches("[^").count() <= 8192,
        "footnoted scene exceeds 2 MiB or 8192 markers; choose Markdown only"
    );
    let public = tidy(&notes::strip_notes(source));
    let public = literal_unclosed_fences(&public);
    let analysis = crate::footnotes::analyze_footnotes(&public);
    if analysis.references.is_empty() && analysis.definitions.is_empty() {
        return Ok(None);
    }
    ensure!(
        analysis.missing_definitions.is_empty() && analysis.duplicate_definitions.is_empty(),
        "resolve missing or duplicate scene footnotes before rich export; choose Markdown only to preserve source"
    );
    ensure!(
        analysis.unused_definitions.is_empty(),
        "unreferenced footnote definitions cannot become page footnotes; cite or remove them, or choose Markdown only"
    );
    ensure!(
        analysis
            .definitions
            .values()
            .all(|d| d.content.len() <= 64 * 1024),
        "footnote definition exceeds 64 KiB; choose Markdown only"
    );
    let mut definitions: HashMap<String, Vec<Event<'_>>> = HashMap::new();
    let mut body = Vec::new();
    let mut capture: Option<(String, Vec<Event<'_>>)> = None;
    // Recognize tables so the unsupported-structure branch refuses them
    // rather than emitting pipe-delimited text as a successful layout.
    let rendered = markdown_lists(&public);
    for event in with_turns(Parser::new_ext(
        &rendered,
        Options::ENABLE_FOOTNOTES | Options::ENABLE_TABLES,
    )) {
        match event {
            Event::Start(Tag::FootnoteDefinition(label)) => {
                ensure!(
                    capture.is_none(),
                    "nested footnote definition is not supported"
                );
                capture = Some((crate::footnotes::normalize(&label), Vec::new()));
            }
            Event::End(TagEnd::FootnoteDefinition) => {
                let (key, events) = capture
                    .take()
                    .ok_or_else(|| anyhow::anyhow!("footnote definition unavailable"))?;
                definitions.insert(key, events);
            }
            event => {
                if let Some((_, events)) = &mut capture {
                    events.push(event);
                } else {
                    body.push(event);
                }
            }
        }
    }
    Ok(Some(render(&body, &definitions)?))
}

/// The pictures a scene with footnotes shows, also in a quotation, as their
/// lines. What is wrong with the scene is said when it's written.
pub(super) fn pictures(source: &str) -> Vec<String> {
    if !source.contains("![") {
        return Vec::new();
    }
    let found = with_scene(source, |events, _| {
        let found = (0..events.len()).filter_map(|at| picture_at(events, at));
        Ok(found.map(|(line, _)| line).collect())
    });
    found.ok().flatten().unwrap_or_default()
}

/// The picture whose event is `at`, as its line, if it's all there is on that
/// line; and how many events come after this one before it ends.
pub(super) fn picture_at(events: &[Event<'_>], at: usize) -> Option<(String, usize)> {
    let Some(Event::Start(Tag::Image { dest_url, .. })) = events.get(at) else {
        return None;
    };
    let mut first = at;
    if at > 0
        && let Event::Text(prefix) = &events[at - 1]
        && Sign::take(prefix).is_some_and(|(sign, rest)| sign.mark.is_none() && rest.is_empty())
    {
        first -= 1;
    }
    let starts = first == 0
        || matches!(
            events[first - 1],
            Event::Start(Tag::Paragraph) | Event::SoftBreak
        );
    let mut words = String::new();
    let mut more = 0;
    for event in &events[at + 1..] {
        more += 1;
        match event {
            Event::Text(text) => words.push_str(text),
            Event::End(TagEnd::Image) => break,
            _ => return None,
        }
    }
    let ends = matches!(
        events.get(at + more + 1),
        None | Some(Event::End(TagEnd::Paragraph) | Event::SoftBreak)
    );
    let line = crate::pictures::line(&words, dest_url);
    (starts && ends && crate::pictures::alone(&line).is_some()).then_some((line, more))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r6_text_indented_picture_examples_keep_their_paths() {
        let source = "Example:\n\n    ![Mill](pictures/mill.png)\n\n![Actual](pictures/mill.png)";
        let expected =
            "Example:\n\n    ![Mill](pictures/mill.png)\n\n![Actual](../pictures/mill.png)";
        assert_eq!(markdown_beside_pictures(source), expected);
    }

    /// The letters of each paragraph, with the italics and bold of each.
    fn looks(events: &[Event<'_>]) -> Vec<Vec<(char, [bool; 2])>> {
        let mut out = vec![Vec::new()];
        let mut look = [0, 0];
        for event in events {
            match event {
                Event::Start(Tag::Emphasis) => look[0] += 1,
                Event::End(TagEnd::Emphasis) => look[0] -= 1,
                Event::Start(Tag::Strong) => look[1] += 1,
                Event::End(TagEnd::Strong) => look[1] -= 1,
                Event::Text(text) => {
                    let now = [look[0] > 0, look[1] > 0];
                    out.last_mut()
                        .unwrap()
                        .extend(text.chars().map(|c| (c, now)));
                }
                Event::SoftBreak | Event::End(TagEnd::Paragraph) => out.push(Vec::new()),
                Event::Start(Tag::Paragraph) | Event::FootnoteReference(_) => {}
                other => panic!("{other:?}"),
            }
        }
        out.retain(|line| !line.is_empty());
        out
    }

    /// Whatever stars and backticks somebody types, a scene with a footnote has
    /// the same letters in the same italics as the page shows.
    #[test]
    fn a_scene_with_a_footnote_reads_stars_as_the_page_does() {
        use crate::clean::Line;

        let parts = [
            "*", "*", "**", "_", " ", " ", "a", "Bo", "3", "“", "”", ",", ".", "-", "(", ")", "é",
        ];
        for seed in 0..20_000 {
            let mut dice = crate::dice::Dice::new(seed);
            let mut line = || {
                let mut line = String::from("x");
                for _ in 0..3 + dice.below(9) {
                    line.push_str(dice.pick::<&str>(&parts));
                }
                // One alone. Two are code.
                if dice.often(20) {
                    line.push('`');
                }
                line + "z"
            };
            let (one, two, note) = (line(), line(), line());
            let scene = format!("{one}\n\n{two}\n\nEnd.[^1]\n\n[^1]: {note}");
            let (body, notes) =
                with_scene(&scene, |body, notes| Ok((looks(body), looks(&notes["1"]))))
                    .unwrap()
                    .unwrap();
            for (line, got) in [(&one, &body[0]), (&two, &body[1]), (&note, &notes[0])] {
                // Nobody sees a sign or a space in italics.
                let plain = |(c, look): (char, [bool; 2])| match c.is_alphanumeric() {
                    true => (c, look),
                    false => (c, [false; 2]),
                };
                let cells = Line::read(line, crate::clean::At::default()).cells;
                let want: Vec<_> = cells.iter().map(|c| plain((c.c, c.look))).collect();
                let got: Vec<_> = got.iter().copied().map(plain).collect();
                assert_eq!(got, want, "{line:?} in {scene:?}, {seed}");
            }
        }
    }

    /// What the boxes of code in a scene hold, and then those in its notes.
    fn code(source: &str) -> Vec<String> {
        let found = with_scene(source, |body, notes| {
            let mut out: Vec<String> = Vec::new();
            for events in std::iter::once(body).chain(notes.values().map(Vec::as_slice)) {
                let mut inside = false;
                for event in events {
                    match event {
                        Event::Start(Tag::CodeBlock(_)) => {
                            inside = true;
                            out.push(String::new());
                        }
                        Event::End(TagEnd::CodeBlock) => inside = false,
                        Event::Text(text) if inside => {
                            out.last_mut().unwrap().push_str(text);
                        }
                        _ => {}
                    }
                }
            }
            Ok(out)
        });
        found.unwrap().unwrap()
    }

    #[test]
    fn code_keeps_its_signs_in_every_kind_of_box() {
        let held = "C:\\mill\\\n\n{.right}\n";
        let note = "\nNoted[^a].\n\n[^a]: A note.\n";
        for fence in ["```", "~~~", "~~~~~"] {
            let source = format!("{fence}\n{held}{fence}\n{note}");
            assert_eq!(code(&source), [held], "{fence}");
        }
        // Three of them inside four are words of the code.
        let source = format!("````\n```\n{held}````\n{note}");
        assert_eq!(code(&source), [format!("```\n{held}")]);
        // Four spaces and no fence.
        let source = format!("Before.\n\n    C:\\mill\\\n\n    {{.right}}\n{note}");
        assert_eq!(code(&source), [held]);
        // In a note.
        let source =
            "Noted[^a].\n\n[^a]: A note.\n\n    ~~~\n    C:\\mill\\\n\n    {.right}\n    ~~~\n";
        assert_eq!(code(source), [held]);
    }
}
