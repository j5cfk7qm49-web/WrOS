//! The front matter at the top of a file: `---`, lines of `key: value`, `---`.
//!
//! It's YAML, and other apps keep things of their own in it. Grimoire reads the
//! few keys it knows and changes only the *entry* it means to: a key at the
//! left edge with everything that hangs under it (a list, a text over several
//! lines). Every other line stays as it is, to the byte.

use std::ops::Range;

/// The front matter of a file and the text under it. A file without any is all
/// text; so is one whose first words stand between two rules.
pub(crate) fn split(raw: &str) -> (Option<&str>, &str) {
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next().filter(|l| is_rule(l)) else {
        return (None, text);
    };
    let mut at = first.len();
    for line in lines {
        if is_rule(line) {
            let front = &text[first.len()..at];
            if is_front_matter(front) {
                return (Some(front), &text[at + line.len()..]);
            }
            break;
        }
        at += line.len();
    }
    (None, text)
}

fn is_rule(line: &str) -> bool {
    line.trim_end_matches([' ', '\t', '\r', '\n']) == "---"
}

/// Is this a block of keys, or the first words of a story between two rules?
/// Every line has to be a key or belong to one. A key of several words
/// (`date created`) counts when the block has a key in small letters, so
/// `Ada Quill: Where were you?` stays on the page. One longer than most names
/// for a thing can be a sentence, so it takes a key that Grimoire knows.
fn is_front_matter(front: &str) -> bool {
    let (mut keys, mut words, mut small) = (0, false, false);
    let (mut long, mut known) = (false, false);
    for line in front.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if keys > 0 && hangs(line) {
            continue;
        }
        let Some((key, _)) = key_of(line) else {
            return false;
        };
        keys += 1;
        words |= !key
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'));
        small |= key.starts_with(char::is_lowercase);
        long |= key.split_whitespace().count() > 4;
        known |= matches!(key, "title" | "synopsis" | "aliases");
    }
    front.trim().is_empty() || keys > 0 && (!words || small) && (!long || known)
}

/// The key at the left edge of a line, and what stands after its colon.
fn key_of(line: &str) -> Option<(&str, &str)> {
    let ends = |rest: &str| rest.is_empty() || rest.starts_with(char::is_whitespace);
    if line.starts_with(['"', '\'']) {
        let end = quote_end(line)? - 1;
        let rest = line[end + 1..].trim_start().strip_prefix(':')?;
        return (end > 1 && ends(rest)).then_some((&line[1..end], rest));
    }
    if line.starts_with(char::is_whitespace)
        || line.starts_with([
            ',', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '%', '@', '`',
        ])
        || is_item(line)
    {
        return None;
    }
    let colon = line
        .match_indices(':')
        .map(|(i, _)| i)
        .find(|i| ends(&line[i + 1..]))?;
    let key = line[..colon].trim_end();
    (!key.is_empty()).then_some((key, &line[colon + 1..]))
}

/// Does this line belong to the key above it?
fn hangs(line: &str) -> bool {
    line.starts_with([' ', '\t', ']', '}']) && !line.trim().is_empty() || is_item(line)
}

fn is_item(line: &str) -> bool {
    line.trim_start()
        .strip_prefix('-')
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
}

struct Entry<'a> {
    /// What stands on the key's own line.
    value: &'a str,
    /// The remark after it, with the blank before the `#`.
    remark: &'a str,
    /// The lines that hang under it.
    under: &'a str,
    /// All of it, in the block.
    at: Range<usize>,
}

#[test]
fn r7_hashes_in_a_delayed_quoted_scalar_are_not_comments() {
    let front =
        "title:\n  # Keep this remark.\n  \"Room\n  #3\n  under stairs\"\nother: Still here\n";
    assert_eq!(get(front, "title").as_deref(), Some("Room #3 under stairs"));
    let changed = set(Some(front), "title", "A new title");
    assert!(changed.contains("# Keep this remark."));
    assert!(!changed.contains("#3"));
    assert_eq!(get(&changed, "other").as_deref(), Some("Still here"));
}

#[test]
fn r7_multiline_metadata_items_are_read_by_both_accessors() {
    let front = "aliases:\n  - Kae\n    the Ferryman\n  # Keep.\n  - \"Room\n    #3\"\n  - Lake\n";
    let items = ["Kae the Ferryman", "Room #3", "Lake"];
    assert_eq!(list(front, "aliases"), items);
    assert_eq!(
        get(front, "aliases").as_deref(),
        Some(items.join(", ").as_str())
    );
}

impl<'a> Entry<'a> {
    /// Whether each continuation line begins inside a quoted scalar.
    fn under_with_quotes(&self) -> impl Iterator<Item = (&'a str, bool)> + use<'a> {
        let mut quote = open_quote(self.value);
        let mut first = self.value.is_empty();
        let mut items = None;
        let mut item_waits = false;
        // A list in brackets can have a quote open in any of its items.
        let mut brackets = self.value.starts_with('[').then(Brackets::default);
        if let Some(list) = &mut brackets {
            list.read(self.value);
        }
        self.under.split_inclusive('\n').map(move |line| {
            if first && line.trim_start().starts_with('[') {
                brackets = Some(Brackets::default());
            }
            if let Some(list) = &mut brackets {
                let inside = list.quote.is_some();
                if inside || !line.trim_start().starts_with('#') {
                    list.read(line.trim());
                }
                first = false;
                return (line, inside);
            }
            let inside = quote.is_some();
            if let Some(q) = quote {
                if quote_close(line, q).is_some() {
                    quote = None;
                }
            } else {
                let text = line.trim();
                if !text.is_empty() && !text.starts_with('#') {
                    let indent = indentation(line);
                    if first && is_item(line) {
                        items = Some(indent);
                    }
                    if items == Some(indent) && is_item(line) {
                        let words = text[1..].trim();
                        item_waits = words.is_empty() || words.starts_with('#');
                        quote = open_quote(words);
                    } else if first || item_waits && items.is_some_and(|at| indent > at) {
                        item_waits = false;
                        quote = open_quote(text);
                    }
                    first = false;
                }
            }
            (line, inside)
        })
    }

    /// The sign of a text over several lines, and that text. It can also be
    /// the first thing under the key.
    fn block(&self) -> Option<(&'a str, &'a str)> {
        if !self.value.is_empty() {
            return is_block_sign(self.value).then_some((self.value, self.under));
        }
        let (line, below) = first_under(self.under)?;
        let sign = apart(line).0;
        is_block_sign(sign).then_some((sign, below))
    }

    /// The remark after a text in quotes or a list in brackets that ends on a
    /// line under the key.
    fn remark_under(&self) -> &'a str {
        let says = |line: &str| !line.trim().is_empty() && !line.trim_start().starts_with('#');
        let mut lines: Vec<_> = (self.under_with_quotes())
            .filter(|(line, quoted)| *quoted || says(line))
            .collect();
        let Some((last, quoted)) = lines.pop() else {
            return "";
        };
        let last = last.trim_end();
        let first = match self.value {
            "" => lines.first().map_or(last, |(line, _)| line).trim_start(),
            value => value,
        };
        let is_remark =
            |rest: &str| rest.starts_with([' ', '\t']) && rest.trim_start().starts_with('#');
        let end = match first.chars().next() {
            Some('[') => {
                let mut list = Brackets::default();
                if !self.value.is_empty() {
                    list.read(self.value);
                }
                lines.iter().for_each(|(line, _)| list.read(line.trim()));
                let mut ends = last.match_indices(']').map(|(i, _)| i + 1);
                ends.find(|&end| {
                    let mut list = list.clone();
                    is_remark(&last[end..]) && {
                        list.read(&last[..end]);
                        list.quote.is_none()
                    }
                })
            }
            Some(quote @ ('"' | '\'')) if quoted => quote_close(last, quote),
            Some('"' | '\'') if lines.is_empty() && self.value.is_empty() => {
                return apart(last).1;
            }
            _ => None,
        };
        end.map(|end| &last[end..])
            .filter(|rest| is_remark(rest))
            .unwrap_or("")
    }

    /// Comments interleaved with a value belong to the writer. A hash at
    /// the content indentation of a block scalar is instead part of its text.
    fn comments(&self) -> String {
        let block = self.block().map(|(sign, text)| {
            let from = self.under.len() - text.len();
            let words = from..from + block_words(sign, text).len();
            (words, block_indent(sign, text))
        });
        let mut at = 0;
        self.under_with_quotes()
            .filter(|(l, quoted)| {
                let inside = (block.as_ref())
                    .is_some_and(|(words, b)| words.contains(&at) && spaces(l) >= *b);
                at += l.len();
                !*quoted && l.trim_start().starts_with('#') && !inside
            })
            .map(|(line, _)| line)
            .collect()
    }
}

fn spaces(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// How far in the words of a text over several lines stand.
fn block_indent(sign: &str, text: &str) -> usize {
    sign.bytes()
        .find(|b| matches!(b, b'1'..=b'9'))
        .map(|b| usize::from(b - b'0'))
        .or_else(|| {
            text.lines()
                .find(|l| !l.trim().is_empty() && !l.starts_with('#'))
                .map(spaces)
        })
        .unwrap_or(1)
        .max(1)
}

/// The words of a text over several lines. A remark that stands further left
/// ends them, and what comes after it is remarks too.
fn block_words<'a>(sign: &str, text: &'a str) -> &'a str {
    let indent = block_indent(sign, text);
    let (mut at, mut end) = (0, None);
    for line in text.split_inclusive('\n') {
        let words = line.trim();
        if words.starts_with('#') {
            if spaces(line) < indent {
                end = end.or(Some(at));
            }
        } else if !words.is_empty() {
            end = None;
        }
        at += line.len();
    }
    &text[..end.unwrap_or(at)]
}

/// The first line that says something, and what is below it.
fn first_under(under: &str) -> Option<(&str, &str)> {
    let mut at = 0;
    under.split_inclusive('\n').find_map(|line| {
        at += line.len();
        let words = line.trim();
        (!words.is_empty() && !words.starts_with('#')).then(|| (line, &under[at..]))
    })
}

fn open_quote(text: &str) -> Option<char> {
    text.chars()
        .next()
        .filter(|c| matches!(*c, '"' | '\'') && quote_end(text).is_none())
}

fn indentation(text: &str) -> usize {
    text.len() - text.trim_start_matches([' ', '\t']).len()
}

/// The first entry for `key`. Blank lines and remarks after it aren't part of
/// it.
fn entry<'a>(front: &'a str, key: &str) -> Option<Entry<'a>> {
    let mut found: Option<(&str, usize, Range<usize>)> = None;
    let mut at = 0;
    for line in front.split_inclusive('\n') {
        let end = at + line.len();
        let text = line.trim_end_matches(['\r', '\n']);
        match &mut found {
            None => {
                if let Some((_, value)) = key_of(text).filter(|(k, _)| *k == key) {
                    found = Some((value, end, at..end));
                }
            }
            Some((.., whole)) if hangs(text) => whole.end = end,
            Some(_) if text.trim().is_empty() || text.starts_with('#') => {}
            Some(_) => break,
        }
        at = end;
    }
    let (value, below, at) = found?;
    let under = &front[below..at.end];
    let (value, mut remark) = apart(value);
    if value.is_empty() && remark.is_empty() {
        // The one of a block sign under its key.
        let sign = first_under(under).map(|(line, _)| apart(line.trim_end()));
        remark = sign
            .filter(|(s, _)| is_block_sign(s))
            .map_or("", |(_, r)| r);
    }
    let mut entry = Entry {
        value,
        remark,
        under,
        at,
    };
    if entry.remark.is_empty() && entry.block().is_none() {
        entry.remark = entry.remark_under();
    }
    Some(entry)
}

/// A value, and the remark after it: `"The Lamp" # for now`. A `#` after words
/// without quotes is the writer's own (`She counts to #3`).
fn apart(value: &str) -> (&str, &str) {
    let text = value.trim();
    let word = text.split([' ', '\t']).next().unwrap_or("");
    let end = if text.starts_with('#') {
        return ("", value.trim_end());
    } else if text.starts_with('[') {
        list_end(text)
    } else if is_block_sign(word) || is_yes_or_no(word) {
        Some(word.len())
    } else {
        quote_end(text)
    };
    let (value, rest) = text.split_at(end.unwrap_or(text.len()));
    if rest.starts_with([' ', '\t']) && rest.trim_start().starts_with('#') {
        (value, rest)
    } else {
        (text, "")
    }
}

/// Could another program read this as a number, a yes or nothing at all when
/// it stands there without quotes?
fn isnt_text(value: &str) -> bool {
    let digit = |s: &str| s.starts_with(|c: char| c.is_ascii_digit());
    matches!(
        value.to_ascii_lowercase().as_str(),
        "~" | "null" | ".inf" | ".nan"
    ) || is_yes_or_no(value)
        || digit(value)
        || value.starts_with('+')
        || value.strip_prefix('.').is_some_and(digit)
}

fn is_yes_or_no(word: &str) -> bool {
    let word = word.to_lowercase();
    ["true", "false", "yes", "no", "on", "off"].contains(&word.as_str())
}

/// The value of `key` as one line of text, or `None` when it has none. A text
/// over several lines is joined, a list has a comma between its items.
pub fn get(front: &str, key: &str) -> Option<String> {
    let entry = entry(front, key)?;
    let value = entry.value;
    let text = if let Some((sign, text)) = entry.block() {
        in_one(block_words(sign, text))
    } else if value.starts_with('[') {
        list_items(&entry).join(", ")
    } else if let Some(items) = items_under(&entry) {
        items.join(", ")
    } else {
        let text = joined(&entry);
        if text.starts_with('[') {
            list_items(&entry).join(", ")
        } else {
            unquote(&text)
        }
    };
    let text = one_line(&text);
    (!text.is_empty()).then_some(text)
}

/// Every item of a list, in either way of writing one. A plain text is a list
/// with commas in it.
pub(crate) fn list(front: &str, key: &str) -> Vec<String> {
    let Some(entry) = entry(front, key) else {
        return Vec::new();
    };
    list_items(&entry)
}

fn list_items(entry: &Entry<'_>) -> Vec<String> {
    if let Some(items) = items_under(entry) {
        return items;
    }
    let lines = || lines_of(entry);
    let mut text = if let Some((sign, text)) = entry.block() {
        in_one(block_words(sign, text))
    } else {
        joined(entry)
    };
    if text.starts_with('[') && lines().nth(1).is_some() {
        text = without_remarks(lines());
    }
    let items: Vec<String> = if text.starts_with('[') {
        let end = list_end(&text).map_or(text.len(), |end| end - 1);
        let items = commas(&text[1..end]).into_iter();
        items.map(|item| unquote(item.trim())).collect()
    } else {
        unquote(&text).split(',').map(str::to_owned).collect()
    };
    let items = items.iter().map(|item| one_line(item));
    items.filter(|item| !item.is_empty()).collect()
}

/// Where a list on one line ends: just after its `]`, but not one in quotes.
fn list_end(text: &str) -> Option<usize> {
    let mut at = 1;
    loop {
        let rest = &text[at..];
        at += rest.len() - rest.trim_start().len();
        at += quote_end(&text[at..]).unwrap_or(0);
        at += text[at..].find([',', ']'])? + 1;
        if text[..at].ends_with(']') {
            return Some(at);
        }
    }
}

/// `text` cut at its commas, but not at one inside quotes.
fn commas(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    loop {
        let gap = rest.len() - rest.trim_start().len();
        let past = gap + quote_end(&rest[gap..]).unwrap_or(0);
        let Some(comma) = rest[past..].find(',').map(|i| past + i) else {
            out.push(rest);
            return out;
        };
        out.push(&rest[..comma]);
        rest = &rest[comma + 1..];
    }
}

/// The lines under a key that say something: no blank ones, no remarks.
fn lines_under<'a>(entry: &Entry<'a>) -> impl Iterator<Item = &'a str> + use<'a> {
    entry
        .under_with_quotes()
        .map(|(line, quoted)| (line.trim(), quoted))
        .filter(|(line, quoted)| !line.is_empty() && (*quoted || !line.starts_with('#')))
        .map(|(line, _)| line)
}

fn items_under(entry: &Entry<'_>) -> Option<Vec<String>> {
    if !entry.value.is_empty() {
        return None;
    }
    let mut items = Vec::<String>::new();
    let mut at = None;
    for (line, quoted) in entry.under_with_quotes() {
        let words = line.trim();
        if words.is_empty() || !quoted && words.starts_with('#') {
            continue;
        }
        let indent = indentation(line);
        if !quoted && is_item(line) && at.is_none_or(|at| at == indent) {
            at = Some(indent);
            let value = words[1..].trim();
            items.push(if value.starts_with('#') {
                String::new()
            } else {
                value.to_owned()
            });
        } else {
            let last = items
                .last_mut()
                .filter(|_| quoted || at.is_some_and(|at| indent > at))?;
            if !last.is_empty() {
                last.push(' ');
            }
            last.push_str(words);
        }
    }
    at?;
    let items = items
        .into_iter()
        .map(|item| one_line(&unquote(&item)))
        .filter(|item| !item.is_empty())
        .collect();
    Some(items)
}

/// What's under `|` or `>`. All of it is text, whatever it starts with.
fn in_one(text: &str) -> String {
    let lines = text.lines().map(str::trim);
    lines
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn lines_of<'a>(entry: &Entry<'a>) -> impl Iterator<Item = &'a str> + use<'a> {
    std::iter::once(entry.value)
        .chain(lines_under(entry))
        .filter(|l| !l.is_empty())
}

fn joined(entry: &Entry) -> String {
    lines_of(entry).collect::<Vec<_>>().join(" ")
}

/// The lines of a list in brackets as one, without the remark that a line has
/// after its comma. A `#` after the words of an item is the writer's own, as in
/// [`apart`], unless they are in quotes.
fn without_remarks<'a>(lines: impl Iterator<Item = &'a str>) -> String {
    let mut list = Brackets::default();
    lines.for_each(|line| list.read(line));
    list.out
}

/// A list in brackets, read so far.
#[derive(Clone, Default)]
struct Brackets {
    out: String,
    /// The quote that is open.
    quote: Option<char>,
    /// Some of an item is there, and its quotes haven't closed.
    within: bool,
}

impl Brackets {
    fn read(&mut self, line: &str) {
        let out = &mut self.out;
        if !out.is_empty() {
            out.push(' ');
        }
        let mut letters = line.chars();
        while let Some(c) = letters.next() {
            match self.quote {
                Some(q) if c == q => {
                    self.quote = None;
                    self.within = false;
                }
                Some('"') if c == '\\' => {
                    out.push(c);
                    out.extend(letters.next());
                    continue;
                }
                Some(_) => {}
                None if !self.within && c == '#' && out.ends_with([' ', '\t']) => break,
                None if !self.within && matches!(c, '"' | '\'') => self.quote = Some(c),
                None if c == ',' || out.is_empty() => self.within = false,
                None => self.within |= !c.is_whitespace(),
            }
            out.push(c);
        }
    }
}

/// `|`, `>-`, `|2+`: the text of this key is on the lines under it.
fn is_block_sign(value: &str) -> bool {
    let rest = value.strip_prefix(['|', '>']);
    rest.is_some_and(|rest| rest.bytes().all(|b| matches!(b, b'+' | b'-' | b'0'..=b'9')))
}

/// Set `key: value`. The key's old entry is replaced where it stands, and a
/// remark after it stays; without one, the new one goes at the end.
pub fn set(front: Option<&str>, key: &str, value: &str) -> String {
    let front = front.unwrap_or("");
    let value = one_line(value);
    let remark = entry(front, key).is_some_and(|old| !old.remark.is_empty());
    let words = matches!(key, "title" | "status" | "pov" | "synopsis" | "aliases");
    let line = if remark && !is_yes_or_no(&value) || words && isnt_text(&value) {
        // Without quotes, the remark would be read as part of it, and `null`
        // or `1984` wouldn't be words.
        format!("{key}: {}", quoted(&value))
    } else if value.is_empty() {
        format!("{key}:")
    } else {
        format!("{key}: {}", written(&value))
    };
    put(front, key, &[line])
}

/// Set `key` to a list, the way Obsidian writes one: `- item` under the key. An
/// empty list takes the key out.
pub fn set_list(front: Option<&str>, key: &str, items: &[String]) -> String {
    let items = items.iter().map(|i| one_line(i)).filter(|i| !i.is_empty());
    let mut lines: Vec<String> = items
        .map(|i| {
            let item = if isnt_text(&i) {
                quoted(&i)
            } else {
                written(&i)
            };
            format!("  - {item}")
        })
        .collect();
    if !lines.is_empty() {
        lines.insert(0, format!("{key}:"));
    }
    put(front.unwrap_or(""), key, &lines)
}

/// `raw`, a whole file, with another title, and not one other byte changed.
/// `None` when it has no `title:`: then its file name is the name.
pub(crate) fn retitled(raw: &str, title: &str) -> Option<String> {
    in_file(raw, |front| {
        entry(front, "title")?;
        Some(put(front, "title", &[format!("title: {}", quoted(title))]))
    })
}

/// The `title:` entry of a whole file as it's written there, to the letter.
pub(crate) fn title_entry(raw: &str) -> Option<&str> {
    let front = split(raw).0?;
    entry(front, "title").map(|e| &front[e.at])
}

/// What a whole file says at its top besides its title, for the writer to read. A key with nothing
/// after it says nothing, and neither does the status every new scene has.
pub(crate) fn besides_title(raw: &str) -> Option<String> {
    let front = split(raw).0?;
    let rest = match entry(front, "title") {
        Some(title) => [
            &front[..title.at.start],
            &title.comments(),
            &front[title.at.end..],
        ]
        .concat(),
        None => front.to_string(),
    };
    let mut lines = rest.lines().peekable();
    let mut said = String::new();
    while let Some(line) = lines.next() {
        let bare = key_of(line).is_some_and(|(_, value)| value.trim().is_empty());
        if bare && !lines.peek().is_some_and(|next| hangs(next))
            || line.trim_end() == "status: draft"
        {
            continue;
        }
        said.push_str(line);
        said.push('\n');
    }
    let said = said.trim_end().trim_start_matches('\n');
    (!said.trim().is_empty()).then(|| said.to_string())
}

/// `raw` with its `title:` entry back as [`title_entry`] gave it.
pub(crate) fn with_title_entry(raw: &str, was: &str) -> Option<String> {
    in_file(raw, |front| {
        let now = entry(front, "title")?;
        let mut rest = &front[now.at.end..];
        let comments = entry(was, "title")?.comments();
        let inside = now.comments();
        let saved = comments.strip_prefix(&inside).unwrap_or(&comments);
        if let Some(after) = rest.strip_prefix(saved) {
            rest = after;
        }
        let extra = if comments.starts_with(&inside) {
            ""
        } else {
            &inside
        };
        Some([&front[..now.at.start], was, extra, rest].concat())
    })
}

fn in_file(raw: &str, change: impl FnOnce(&str) -> Option<String>) -> Option<String> {
    let (front, body) = split(raw);
    let front = front?;
    let below = raw.len() - body.len();
    // Between the block and the text there's only the closing rule.
    let rule = raw[..below].trim_end_matches(['\r', '\n']).rfind('\n')? + 1;
    let changed = change(front)?;
    Some([&raw[..rule - front.len()], &changed, &raw[rule..]].concat())
}

fn put(front: &str, key: &str, lines: &[String]) -> String {
    let eol = eol_of(front);
    let old = entry(front, key);
    let mut new = String::new();
    for (i, line) in lines.iter().enumerate() {
        new.push_str(line);
        if let Some(old) = old.as_ref().filter(|_| i == 0) {
            new.push_str(old.remark);
        }
        new.push_str(eol);
    }
    match old {
        Some(old) => [
            &front[..old.at.start],
            &new,
            &old.comments(),
            &front[old.at.end..],
        ]
        .concat(),
        None if front.is_empty() || front.ends_with('\n') => format!("{front}{new}"),
        None => format!("{front}{eol}{new}"),
    }
}

#[cfg(test)]
#[test]
fn a_block_sign_under_its_key_is_a_sign_too() {
    for remark in ["", "  # Keep this.\n"] {
        for sign in [">-", "|", "|2", ">- # as one line"] {
            let front = format!("title:\n{remark}  {sign}\n    The\n    # 3 Lamp\nother: x\n");
            let said = get(&front, "title");
            assert_eq!(said.as_deref(), Some("The # 3 Lamp"), "{front}");
            assert_eq!(list(&front, "title"), ["The # 3 Lamp"], "{front}");
            let changed = set(Some(&front), "title", "Oil");
            let want = match sign.split_once('#') {
                Some((_, said)) => format!("title: \"Oil\" #{said}\n"),
                None => "title: Oil\n".into(),
            };
            assert_eq!(changed, format!("{want}{remark}other: x\n"), "{front}");
        }
    }
    // In quotes, or after a word, it is one of the words.
    assert_eq!(get("title:\n  '>-'\n", "title").as_deref(), Some(">-"));
    assert_eq!(
        get("title:\n  Oil\n  >-\n", "title").as_deref(),
        Some("Oil >-")
    );
}

/// Only the status of the scene itself says nothing.
#[cfg(test)]
#[test]
fn words_that_look_like_the_first_status_are_read_too() {
    let raw = "---\ntitle: T\nsynopsis: |\n  status: draft\nstatus: draft\n---\nWords.\n";
    let said = besides_title(raw);
    assert_eq!(said.as_deref(), Some("synopsis: |\n  status: draft"));
}

#[cfg(test)]
#[test]
fn r6_hash_lines_inside_quoted_metadata_are_content() {
    for quote in ['\'', '"'] {
        let text = format!("title: {quote}Room\n  #3\n  under stairs{quote}\n  # Keep this.\n");
        assert_eq!(get(&text, "title").as_deref(), Some("Room #3 under stairs"));
        let new = set(Some(&text), "title", "Attic");
        assert!(!new.contains("#3"));
        assert!(new.contains("  # Keep this."));
    }
}

#[cfg(test)]
#[test]
fn r5_replacing_metadata_keeps_standalone_comments() {
    let before = "aliases:\r\n  - Reed\r\n# Keep this.\r\n  - Ash\r\n  # Keep this too.\r\n  - Snow\r\nstatus: draft\r\n";
    let after = set_list(Some(before), "aliases", &["Fog".into()]);
    assert_eq!(
        after,
        "aliases:\r\n  - Fog\r\n# Keep this.\r\n  # Keep this too.\r\nstatus: draft\r\n"
    );
    let block = "synopsis: |\n  # Part of the value.\n  Another line.\n# A comment.\n";
    assert_eq!(
        set(Some(block), "synopsis", "Fog"),
        "synopsis: Fog\n# A comment.\n"
    );
}

#[cfg(test)]
#[test]
fn words_are_written_as_yaml_strings_and_numbers_as_numbers() {
    for (key, value, line) in [
        ("synopsis", "null", "synopsis: \"null\"\n"),
        ("title", "1984", "title: \"1984\"\n"),
        ("pov", "No", "pov: \"No\"\n"),
        ("status", "~", "status: \"~\"\n"),
        ("pov", "Ada", "pov: Ada\n"),
        ("compile", "false", "compile: false\n"),
        ("target", "1200", "target: 1200\n"),
    ] {
        let front = set(None, key, value);
        assert_eq!(front, line);
        assert_eq!(get(&front, key).as_deref(), Some(value));
    }
}

#[cfg(test)]
#[test]
fn a_text_under_a_block_sign_is_a_list_without_the_sign() {
    for sign in [">-", ">", "|", "|-", "|2"] {
        let front = format!("aliases: {sign}\n  Wren, Ada\npov: Ada\n");
        assert_eq!(list(&front, "aliases"), ["Wren", "Ada"], "{sign}");
    }
}

#[cfg(test)]
#[test]
fn r5_aliases_are_written_as_yaml_strings() {
    let items = [
        "null", "True", "24", "0x12", "2.0", "1e3", ".inf", "~", "Fog",
    ];
    let front = set_list(None, "aliases", &items.map(String::from));
    assert_eq!(
        front,
        "aliases:\n  - \"null\"\n  - \"True\"\n  - \"24\"\n  - \"0x12\"\n  - \"2.0\"\n  - \"1e3\"\n  - \".inf\"\n  - \"~\"\n  - Fog\n"
    );
    assert_eq!(list(&front, "aliases"), items.map(String::from));
    assert_eq!(set(None, "compile", "false"), "compile: false\n");
}

/// The line ending `text` uses, judged by its first line: CRLF or LF.
pub(crate) fn eol_of(text: &str) -> &'static str {
    match text.find('\n') {
        Some(i) if text[..i].ends_with('\r') => "\r\n",
        _ => "\n",
    }
}

/// A name or a value is one line: a line break in it would end the entry, or
/// the whole block, and what follows would be lost or land in the prose.
pub(crate) fn one_line(text: &str) -> String {
    let breaks = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    if !text.contains(breaks) {
        return text.trim().to_string();
    }
    let parts = text.split(breaks).map(str::trim).filter(|p| !p.is_empty());
    parts.collect::<Vec<_>>().join(" ")
}

/// `value` as it goes after a colon: in quotes when YAML would read it as
/// something other than this text.
fn written(value: &str) -> String {
    let sign = value.starts_with([
        '"', '\'', '[', ']', '{', '}', ',', '-', '?', '&', '*', '!', '|', '>', '%', '@', '`',
    ]);
    if sign || value.contains([':', '#']) {
        quoted(value)
    } else {
        value.to_string()
    }
}

pub(crate) fn quoted(value: &str) -> String {
    let value = one_line(value).replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{value}\"")
}

/// Where the quoted text at the start of `s` ends: just after the quote that
/// closes it.
fn quote_end(s: &str) -> Option<usize> {
    let quote = s.chars().next().filter(|c| matches!(*c, '"' | '\''))?;
    quote_close(&s[1..], quote).map(|end| end + 1)
}

fn quote_close(s: &str, quote: char) -> Option<usize> {
    let mut letters = s.char_indices().peekable();
    while let Some((i, c)) = letters.next() {
        if c == '\\' && quote == '"' {
            letters.next();
        } else if c == quote {
            // Inside single quotes, two of them are one.
            if quote == '"' || letters.next_if(|(_, c)| *c == quote).is_none() {
                return Some(i + 1);
            }
        }
    }
    None
}

/// A value as written: a pair of quotes round it taken off, and a remark after
/// them; what the quotes needed (`\"`, `''`) put back. Quotes that belong to
/// the value itself stay.
fn unquote(value: &str) -> String {
    let Some(end) = quote_end(value) else {
        return value.to_string();
    };
    let after = &value[end..];
    if after.is_empty() || after.starts_with([' ', '\t']) && after.trim_start().starts_with('#') {
        return inside(&value[..end]);
    }
    // Typed by hand, with quotes in the quotes. `"Run," she said. "Now."` is
    // all the writer's own; `"The "Lamp""` has a pair round it.
    let own = value.starts_with('"') && after.starts_with(char::is_whitespace);
    if own || !value.ends_with(&value[..1]) {
        value.to_string()
    } else {
        inside(value)
    }
}

/// What's between a pair of quotes.
fn inside(quoted: &str) -> String {
    let text = &quoted[1..quoted.len() - 1];
    if quoted.starts_with('\'') {
        return text.replace("''", "'");
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('\\') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        if let Some((letter, len)) = by_number(rest) {
            out.push(letter);
            rest = &rest[len..];
        } else if rest.starts_with(['"', '\\', '/']) {
            out.push_str(&rest[..1]);
            rest = &rest[1..];
        } else {
            // A path typed by hand, or a title from an older Grimoire.
            out.push('\\');
        }
    }
    out + rest
}

/// `xE9`, `u2019`, `U0001F408` after a `\`: how some tools write a letter.
fn by_number(rest: &str) -> Option<(char, usize)> {
    let digits = match rest.as_bytes().first()? {
        b'x' => 2,
        b'u' => 4,
        b'U' => 8,
        _ => return None,
    };
    let hex = rest.get(1..=digits)?;
    let all = hex.bytes().all(|b| b.is_ascii_hexdigit());
    let letter = char::from_u32(u32::from_str_radix(hex, 16).ok()?)?;
    all.then_some((letter, 1 + digits))
}

#[cfg(test)]
mod tests {
    use super::{one_line, retitled, split, title_entry, with_title_entry};
    use crate::dice::{Dice, many};
    use crate::project::{
        Project, create, front_scalar, rename, set_front, set_front_list, split_frontmatter,
    };
    use std::fs;
    use std::path::PathBuf;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("grimoire-front-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("manuscript")).unwrap();
        d
    }

    #[test]
    fn a_key_under_another_key_is_not_the_scenes_own() {
        let front = "longform:\n  title: The Whole Book\n  compile: false\ntitle: Gravel\n";
        assert_eq!(front_scalar(front, "title").as_deref(), Some("Gravel"));
        assert_eq!(front_scalar(front, "compile"), None);

        let d = temp("nested");
        let scene = d.join("manuscript/01-Gravel.md");
        fs::write(&scene, format!("---\n{front}---\n\nThe lot was empty.\n")).unwrap();
        let p = Project::load(&d).unwrap();
        let n = p.nodes.iter().find(|n| n.path == scene).unwrap();
        assert!(n.compile, "another app's setting can't leave it out");
        assert_eq!(n.title, "Gravel");
        let to = rename(&scene, "The Lamp").unwrap();
        assert_eq!(
            fs::read_to_string(to).unwrap(),
            "---\nlongform:\n  title: The Whole Book\n  compile: false\n\
             title: \"The Lamp\"\n---\n\nThe lot was empty.\n"
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_value_over_several_lines_is_read_and_replaced_whole() {
        for (long, read) in [
            (
                "synopsis: |-\n  She walks to the door.\n\n  # It's locked.\n",
                "She walks to the door. # It's locked.",
            ),
            (
                "synopsis: >\n    She walks\n    to the door.\n",
                "She walks to the door.",
            ),
            (
                "synopsis: \"She walks\n  to the \\\"door\\\".\"\n",
                "She walks to the \"door\".",
            ),
            (
                "synopsis: She walks\n  to the door.\n",
                "She walks to the door.",
            ),
            (
                "synopsis:\n  She walks to the door.\n",
                "She walks to the door.",
            ),
            ("synopsis:\n  - Wren\n  - \"Ada\"\n", "Wren, Ada"),
            ("synopsis:\n- Wren\n- Ada\n", "Wren, Ada"),
        ] {
            for (before, after) in [("", ""), ("title: Gravel\n", "\n# mine\nstatus: draft\n")] {
                let front = format!("{before}{long}{after}");
                assert_eq!(
                    front_scalar(&front, "synopsis").as_deref(),
                    Some(read),
                    "{front}"
                );
                assert_eq!(
                    set_front(Some(&front), "synopsis", "He waits."),
                    format!("{before}synopsis: He waits.\n{after}"),
                    "{front}"
                );
                assert_eq!(
                    set_front_list(Some(&front), "synopsis", &["A".into()]),
                    format!("{before}synopsis:\n  - A\n{after}"),
                    "{front}"
                );
            }
        }
    }

    #[test]
    fn a_note_after_a_value_is_not_part_of_it() {
        let front = "title: \"The Lamp\" # a working title\ncompile: false # too early\n";
        assert_eq!(front_scalar(front, "title").as_deref(), Some("The Lamp"));
        let d = temp("remark");
        let scene = d.join("manuscript/01-Gravel.md");
        fs::write(&scene, format!("---\n{front}---\n\nWords.\n")).unwrap();
        let p = Project::load(&d).unwrap();
        let n = p.nodes.iter().find(|n| n.path == scene).unwrap();
        assert!(!n.compile, "it stays out of the book");
        // And it stays when the value changes.
        for (front, key, value, new) in [
            (
                "a: \"x\"  # why\nb: 1\n",
                "a",
                "y",
                "a: \"y\"  # why\nb: 1\n",
            ),
            ("a: 'x' # why\n", "a", "", "a: \"\" # why\n"),
            ("a: No # why\n", "a", "true", "a: true # why\n"),
            ("a: |- # why\n  x\n", "a", "y", "a: \"y\" # why\n"),
        ] {
            let out = set_front(Some(front), key, value);
            assert_eq!(out, new);
            assert_eq!(front_scalar(&out, key).unwrap_or_default(), value);
        }
        for front in ["a: # why\n  - Kae\n", "a: [Kae, \"]\"] # why\n"] {
            assert_eq!(super::list(front, "a")[0], "Kae");
            let out = set_front_list(Some(front), "a", &["Lot".into()]);
            assert_eq!(out, "a: # why\n  - Lot\n");
            assert_eq!(super::list(&out, "a"), ["Lot"]);
        }
        // A `#` in the writer's own words is theirs.
        let own = front_scalar("synopsis: She counts to #3 and stops\n", "synopsis");
        assert_eq!(own.as_deref(), Some("She counts to #3 and stops"));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_remark_in_a_list_over_several_lines_takes_no_name_with_it() {
        for front in [
            "aliases: [\n  Wren, # old name\n  Ada\n]\n",
            "aliases: [ # her names\n  Wren, # old, and new]\n  Ada\n]\n",
            "aliases:\n  [Wren, # old name\n  Ada]\n",
        ] {
            assert_eq!(super::list(front, "aliases"), ["Wren", "Ada"], "{front}");
        }
        // Not one in quotes, or in the words of a name.
        let front = "aliases: [\n  \"Ada # two\", # and, more\n  Room #3,\n  \
                     'It''s K' # last, for now\n]\n";
        assert_eq!(
            super::list(front, "aliases"),
            ["Ada # two", "Room #3", "It's K"]
        );
        assert_eq!(super::list("a: [Wren, #ada]\n", "a"), ["Wren", "#ada"]);
    }

    #[test]
    fn keys_of_other_apps_keep_the_front_matter_out_of_the_prose() {
        for front in [
            "date created: Sunday, December 20th 2026, 9:10:11 pm\n",
            "title: Gravel\nDate Created: Sunday\n",
            "\"title\": Gravel\n",
            "title : Gravel\n",
            "tags: [\n  lot,\n]\n",
            "aliases:\n-\n- Lot\n",
            "see https://example.org: yes\n",
        ] {
            let raw = format!("---\n{front}---\n\nThe lot was empty.\n");
            assert_eq!(
                split_frontmatter(&raw),
                (Some(front.to_string()), "The lot was empty.\n".into())
            );
            let spaced = format!("--- \n{front}---\t\nThe lot was empty.\n");
            assert_eq!(split_frontmatter(&spaced).0.as_deref(), Some(front));
        }
        assert_eq!(
            front_scalar("\"title\": Gravel\n", "title").as_deref(),
            Some("Gravel")
        );
        assert_eq!(
            set_front(Some("title : Gravel\n"), "title", "A"),
            "title: A\n"
        );
        // Another app can have a long name for a thing.
        let raw = "---\ntitle: Old\ndate of the last edit: Today\n---\nThe lot was empty.\n";
        assert_eq!(
            split_frontmatter(raw).1,
            "The lot was empty.\n",
            "the title says what it is"
        );
        assert_eq!(
            super::get(split(raw).0.unwrap(), "title"),
            Some("Old".into())
        );
        // Prose between two rules is the story.
        for prose in [
            "Ada Quill: Where were you?\nWren: Here.\n",
            "the thing she kept asking herself was this: why now?\n",
            "home: that was the word.\nand it came back to her at night: home.\n",
            "- a list\n",
            "He left: \"Run.\"\n",
        ] {
            let raw = format!("---\n{prose}---\nThe lot was empty.\n");
            assert_eq!(split_frontmatter(&raw), (None, raw.clone()), "{prose}");
        }
    }

    #[test]
    fn a_line_break_in_a_value_cannot_break_the_block() {
        for value in [
            "one\n---\ntwo",
            "one\r\n---\r\ntwo",
            "one\r---\rtwo",
            "one\u{2028}---\u{85}two",
        ] {
            let front = set_front(Some("title: Gravel\n"), "synopsis", value);
            assert_eq!(front, "title: Gravel\nsynopsis: one --- two\n");
            let list = set_front_list(None, "aliases", &[value.into()]);
            assert_eq!(list, "aliases:\n  - one --- two\n");
        }
        let d = temp("breaks");
        let ms = d.join("manuscript");
        let scene = create(&ms, "The\nLamp\n---\nOut", false).unwrap();
        let raw = fs::read_to_string(&scene).unwrap();
        assert_eq!(
            raw,
            "---\ntitle: \"The Lamp --- Out\"\npov:\nstatus: draft\nsynopsis:\n---\n\n"
        );
        let scene = rename(&scene, "Two\nLines").unwrap();
        let raw = fs::read_to_string(&scene).unwrap();
        assert!(raw.starts_with("---\ntitle: \"Two Lines\"\npov:"), "{raw}");
        let part = create(&ms, "Part\nTwo", true).unwrap();
        assert_eq!(crate::titles::of_folder(&part), "Part Two");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_value_that_starts_with_a_sign_is_quoted() {
        for value in [
            ", she said",
            "] x",
            "} x",
            "? why",
            "[a, b]",
            "- no",
            "...and then",
            "\"Run\" she said",
        ] {
            let front = set_front(None, "synopsis", value);
            assert_eq!(front_scalar(&front, "synopsis").as_deref(), Some(value));
            let plain = value.starts_with('.');
            assert_eq!(front.starts_with("synopsis: \""), !plain, "{front}");
            let list = set_front_list(None, "aliases", &[value.into()]);
            assert_eq!(list.starts_with("aliases:\n  - \""), !plain, "{list}");
            assert_eq!(crate::codex::aliases(&list), [value]);
        }
        assert_eq!(
            crate::codex::aliases("aliases: [\"Kae, the Ferryman\", 'It''s K', Wren]\n"),
            ["Kae, the Ferryman", "It's K", "Wren"]
        );
        // Some tools put one before every slash.
        assert_eq!(
            front_scalar("title: \"AC\\/DC\"\n", "title").as_deref(),
            Some("AC/DC")
        );
        assert_eq!(
            front_scalar("title: \"Caf\\xE9 \\u2019 C:\\new\\ux\"\n", "title").as_deref(),
            Some("Café ’ C:\\new\\ux")
        );
    }

    #[test]
    fn a_rename_leaves_every_other_byte_alone() {
        let d = temp("bytes");
        let scene = d.join("manuscript/01-Gravel.md");
        for (raw, renamed) in [
            (
                "\u{feff}---\r\n# mine\r\ntitle: 'Gravel'\r\ntags:\r\n  - a\n---\r\nThe lot.\n\n\n",
                "\u{feff}---\r\n# mine\r\ntitle: \"The Lamp\"\r\ntags:\r\n  - a\n---\r\nThe lot.\n\n\n",
            ),
            (
                "---\ntitle: >-\n  Gravel\n  Lot\n\npov:   Wren  \n---\n\n\n\n  The lot.",
                "---\ntitle: \"The Lamp\"\n\npov:   Wren  \n---\n\n\n\n  The lot.",
            ),
            ("The lot.\n\n---\n", "The lot.\n\n---\n"),
        ] {
            fs::write(&scene, raw).unwrap();
            let to = rename(&scene, "The Lamp").unwrap();
            assert_eq!(fs::read_to_string(&to).unwrap(), renamed);
            fs::rename(&to, &scene).unwrap();
        }
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_scene_that_starts_with_two_rules_keeps_its_first_words() {
        let d = temp("rules");
        let scene = d.join("manuscript/01-Gravel.md");
        fs::write(&scene, "The lot was empty.\n").unwrap();
        let mut p = Project::load(&d).unwrap();
        let i = p.nodes.iter().position(|n| n.path == scene).unwrap();
        p.nodes[i].body = "---\nNote: he never came back.\n---\n\nThe lot was empty.\n".into();
        p.nodes[i].dirty = true;
        assert_eq!(p.save_dirty().saved.len(), 1);
        let p = Project::load(&d).unwrap();
        let n = p.nodes.iter().find(|n| n.path == scene).unwrap();
        assert!(n.body.contains("Note: he never came back."), "{}", n.body);
        assert_eq!(n.front, None);
        fs::remove_dir_all(&d).unwrap();
    }

    /// One key with what hangs under it, or lines that belong to no key.
    fn some_entry(d: &mut Dice) -> (Option<&'static str>, String) {
        let key = *d.pick(&["title", "pov", "aliases", "date created", "x-1", "ämne"]);
        let long = |d: &mut Dice, sign: &str| {
            let mut text = sign.to_string();
            for _ in 0..1 + d.below(4) {
                let line = *d.pick(&[
                    "  title: no\n",
                    "\tShe waits.\n",
                    "\n  # hers\n",
                    "  - one\n",
                    "    \u{201c}Run.\u{201d}\n",
                    "   \n  pov: no\n",
                ]);
                text.push_str(line);
            }
            text
        };
        let text = match d.below(9) {
            0 => return (None, "# title: a remark\n".into()),
            1 => return (None, d.pick(&["\n", "  \n", "\n\n"]).to_string()),
            2 => long(d, " |-\n"),
            3 => long(d, " >\n"),
            4 => long(d, "\n"),
            5 => "\n  - Wren\n- \"Ada: Q\"\n-\n".into(),
            6 => d
                .pick(&[
                    " [Wren,\n  \"Ada, Q\"\n]\n",
                    " [Wren, ']'] # why\n",
                    " # why\n  - one\n",
                ])
                .to_string(),
            7 => " \"She \\\"waits\\\" \\\\\" # why\n".into(),
            _ => d
                .pick(&[
                    "\n",
                    " Wren\n",
                    " no # why\n",
                    "   'It''s'  \n",
                    " a: b # c\n",
                    " \"\n",
                ])
                .to_string(),
        };
        (Some(key), format!("{key}:{text}"))
    }

    #[test]
    fn whatever_changes_every_other_line_stays() {
        const BODIES: [&str; 5] = [
            "",
            "Words.\n",
            "\n\n---\ntitle: no\n---\n",
            "---",
            "\u{feff}x",
        ];
        many(3_000, |seed, d| {
            let entries: Vec<_> = (0..1 + d.below(7)).map(|_| some_entry(d)).collect();
            let eol = if d.often(30) { "\r\n" } else { "\n" };
            let whole = |entries: &[(Option<&str>, String)]| -> String {
                let text = entries.iter().map(|(_, t)| t.as_str());
                text.collect::<String>().replace('\n', eol)
            };
            let front = whole(&entries);
            let body = *d.pick(&BODIES);
            let raw = format!("---{eol}{front}---{eol}{body}");
            let (read, below) = split(&raw);
            if !front.trim().is_empty() && !entries.iter().any(|(k, _)| k.is_some()) {
                assert_eq!((read, below), (None, raw.as_str()), "seed {seed}");
                return;
            }
            assert_eq!((read, below), (Some(front.as_str()), body), "seed {seed}");

            // A new title, and the old one back.
            if let Some(entry) = title_entry(&raw) {
                let entry = entry.to_string();
                let new = retitled(&raw, "The \"Lamp\": 2").unwrap();
                let old = with_title_entry(&new, &entry).unwrap();
                assert_eq!(old, raw, "seed {seed}");
            }
            for _ in 0..12 {
                let key = *d.pick(&["title", "pov", "aliases", "date created", "new"]);
                let mut value = String::new();
                for _ in 0..d.below(6) {
                    value.push_str(d.pick(&[
                        "Wren", " ", ": ", "#", "\"", "'", "\\", "- ", "\n---\n", "[", ",", "\t",
                        "é", "|", ">", "\r", "xE9", "?", "}",
                    ]));
                }
                let at = entries.iter().position(|(k, _)| *k == Some(key));
                let before = whole(&entries[..at.unwrap_or(entries.len())]);
                let after = at.map(|i| whole(&entries[i + 1..])).unwrap_or_default();
                let list = d.often(30);
                let new = if list {
                    set_front_list(Some(&front), key, &[value.clone(), "Ada".into()])
                } else {
                    set_front(Some(&front), key, &value)
                };
                let told = format!("seed {seed}, {key} = {value:?} in {front:?}: {new:?}");
                assert!(new.starts_with(&before) && new.ends_with(&after), "{told}");
                let mine = &new[before.len()..new.len() - after.len()];
                assert!(mine.starts_with(key) && mine.ends_with(eol), "{told}");
                let was = &front[before.len()..front.len() - after.len()];
                assert_eq!(was.contains("# why"), mine.contains("# why"), "{told}");
                let said = one_line(&value);
                if list {
                    let mut names = vec![said, "Ada".to_string()];
                    names.retain(|n| !n.is_empty());
                    assert_eq!(super::list(&new, key), names, "{told}");
                } else {
                    let read = front_scalar(&new, key).unwrap_or_default();
                    assert_eq!(read, said, "{told}");
                }
                let raw = format!("---{eol}{new}---{eol}{body}");
                assert_eq!(split(&raw), (Some(new.as_str()), body), "{told}");
            }
        });
    }

    #[test]
    fn any_file_at_all_comes_apart_and_goes_together() {
        many(30_000, |seed, d| {
            let mut raw = String::from(*d.pick(&["", "", "", "\u{feff}"]));
            raw.push_str(d.pick(&["---\n", "---\n", "---\r\n", "--- \n", "--\n", ""]));
            for _ in 0..d.below(14) {
                raw.push_str(d.pick(&[
                    "---",
                    "\n",
                    "\n",
                    "\n",
                    "\r\n",
                    "\r",
                    "title",
                    "title: ",
                    ":",
                    ": ",
                    "\"",
                    "'",
                    "|",
                    ">",
                    " ",
                    "  ",
                    "\t",
                    "- ",
                    "-",
                    "#",
                    " # ",
                    "[",
                    "]",
                    ",",
                    "é",
                    "\\",
                    "\\u",
                    "2019",
                    "\u{a0}",
                    "Ada",
                    "compile: no",
                ]));
            }
            let (front, body) = split(&raw);
            assert!(raw.ends_with(body), "seed {seed}: {raw:?}");
            let Some(front) = front else {
                assert_eq!(body, raw.trim_start_matches('\u{feff}'), "seed {seed}");
                return;
            };
            assert!(raw.contains(&format!("\n{front}---")), "seed {seed}");
            for key in ["title", "Ada", "compile", "new"] {
                front_scalar(front, key);
                super::list(front, key);
                let new = set_front(Some(front), key, "Lamp: \"2\"");
                assert_eq!(
                    front_scalar(&new, key).as_deref(),
                    Some("Lamp: \"2\""),
                    "seed {seed}: {raw:?}"
                );
                let again = format!("---\n{new}---\n{body}");
                assert_eq!(split(&again), (Some(new.as_str()), body), "seed {seed}");
            }
            if let Some(entry) = title_entry(&raw) {
                let entry = entry.to_string();
                let new = retitled(&raw, "Lamp").unwrap();
                assert_eq!(
                    front_scalar(split(&new).0.unwrap(), "title").as_deref(),
                    Some("Lamp")
                );
                assert_eq!(with_title_entry(&new, &entry).unwrap(), raw, "seed {seed}");
            }
        });
    }
}

#[cfg(test)]
mod r2_tests {
    use super::*;

    #[test]
    fn r8_a_quoted_key_can_have_a_quote_in_it() {
        for key in ["'writer''s note'", "\"the \\\"old\\\" name\""] {
            let text = format!("---\ntitle: Salt\n{key}: private\n---\n\nWords.\n");
            let (front, body) = split(&text);
            assert_eq!(get(front.unwrap(), "title").as_deref(), Some("Salt"));
            assert_eq!(body.trim(), "Words.", "{key}");
        }
    }

    #[test]
    fn r8_a_list_in_brackets_can_start_below_its_key() {
        for front in [
            "pov:\n  [Wren, Ada]\n",
            "pov:\n  # Who tells it.\n  [Wren,\n   Ada]\n",
        ] {
            assert_eq!(list(front, "pov"), ["Wren", "Ada"]);
            assert_eq!(get(front, "pov").as_deref(), Some("Wren, Ada"));
        }
    }

    #[test]
    fn r8_a_hash_in_a_quoted_item_of_a_list_in_brackets_is_text() {
        for front in [
            "aliases: [\"Room\n  #3\n  under stairs\", Lake]\nother: Here\n",
            "aliases:\n  [\"Room\n  #3\n  under stairs\", Lake]\nother: Here\n",
            "aliases: [Lake, 'Room\n  #3\n  under stairs']\nother: Here\n",
        ] {
            let mut items = list(front, "aliases");
            items.sort();
            assert_eq!(items, ["Lake", "Room #3 under stairs"], "{front}");
            assert!(
                get(front, "aliases").unwrap().contains("Room #3 under"),
                "{front}"
            );
            let now = set(Some(front), "aliases", "Cellar");
            assert!(!now.contains("#3"), "{now}");
            assert_eq!(get(&now, "other").as_deref(), Some("Here"));
        }
        // A remark between the items is still one.
        let front = "aliases: [\"Room\",\n  # the old name\n  Lake]\n";
        assert_eq!(list(front, "aliases"), ["Room", "Lake"]);
        assert!(set(Some(front), "aliases", "Cellar").contains("# the old name"));
    }

    #[test]
    fn r4_inline_and_block_lists_supply_the_same_metadata() {
        let inline = "pov: [Wren, 'Ada, the elder'] # mine\n";
        let block = "pov:\n  - Wren\n  - 'Ada, the elder'\n";
        assert_eq!(get(inline, "pov"), get(block, "pov"));
        assert_eq!(get(inline, "pov").as_deref(), Some("Wren, Ada, the elder"));
    }

    /// The first remark that stands further left ends a text over several
    /// lines. What follows can stand anywhere.
    #[test]
    fn remarks_below_a_text_over_several_lines_are_no_part_of_it() {
        for (front, says, stays) in [
            (
                "synopsis: |\n  She waits.\n # One.\nstatus: draft\n",
                "She waits.",
                " # One.\n",
            ),
            (
                "synopsis: |\n  She waits.\n# One.\n  # Two.\nstatus: draft\n",
                "She waits.",
                "# One.\n  # Two.\n",
            ),
            (
                "synopsis:\n  >-\n    She waits.\n\n   # One.\n     # Two.\nstatus: draft\n",
                "She waits.",
                "   # One.\n     # Two.\n",
            ),
            // These are words.
            (
                "synopsis: |\n  She waits.\n  # One.\n  Still.\nstatus: draft\n",
                "She waits. # One. Still.",
                "",
            ),
            (
                "synopsis: |2\n    She waits.\n  # One.\nstatus: draft\n",
                "She waits. # One.",
                "",
            ),
        ] {
            assert_eq!(get(front, "synopsis").as_deref(), Some(says), "{front}");
            let now = set(Some(front), "synopsis", "Oil");
            let want = format!("synopsis: Oil\n{stays}status: draft\n");
            assert_eq!(now, want, "{front}");
        }
    }

    #[test]
    fn a_remark_after_a_value_over_several_lines_stays() {
        for value in [
            "title: \"The\n  Lamp\" # Keep this.\n",
            "title: 'The\n  #3 Lamp' # Keep this.\n",
            "title:\n  \"The Lamp\" # Keep this.\n",
            "title:\n  \"The\n  Lamp\" # Keep this.\n",
            "title: [The,\n  \"#3 ] # no\", Lamp] # Keep this.\n",
            "title:\n  [The, Lamp] # Keep this.\n",
        ] {
            let now = set(Some(&format!("{value}status: draft\n")), "title", "Oil");
            assert_eq!(
                now, "title: \"Oil\" # Keep this.\nstatus: draft\n",
                "{value}"
            );
        }
        // These belong to the words, or to an item that goes.
        for value in [
            "title: The\n  Lamp # 3\n",
            "title: \"The\n  Lamp\"\n",
            "title:\n  - \"The\n    Lamp\" # Gone.\n",
        ] {
            let now = set(Some(&format!("{value}status: draft\n")), "title", "Oil");
            assert_eq!(now, "title: Oil\nstatus: draft\n", "{value}");
        }
    }

    #[test]
    fn r2_a_remark_on_an_empty_title_stays() {
        assert!(
            set(Some("title: # working title\n"), "title", "Tide").contains(" # working title")
        );
    }
}
