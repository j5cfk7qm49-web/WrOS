//! Bringing in a draft written somewhere else — a Word file, Markdown or plain
//! text — as a new book, split into parts, chapters and scenes at its
//! headings and scene breaks. Nothing is dropped: every word of the draft
//! lands in a scene, and the scene files are ordinary Markdown.

mod footnotes;
mod word;

use crate::export::to_roman;
use crate::notes::count_words;
use crate::project::{PART_WORDS, Shape, ShapeChapter, ShapePart, ShapeScene};
use crate::prose::{heading as heading_line, inline, is_scene_break, plain, written};
use anyhow::{Context, Result, bail, ensure};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;

/// The kinds of file a draft can be, by extension.
pub const KINDS: &[&str] = &["docx", "md", "markdown", "txt", "text"];

/// Whether `path` looks like a draft Grimoire can bring in.
pub fn is_draft(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| KINDS.contains(&e.to_lowercase().as_str()))
}

/// A draft, read and split up, ready to become a book.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    /// From the file itself (a Word title, Markdown frontmatter, a lone top
    /// heading), or the file's name.
    pub title: String,
    pub shape: Shape,
    /// What came before the first chapter in a draft that has chapters: a
    /// title page, a contents list, the author's address. Kept, in Notes,
    /// rather than made into a chapter nobody wrote.
    pub before: String,
}

impl Draft {
    pub fn chapters(&self) -> usize {
        self.shape.parts.iter().map(|p| p.chapters.len()).sum()
    }

    pub fn scenes(&self) -> usize {
        self.shape
            .parts
            .iter()
            .flat_map(|p| &p.chapters)
            .map(|c| c.scenes.len())
            .sum()
    }

    pub fn words(&self) -> usize {
        count_words(&self.before) + self.manuscript_words()
    }

    /// The words that went into the manuscript itself.
    pub fn manuscript_words(&self) -> usize {
        self.shape
            .parts
            .iter()
            .flat_map(|p| &p.chapters)
            .flat_map(|c| &c.scenes)
            .map(|s| count_words(&s.body))
            .sum()
    }
}

/// One paragraph-level piece of the draft.
#[derive(Debug, Clone, PartialEq)]
enum Block {
    /// A heading the file marks as one (`#`, a Word heading style), by level.
    Heading(u8, String),
    /// The book's own title (Word's Title style).
    Title(String),
    /// `***`, `* * *`, `#`, `~`, `§`, `⁂`: the end of a scene.
    Break,
    Para(String),
    /// Literal Markdown source or a footnote, never a candidate for the outline.
    Code(String),
    /// A Word paragraph and the actual references in it.
    Noted(String, Vec<String>),
    /// References or comments attached to a Word heading.
    HeadingNote(String, Vec<String>),
}

/// The words of the footnotes in a Word file, by label.
type Notes = HashMap<String, String>;

/// The paragraphs of the scene that is being read.
#[derive(Default)]
struct DraftText {
    paragraphs: Vec<String>,
    references: Vec<String>,
}

impl DraftText {
    /// This scene's text, with the notes it refers to. A note is written again in every scene that
    /// has it, so one long note could fill the laptop: `written` counts everything written so far.
    fn take(&mut self, notes: &Notes, written: &mut usize) -> Result<String> {
        let mut text = self.paragraphs.join("\n\n");
        self.paragraphs.clear();
        within_limit(written, text.len())?;
        let mut seen = HashSet::new();
        for label in self.references.drain(..) {
            let Some((label, note)) = notes.get_key_value(&label) else {
                continue;
            };
            if !seen.insert(label) {
                continue;
            }
            let start = format!("\n\n[^{label}]: ");
            let mut lines = note.lines();
            let first = lines.next().unwrap_or_default();
            // A line after the first gains a break, and four spaces unless it's empty.
            let rest: usize = lines
                .clone()
                .map(|line| line.len() + if line.is_empty() { 1 } else { 5 })
                .sum();
            within_limit(written, start.len() + first.len() + rest)?;
            text.push_str(&start);
            text.push_str(first);
            for line in lines {
                text.push('\n');
                if !line.is_empty() {
                    text.push_str("    ");
                    text.push_str(line);
                }
            }
        }
        Ok(text)
    }
}

// A draft can come from anyone, and a Word file is a zip: a small one can unpack to more than the
// laptop holds. These are far past any real draft.
const MAX_DRAFT_BYTES: u64 = 64 * 1024 * 1024;
const MAX_SCENES: usize = 10_000;

/// All of `from`, or an error once it passes the limit, however long it claimed to be.
fn read_limited(from: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    from.take(MAX_DRAFT_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_DRAFT_BYTES,
        "this draft's file is larger than 64 MB inside, too much to bring in as one project"
    );
    Ok(bytes)
}

/// Add to a running total of the draft's text, or an error once there is too much.
fn within_limit(total: &mut usize, bytes: usize) -> Result<()> {
    *total += bytes;
    ensure!(
        *total as u64 <= MAX_DRAFT_BYTES,
        "this draft has more than 64 MB of text, too much to bring in as one project"
    );
    Ok(())
}

/// Read the draft at `path`.
pub fn read(path: &Path) -> Result<Draft> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    // What a Markdown draft says at its very top, besides its title.
    let mut top = None;
    let (blocks, front_title, notes) = match ext.as_str() {
        "docx" => {
            let (blocks, notes) = word::blocks(path)?;
            (blocks, None, notes)
        }
        "md" | "markdown" | "txt" | "text" => {
            let raw = std::fs::File::open(path)
                .map_err(anyhow::Error::from)
                .and_then(read_limited)
                .with_context(|| format!("reading {}", path.display()))?;
            // Old Macs ended a line with `\r`. Two more signs for a line's
            // and a paragraph's end come from page-layout programs.
            let text = decode(&raw)
                .replace("\r\n", "\n")
                .replace(['\r', '\u{2028}'], "\n")
                .replace('\u{2029}', "\n\n");
            let (front, body) = split_frontmatter(&text);
            top = crate::front::besides_title(&text);
            (text_blocks(body, ext.starts_with('m')), front, Notes::new())
        }
        _ => {
            bail!("Grimoire can bring in a Word file (.docx), Markdown (.md) or plain text (.txt)")
        }
    };
    // "wolf_winter.docx" is "Wolf Winter".
    let fallback = path
        .file_stem()
        .map(|s| {
            s.to_string_lossy()
                .replace(['_', '-'], " ")
                .trim()
                .to_string()
        })
        .filter(|s| !s.is_empty())
        .map(|s| {
            if s.chars().any(char::is_uppercase) {
                s
            } else {
                s.split(' ')
                    .map(|w| {
                        let mut c = w.chars();
                        c.next()
                            .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                            .unwrap_or_default()
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            }
        })
        .unwrap_or_else(|| "Untitled".into());
    let mut draft = build(blocks, front_title, fallback, &notes)?;
    if ext.starts_with('m') {
        footnotes::go_with_their_scenes(&mut draft)?;
    }
    if draft.words() == 0 {
        bail!("there are no words in {} to bring in", path.display());
    }
    if let Some(top) = top {
        draft.before = format!("{top}\n\n{}", draft.before);
    }
    ensure!(
        draft.shape.parts.len() <= MAX_SCENES,
        "{} splits into more than 10,000 parts, too many for one project",
        path.display()
    );
    ensure!(
        draft.scenes() <= MAX_SCENES && draft.chapters() <= MAX_SCENES,
        "{} splits into more than 10,000 chapters or scenes, too many for one project",
        path.display()
    );
    Ok(draft)
}

/// Make the book at `root` from `draft`: its manuscript, every section any
/// book has, and (if there was any) what came before the first chapter as a
/// note in Notes. `root` must be new or empty.
pub fn make_book(root: &Path, draft: &Draft) -> Result<()> {
    let parent = root
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let existed = match std::fs::read_dir(root) {
        Ok(mut entries) => {
            if entries.next().is_some() {
                bail!("{} already contains files", root.display());
            }
            true
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(e.into()),
    };
    // An empty folder that is there stays the same folder. The terminal may
    // stand in it, or it may be a drive.
    let beside = if existed {
        root.join("book")
    } else {
        root.to_path_buf()
    };
    let staging = loop {
        let dir = crate::atomic::temp_path(&beside);
        match std::fs::create_dir(&dir) {
            Ok(()) => break dir,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    };
    let mut preserve = false;
    let result = (|| {
        build_import(&staging, draft)?;
        if existed {
            move_in(&staging, root, &mut preserve)
        } else {
            crate::atomic::publish_new(&staging, root).context("publishing the imported project")
        }
    })();
    if result.is_err() {
        if !preserve {
            let _ = std::fs::remove_dir_all(&staging);
        }
    } else {
        crate::atomic::sync_parent(root);
    }
    result
}

#[cfg(test)]
thread_local! {static BLOCK_ROLLBACK: std::cell::Cell<bool> = const {std::cell::Cell::new(false)};}
#[cfg(test)]
thread_local! {static WRITE_BEFORE_LAST: std::cell::Cell<bool> = const {std::cell::Cell::new(false)};}
/// What the files at `path` say, each under its path. Links aren't followed.
fn told(path: &Path, out: &mut Vec<(std::path::PathBuf, Vec<u8>)>) -> std::io::Result<()> {
    use sha2::{Digest, Sha256};
    let kind = path.symlink_metadata()?;
    if kind.is_dir() {
        for entry in std::fs::read_dir(path)? {
            told(&entry?.path(), out)?;
        }
    } else if kind.is_file() {
        let mut hash = Sha256::new();
        std::io::copy(&mut std::fs::File::open(path)?, &mut hash)?;
        out.push((path.to_path_buf(), hash.finalize().to_vec()));
    } else {
        out.push((path.to_path_buf(), Vec::new()));
    }
    Ok(())
}

/// Everything in `staging` goes into `root`, or nothing does. The manuscript
/// is the last to go: a folder that has one is a book.
fn move_in(staging: &Path, root: &Path, preserve: &mut bool) -> Result<()> {
    let mut names: Vec<_> = std::fs::read_dir(staging)?
        .map(|e| Ok(e?.file_name()))
        .collect::<std::io::Result<_>>()?;
    names.sort_by_key(|n| n == "manuscript");
    let whole = || -> std::io::Result<_> {
        let mut all = Vec::new();
        told(staging, &mut all)?;
        all.sort();
        Ok(all)
    };
    let before = whole()?;
    for (i, name) in names.iter().enumerate() {
        #[cfg(test)]
        if i == 1 && BLOCK_ROLLBACK.replace(false) {
            std::fs::write(root.join(name), "Other.").unwrap();
            std::fs::write(staging.join(&names[0]), "Later.").unwrap();
        }
        #[cfg(test)]
        if name == "manuscript" && WRITE_BEFORE_LAST.replace(false) {
            std::fs::write(root.join(name), "Other.").unwrap();
            let about = root.join("project.toml");
            let text = std::fs::read_to_string(&about).unwrap();
            std::fs::write(about, text + "# Mine.\n").unwrap();
        }
        if let Err(e) = crate::atomic::publish_new(&staging.join(name), &root.join(name)) {
            let mut left = Vec::new();
            // A fallback can publish the file but fail to remove its old
            // name. Never move back a destination of uncertain ownership.
            if crate::atomic::move_stopped(&e)
                || (e.kind() != std::io::ErrorKind::AlreadyExists
                    && root.join(name).symlink_metadata().is_ok())
            {
                left.push(root.join(name).display().to_string());
            }
            for done in &names[..i] {
                let from = root.join(done);
                if let Err(why) = crate::atomic::publish_new(&from, &staging.join(done)) {
                    left.push(format!("{} ({why})", from.display()));
                }
            }
            if !left.is_empty() {
                *preserve = true;
                return Err(e).context(format!(
                    "The import stopped. Some files stayed in place. {}. The rest are in {}.",
                    left.join(", "),
                    staging.display()
                ));
            }
            // Another program may have written in what was already in place.
            if i > 0 && whole().ok().as_ref() != Some(&before) {
                *preserve = true;
                return Err(e).context(format!(
                    "The import stopped. The new files changed meanwhile, so they're kept in {}.",
                    staging.display()
                ));
            }
            return Err(e).context("publishing the imported project");
        }
    }
    let _ = std::fs::remove_dir(staging);
    Ok(())
}

fn build_import(root: &Path, draft: &Draft) -> Result<()> {
    crate::project::scaffold_with(root, Some(&draft.title), &draft.shape)?;
    if !draft.before.trim().is_empty() {
        let notes = crate::project::Area::Notes.path(root);
        let note = crate::project::create(&notes, "Before the first chapter", false)?;
        let mut text = std::fs::read_to_string(&note)?;
        text.push_str("From the start of the draft, before its first chapter.\n\n");
        text.push_str(draft.before.trim());
        text.push('\n');
        crate::atomic::write_text(&note, &text)?;
    }
    Ok(())
}

/// Windows-1252's characters for the bytes 0x80 to 0x9F. The five bytes it
/// leaves unassigned stand for themselves, as a browser reads them.
const CP1252_HIGH: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
];

/// A text file's bytes as text. A byte order mark says how it's written
/// (UTF-8 or UTF-16) and is dropped. A byte that isn't UTF-8 is read as
/// Windows-1252: what an older Windows editor saves, curly quotes and all. In
/// a file with the line ends of an old Mac it's what that Mac saved.
fn decode(raw: &[u8]) -> String {
    let utf16 = |bytes: &[u8], le: bool| {
        let units: Vec<u16> = bytes
            .chunks(2)
            .map(|c| {
                let pair = [c[0], c.get(1).copied().unwrap_or(0)];
                if le {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    if let Some(rest) = raw.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest, true);
    }
    if let Some(rest) = raw.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(rest, false);
    }
    let raw = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw);
    // UTF-16 that doesn't say so: every other byte of plain letters is 0.
    let zeros = |odd: usize| raw.iter().skip(odd).step_by(2).filter(|b| **b == 0).count();
    if raw.len() >= 4 && raw.len().is_multiple_of(2) {
        let most = raw.len() / 4;
        if zeros(1) > most {
            return utf16(raw, true);
        }
        if zeros(0) > most {
            return utf16(raw, false);
        }
    }
    // Everything that is UTF-8 is read as that, and each byte that isn't is
    // read on its own. A draft pasted together over the years has both, and
    // one old quote mustn't turn every new one into three signs.
    let mac = raw.contains(&b'\r') && !raw.contains(&b'\n');
    let mut text = String::with_capacity(raw.len());
    for chunk in raw.utf8_chunks() {
        text.push_str(chunk.valid());
        text.extend(chunk.invalid().iter().map(|&b| match b {
            0x80.. if mac => MAC_ROMAN_HIGH[usize::from(b - 0x80)],
            0x80..=0x9F => CP1252_HIGH[usize::from(b - 0x80)],
            _ => char::from(b),
        }));
    }
    text
}

/// The signs above plain ASCII in the files of a Mac before OS X.
const MAC_ROMAN_HIGH: [char; 128] = [
    'Ä', 'Å', 'Ç', 'É', 'Ñ', 'Ö', 'Ü', 'á', 'à', 'â', 'ä', 'ã', 'å', 'ç', 'é', 'è', 'ê', 'ë', 'í',
    'ì', 'î', 'ï', 'ñ', 'ó', 'ò', 'ô', 'ö', 'õ', 'ú', 'ù', 'û', 'ü', '†', '°', '¢', '£', '§', '•',
    '¶', 'ß', '®', '©', '™', '´', '¨', '≠', 'Æ', 'Ø', '∞', '±', '≤', '≥', '¥', 'µ', '∂', '∑', '∏',
    'π', '∫', 'ª', 'º', 'Ω', 'æ', 'ø', '¿', '¡', '¬', '√', 'ƒ', '≈', '∆', '«', '»', '…', '\u{a0}',
    'À', 'Ã', 'Õ', 'Œ', 'œ', '–', '—', '“', '”', '‘', '’', '÷', '◊', 'ÿ', 'Ÿ', '⁄', '€', '‹', '›',
    'ﬁ', 'ﬂ', '‡', '·', '‚', '„', '‰', 'Â', 'Ê', 'Á', 'Ë', 'È', 'Í', 'Î', 'Ï', 'Ì', 'Ó', 'Ô',
    '\u{f8ff}', 'Ò', 'Ú', 'Û', 'Ù', 'ı', 'ˆ', '˜', '¯', '˘', '˙', '˚', '¸', '˝', '˛', 'ˇ',
];

/// Markdown frontmatter's `title:`, and the text after the frontmatter.
/// Only a block of `key: value` lines (and the indented or `- ` lines of a
/// list under a key) is front matter; prose between two `---` lines is the
/// story, and stays.
fn split_frontmatter(text: &str) -> (Option<String>, &str) {
    let (front, body) = crate::front::split(text);
    (front.and_then(|f| crate::front::get(f, "title")), body)
}

/// Paragraphs of Markdown or plain text: blank lines between them, headings
/// marked with `#` (Markdown only; in plain text a `#` line is a break).
///
/// A line that reads as a chapter or part heading stands on its own even
/// with no blank line around it, for a file with one paragraph on each line.
/// In a file hard-wrapped at a fixed width, the wrapped lines of one
/// paragraph are joined back with spaces; otherwise each line stays its own
/// paragraph, as it is in a scene.
fn text_blocks(text: &str, markdown: bool) -> Vec<Block> {
    use crate::clean::Side;
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

    let wrapped = is_hard_wrapped(text);
    // The lines where a list's items begin. Not those of a list in a list.
    let mut items = HashSet::new();
    let mut inside = 0;
    let mut code = Vec::new();
    let mut hard_breaks = HashMap::new();
    let mut alignment = HashMap::new();
    let mut notes = HashSet::new();
    // Where each note ends, by where it starts.
    let mut note_ends = HashMap::new();
    if markdown {
        for (label, at) in crate::footnotes::analyze_footnotes(text).definition_ranges {
            notes.insert(label);
            note_ends.insert(at.start, at.start + text[at].trim_end().len());
        }
        let mut opening = None;
        // Without them a note's second paragraph would be read as code.
        let parser = Parser::new_ext(text, Options::ENABLE_FOOTNOTES);
        for (event, range) in parser.into_offset_iter() {
            match event {
                Event::Start(
                    tag @ (Tag::Item | Tag::BlockQuote(_) | Tag::FootnoteDefinition(_)),
                ) => {
                    if tag == Tag::Item && inside == 0 {
                        let before = text[..range.start].trim_end_matches([' ', '\t']);
                        items.insert(before.len());
                    }
                    inside += 1;
                }
                Event::End(TagEnd::Item | TagEnd::BlockQuote(_) | TagEnd::FootnoteDefinition) => {
                    inside -= 1;
                }
                Event::Start(Tag::CodeBlock(_)) => code.push(range),
                Event::HardBreak => {
                    let end = text[..range.end].trim_end_matches(['\r', '\n']).len();
                    hard_breaks.insert(end, text.as_bytes()[range.start] == b'\\');
                }
                Event::Html(_) => match text[range.clone()].trim_end_matches(['\r', '\n']) {
                    "<div align=\"center\">" if opening.is_none() => {
                        opening = Some((range.start, Side::Centre));
                    }
                    "<div align=\"right\">" if opening.is_none() => {
                        opening = Some((range.start, Side::Right));
                    }
                    "</div>" => {
                        if let Some((start, side)) = opening.take() {
                            alignment.insert(start, Some(side));
                            alignment.insert(range.start, None);
                        }
                    }
                    // Leave other HTML, including nested containers, as it
                    // was. Only the exact containers our export makes count.
                    _ => opening = None,
                },
                _ => {}
            }
        }
    }
    let mut code = code.into_iter().peekable();
    let mut out = Vec::new();
    let mut para: Vec<String> = Vec::new();
    // In Markdown, a heading's marks are how it looks and a backslash says
    // how to read the next sign. In plain text everything is what it is.
    let said = |t: &str| if markdown { plain(t) } else { t.to_string() };
    let typed = |t: &str, slash| {
        if markdown {
            without_backslashes(t, slash)
        } else {
            t.to_string()
        }
    };
    // The line right above, when it stood alone as a heading.
    let mut headed: Option<&str> = None;
    let mut alone: Option<&str> = None;
    // Whether the paragraph began right under a heading.
    let mut under_a_heading = false;
    let flush = |para: &mut Vec<String>, out: &mut Vec<Block>| {
        if !para.is_empty() {
            let mut text = if wrapped {
                unwrapped(para)
            } else {
                para.join("\n")
            };
            if !markdown {
                text = ended(&text);
            }
            out.push(Block::Para(text));
            para.clear();
        }
    };
    let offset_of = |line: &str| line.as_ptr() as usize - text.as_ptr() as usize;
    let mut lines = text.lines().peekable();
    let mut side = None;
    // The note that is being read: where it ends, and its first block.
    let mut note: Option<(usize, usize)> = None;
    while let Some(line) = lines.next() {
        let offset = offset_of(line);
        if let Some((_, from)) = note.take_if(|(end, _)| *end <= offset) {
            flush(&mut para, &mut out);
            in_one_note(&mut out, from);
        }
        if let Some(&end) = note_ends.get(&offset_of(line.trim_start()))
            && note.is_none()
        {
            if std::mem::take(&mut under_a_heading) {
                name_the_heading(&mut out, &mut para, &notes);
            }
            flush(&mut para, &mut out);
            (headed, alone) = (None, None);
            note = Some((end, out.len()));
        }
        // What it says is the note's, and no heading or scene break.
        let noted = note.is_some();
        let hard = hard_breaks.get(&(offset + line.len())).copied();
        let (heading, only) = (headed.take(), alone.take());
        if let Some(range) = code.next_if(|range| range.start <= offset + line.len()) {
            if std::mem::take(&mut under_a_heading) {
                name_the_heading(&mut out, &mut para, &notes);
            }
            flush(&mut para, &mut out);
            let mut end = offset + line.len();
            while let Some(raw) = lines.next_if(|line| offset_of(line) < range.end) {
                end = offset_of(raw) + raw.len();
            }
            out.push(Block::Code(text[offset..end].to_string()));
            continue;
        }
        if let Some(&aligned) = alignment.get(&offset) {
            if std::mem::take(&mut under_a_heading) {
                name_the_heading(&mut out, &mut para, &notes);
            }
            flush(&mut para, &mut out);
            side = aligned;
            continue;
        }
        // A page break of an old file is no sign of the story's.
        let line = line.trim_matches(['\u{b}', '\u{c}']);
        let t = line.trim();
        if t.is_empty() {
            if std::mem::take(&mut under_a_heading) {
                name_the_heading(&mut out, &mut para, &notes);
            }
            flush(&mut para, &mut out);
            continue;
        }
        if let Some(side) = side {
            let words = if t == "&nbsp;" {
                String::new()
            } else {
                typed(line.trim_end(), hard == Some(true))
            };
            out.push(Block::Para(format!("{}{words}", side.sign())));
            continue;
        }
        let above = heading.or(only);
        if let Some((title, level)) = above.and_then(|title| Some((title, underlined(title, t)?))) {
            para.clear();
            if heading.is_some() {
                out.pop();
            }
            let (title, marks) = footnotes::off_the_heading(title, &notes);
            out.push(Block::Heading(level, said(&title)));
            out.extend(marks);
            continue;
        }
        if !noted && is_break(t) {
            flush(&mut para, &mut out);
            out.push(Block::Break);
            continue;
        }
        // Inside a paragraph that is broken at a fixed width, a line that
        // starts with "Chapter Nine" is only the next piece of it.
        if !noted
            && (!wrapped || para.is_empty())
            && one_line(&footnotes::off_the_heading(t, &notes).0)
                .is_some_and(|t| is_heading_line(&t))
        {
            flush(&mut para, &mut out);
            let text = typed(t, hard == Some(true));
            out.push(Block::Para(if markdown { text } else { ended(&text) }));
            headed = Some(t);
            continue;
        }
        if let Some((level, text)) = heading_line(t).filter(|_| markdown && !noted) {
            flush(&mut para, &mut out);
            let (title, marks) = footnotes::off_the_heading(text, &notes);
            out.push(Block::Heading(level, said(&title)));
            out.extend(marks);
            continue;
        }
        // Keep a list item's boundary even in a hard-wrapped file.
        let item = items.contains(&offset);
        if item && wrapped {
            flush(&mut para, &mut out);
        }
        let item = item.then(|| in_scene(t)).flatten();
        let line = item.as_deref().unwrap_or(line);
        let mut words = typed(line.trim_end(), hard == Some(true));
        alone = (!noted && para.is_empty()).then_some(t);
        if para.is_empty() {
            under_a_heading = heading.is_some();
        }
        if wrapped && hard.is_some() {
            words.push('\n');
        }
        para.push(words);
    }
    if under_a_heading {
        name_the_heading(&mut out, &mut para, &notes);
    }
    flush(&mut para, &mut out);
    if let Some((_, from)) = note {
        in_one_note(&mut out, from);
    }
    out
}

/// A numbered item as it is in a scene: at the start of the line, with a full
/// stop after the number and one space behind it. Markdown also allows others.
/// A dash stays what it is. It could begin what somebody says.
fn in_scene(item: &str) -> Option<String> {
    let digits = item.bytes().take_while(u8::is_ascii_digit).count();
    let words = item[digits..].strip_prefix(['.', ')'])?;
    let words = words.strip_prefix([' ', '\t'])?.trim_start();
    (digits > 0).then(|| format!("{}. {words}", &item[..digits]))
}

/// A note is one block, from its mark to its last line. A paragraph further
/// down is the note's only with spaces before it.
fn in_one_note(out: &mut Vec<Block>, from: usize) {
    let mut note = String::new();
    for block in out.drain(from..) {
        let (Block::Para(t) | Block::Code(t)) = block else {
            continue;
        };
        if note.is_empty() {
            note = t;
            continue;
        }
        note.push_str("\n\n");
        if t.starts_with([' ', '\t']) {
            note.push_str(&t);
        } else {
            let lines: Vec<String> = t.lines().map(|l| format!("    {l}")).collect();
            note.push_str(&lines.join("\n"));
        }
    }
    out.push(Block::Code(note));
}

/// Plain words, line by line. A backslash at the end of one is a backslash, and
/// alone it would say that the paragraph goes on.
fn ended(text: &str) -> String {
    let line = |l: &str| match crate::clean::goes_on(l, true) {
        true => format!("{l}\\"),
        false => l.to_string(),
    };
    text.split('\n').map(line).collect::<Vec<_>>().join("\n")
}

/// The paragraph that these lines of a hard-wrapped file make. A quote has a
/// `>` before each of them: one stays, at the start, and a line with nothing
/// else is a gap in the quote. A line that ends in `\n` was broken on purpose.
fn unwrapped(lines: &[String]) -> String {
    let mut out = String::new();
    let (mut quoted, mut new_line) = (false, true);
    for line in lines {
        let t = line.trim();
        let words = &t[quote_signs(t)..];
        let sign = words.len() < t.len();
        new_line |= sign && (!quoted || words.is_empty());
        quoted |= sign;
        if !out.is_empty() {
            out.push(if new_line { '\n' } else { ' ' });
        }
        if new_line && quoted {
            out.push_str(if words.is_empty() { ">" } else { "> " });
        }
        out.push_str(words);
        new_line = words.is_empty() || line.ends_with('\n');
    }
    out
}

/// How much of the start of `line` only says that it's a quote.
fn quote_signs(line: &str) -> usize {
    let words = line.trim_start_matches(|c: char| c == '>' || c.is_whitespace());
    match line.trim_start().starts_with('>') {
        true => line.len() - words.len(),
        false => 0,
    }
}

/// A line of Markdown as Grimoire writes it. Web word processors put a
/// backslash before many a sign that needs none, `1\.` and `\-`, and one at
/// the end of a line that ends early. Remove that one only for a hard break.
fn without_backslashes(line: &str, hard_slash: bool) -> String {
    if !line.contains('\\') {
        return line.to_string();
    }
    let text = if hard_slash {
        line.strip_suffix('\\').unwrap_or(line)
    } else {
        line
    };
    let (signs, words) = text.split_at(quote_signs(text));
    let mut saved = written(&inline(words));
    // A literal backslash would otherwise be read as the scene's break sign.
    if crate::clean::goes_on(&saved, true) {
        saved.push('\\');
    }
    if crate::clean::number_escape(words).is_some() {
        crate::clean::protect_number(&mut saved);
    }
    format!("{signs}{saved}")
}

/// A line that ends a scene. The ornaments of a printed book do it too.
fn is_break(line: &str) -> bool {
    const ORNAMENTS: &str = "◆◇◈♦❖❦❧☙✦✧✶✻✼❋❉※★☆✽✾❀♣♠♥";
    let mut signs = line.chars().filter(|c| !c.is_whitespace()).peekable();
    is_scene_break(line) || (signs.peek().is_some() && signs.all(|c| ORNAMENTS.contains(c)))
}

/// What a paragraph of one short line says, without its italics and bold:
/// `**Chapter One**` is a chapter too.
fn one_line(t: &str) -> Option<String> {
    let t = t.trim();
    (t.len() <= 300 && !t.contains('\n')).then(|| plain(t).trim().to_string())
}

/// The level of the heading that `line` makes of `title`, the line right
/// above it: a row of `=` or of `-`, the other way to write a heading in
/// Markdown and the only one in plain text. Under the end of a paragraph,
/// `---` is a scene break.
fn underlined(title: &str, line: &str) -> Option<u8> {
    let sign = line.chars().next().filter(|c| matches!(c, '=' | '-'))?;
    let (long, wide) = (line.chars().count(), title.chars().count());
    if long < 3 || wide > 80 || line.chars().any(|c| c != sign) {
        return None;
    }
    let drawn_to_fit = long > 3 && long.abs_diff(wide) <= 2;
    let ends_a_sentence = title
        .trim_end_matches(['"', '”', '’', '\'', '*', '_', ')', '»'])
        .ends_with(['.', '!', '?', '…', ',', ';', ':', '-', '–', '—']);
    match sign {
        '=' => Some(1),
        _ => (drawn_to_fit || !ends_a_sentence).then_some(2),
    }
}

/// The words a chapter number is spelled in: "Twenty-Three" is two of them.
const NUMBER_WORDS: [&str; 29] = [
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
    "twenty",
    "thirty",
    "forty",
    "fifty",
    "sixty",
    "seventy",
    "eighty",
    "ninety",
    "hundred",
    "zero",
];

const PLACE_WORDS: [&str; 22] = [
    "first",
    "second",
    "third",
    "fourth",
    "fifth",
    "sixth",
    "seventh",
    "eighth",
    "ninth",
    "tenth",
    "eleventh",
    "twelfth",
    "thirteenth",
    "fourteenth",
    "fifteenth",
    "sixteenth",
    "seventeenth",
    "eighteenth",
    "nineteenth",
    "twentieth",
    "last",
    "final",
];

/// How a line starts, read as a heading: "Chapter Twenty-One: The Sea",
/// "Book the Third".
struct Head<'a> {
    /// What kind of heading it is, or nothing.
    kind: Option<Kind>,
    numbered: bool,
    /// What comes after that: ": The Sea".
    rest: &'a str,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Part,
    Chapter,
    /// A prologue, an epilogue or an interlude: a chapter with no number.
    Other,
}

impl Head<'_> {
    fn of(line: &str) -> Head<'_> {
        let (word, mut rest) = first_word(line);
        let kind = match word.to_lowercase().as_str() {
            "part" | "book" | "act" | "volume" => Some(Kind::Part),
            "chapter" => Some(Kind::Chapter),
            "prologue" | "epilogue" | "interlude" => Some(Kind::Other),
            _ => None,
        };
        let is_number = |w: &str| {
            let w = w.to_lowercase();
            !w.is_empty()
                && (w.chars().all(|c| c.is_ascii_digit())
                    || roman(&w.to_uppercase()).is_some()
                    || PLACE_WORDS.contains(&w.as_str())
                    || w.split('-').all(|part| NUMBER_WORDS.contains(&part)))
        };
        let mut numbered = false;
        while kind.is_some_and(|kind| kind != Kind::Other) {
            let next = rest.trim_start_matches(|c: char| c == ',' || c.is_whitespace());
            let (mut word, mut after) = first_word(next);
            if word.eq_ignore_ascii_case("the") && !numbered {
                (word, after) = first_word(after.trim_start());
            }
            if !is_number(word) {
                break;
            }
            (numbered, rest) = (true, after);
        }
        Head {
            kind,
            numbered,
            rest: rest.trim(),
        }
    }
}

/// The word that `line` starts with, and all that comes after it. A hyphen or
/// an apostrophe can be in a word: "Twenty-One", "I'd".
fn first_word(line: &str) -> (&str, &str) {
    let line = line.trim_start();
    let in_a_word = |i: usize, c: char| {
        let goes_on = line[i + c.len_utf8()..].starts_with(char::is_alphanumeric);
        c.is_alphanumeric() || (i > 0 && goes_on && matches!(c, '-' | '\'' | '’'))
    };
    let end = line.char_indices().find(|&(i, c)| !in_a_word(i, c));
    line.split_at(end.map_or(line.len(), |(i, _)| i))
}

/// A line, met inside a run of lines with no blank line around it, that is
/// surely a heading: "Chapter 3", "CHAPTER TWO: The Door", "Prologue",
/// "Part One". Stricter than a paragraph standing alone, so a wrapped line
/// that starts "chapter of her life" or "Chapter House" stays prose.
fn is_heading_line(t: &str) -> bool {
    if t.chars().count() > 70 || !t.starts_with(|c: char| c.is_uppercase()) {
        return false;
    }
    if is_typed_part(t) {
        return true;
    }
    if is_sentence(t) {
        return false;
    }
    let head = Head::of(t);
    match head.kind {
        Some(Kind::Chapter) => head.numbered,
        Some(Kind::Other) => head.rest.is_empty() || head.rest.starts_with([':', '.']),
        _ => false,
    }
}

/// Whether the file is hard-wrapped: paragraphs split by blank lines, and
/// inside a paragraph, lines broken at a fixed width rather than where the
/// writer pressed Enter. Every line is short, and the lines that wrap run
/// close to the width; verse and lists, with their short lines, don't.
fn is_hard_wrapped(text: &str) -> bool {
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    if lines.iter().any(|l| l.chars().count() > 100) {
        return false;
    }
    let mut wrapped_lengths = Vec::new();
    for group in lines.split(|l| l.trim().is_empty()) {
        if group.len() < 2 {
            continue;
        }
        for l in &group[..group.len() - 1] {
            wrapped_lengths.push(l.chars().count());
        }
    }
    let groups = lines
        .split(|l| l.trim().is_empty())
        .filter(|g| !g.is_empty())
        .count();
    !wrapped_lengths.is_empty()
        && groups >= 2
        && wrapped_lengths.iter().sum::<usize>() / wrapped_lengths.len() >= 50
}

/// "Part Two", "BOOK THE FIRST", "Act 3", "Part IV: The Sea": a heading for a
/// part. "Book of Days" is a chapter.
fn is_part(text: &str) -> bool {
    let head = Head::of(text);
    head.kind == Some(Kind::Part) && head.numbered
}

/// A paragraph standing alone that reads as a chapter heading in a file with
/// no headings marked: "Chapter 3", "CHAPTER THREE: The Door", "Prologue".
fn is_plain_chapter(text: &str) -> bool {
    let t = text.trim();
    !t.contains('\n')
        && t.chars().count() <= 70
        && matches!(Head::of(t).kind, Some(Kind::Chapter | Kind::Other))
}

/// The same two for a line that nothing marks as a heading.
fn is_typed_part(t: &str) -> bool {
    t.chars().count() <= 40 && is_part(t) && !is_sentence(t)
}

fn is_typed_chapter(t: &str) -> bool {
    is_plain_chapter(t) && !is_sentence(t)
}

/// Whether a line that starts like a heading goes on as a sentence: "Part I
/// liked best." or "Chapter nine was a disaster, and she knew it." A chapter's
/// name has a sign before it, a capital, or no full stop after it, and in old
/// books it starts with "in which".
fn is_sentence(line: &str) -> bool {
    let ends = line
        .trim_end_matches(['"', '\'', '”', '’', '»', ')', ']'])
        .ends_with(['.', '!', '?', '…', ',', ';', '—']);
    let rest = Head::of(line).rest;
    let mut words = rest.trim_start_matches([',', ' ']).split_whitespace();
    ends && words.next().is_some_and(|w| {
        w.starts_with(|c: char| c.is_lowercase()) && (w, words.next()) != ("in", Some("which"))
    })
}

/// What a paragraph says when it's a heading: its one line, or a chapter's
/// number with the name that stands right under it, "Chapter One: The Door".
fn heading_text(t: &str) -> Option<String> {
    one_line(t).or_else(|| {
        let (number, name) = t.trim().split_once('\n')?;
        named(&one_line(number)?, &one_line(name)?)
    })
}

/// The heading `number` with `name`, if one is a number that has no name yet
/// and the other reads as the name of a chapter.
fn named(number: &str, name: &str) -> Option<String> {
    let bare = |c: char| !c.is_alphanumeric();
    let is_name = name.starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit())
        && !name.ends_with(['.', '!', '?', '…', ',', ';', ':', '-', '–', '—']);
    // The name's capitals are a style only if the number has them too.
    let typed = number.contains(char::is_lowercase);
    let name = if typed {
        name.trim().to_string()
    } else {
        tidy(name)
    };
    let whole = format!("{}: {name}", tidy(number.trim_end_matches(bare)));
    (is_name
        && Head::of(number).rest.chars().all(bare)
        && (is_typed_chapter(&whole) || is_typed_part(&whole)))
    .then_some(whole)
}

/// A line alone right under a heading goes with it when it can be its name.
fn name_the_heading(out: &mut [Block], line: &mut Vec<String>, notes: &HashSet<String>) {
    if let ([name], Some(Block::Para(heading))) = (line.as_slice(), out.last_mut())
        && let (whole, _) = footnotes::off_the_heading(&format!("{heading}\n{name}"), notes)
        && heading_text(&whole).is_some()
    {
        heading.push('\n');
        heading.push_str(name.trim_end());
        line.clear();
    }
}

/// "PART ONE" as "Part One": a heading in capitals is a style, not a name.
/// "PART II" is "Part II".
fn tidy(heading: &str) -> String {
    let t = heading.trim();
    if t.chars().any(|c| c.is_lowercase()) || !t.chars().any(|c| c.is_uppercase()) {
        return t.to_string();
    }
    let mut before = None;
    t.split(' ')
        .map(|w| {
            let number = w.trim_end_matches([':', '.', ')', ',', '-', '–', '—']);
            let counts = match before.replace(w) {
                None => number != w || w == t,
                Some(what) => ["CHAPTER", "PART", "BOOK", "ACT", "VOLUME", "SCENE"].contains(&what),
            };
            if counts && roman(number).is_some() {
                w.to_string()
            } else {
                capitalised(w)
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// "TWENTY-THREE" as "Twenty-Three", "O'BRIEN" as "O'Brien", "DON'T" as
/// "Don't".
fn capitalised(word: &str) -> String {
    let mut out = String::new();
    let mut starts = true;
    for (i, c) in word.char_indices() {
        if starts {
            out.push(c);
        } else {
            out.extend(c.to_lowercase());
        }
        starts = match c {
            '\'' | '’' => matches!(&word[..i], "" | "O" | "D" | "L"),
            _ => !c.is_alphanumeric(),
        };
    }
    out
}

#[cfg(test)]
thread_local! { static ROMANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

/// The number that `word` is in Roman numerals: "IV".
fn roman(word: &str) -> Option<usize> {
    if word.is_empty() || !word.bytes().all(|b| b"IVXLC".contains(&b)) {
        return None;
    }
    (1..400).find(|n| {
        #[cfg(test)]
        ROMANS.set(ROMANS.get() + 1);
        to_roman(*n) == word
    })
}

/// The number that a line is, when it's nothing else: "3", "IV.", "Twelve".
fn lone_number(line: &str) -> Option<usize> {
    let bare = line.trim_end_matches('.');
    if bare.len() <= 3 && bare.chars().all(|c| c.is_ascii_digit()) {
        return bare.parse().ok();
    }
    static SPELLED: LazyLock<HashMap<String, usize>> = LazyLock::new(|| {
        let word = |n| {
            crate::manuscript::numbered("", n)
                .trim()
                .to_ascii_lowercase()
        };
        (1..100).map(|n| (word(n), n)).collect()
    });
    let spelled = || SPELLED.get(&line.replace(' ', "-").to_ascii_lowercase());
    roman(bare).or_else(|| spelled().copied())
}

/// The chapters of a draft that only counts them: 1, 2, 3, each on a line of
/// its own. A lone number somewhere in a story is the story's.
fn counted(blocks: &[Block], labels: &HashSet<String>) -> Vec<(usize, String)> {
    let mut found: Vec<(usize, String)> = Vec::new();
    // The last number, and the words since then.
    let (mut last, mut words) = (0, 0);
    for (i, b) in blocks.iter().enumerate() {
        let (Block::Para(t) | Block::Noted(t, _)) = b else {
            continue;
        };
        let said = without_marks(b, labels).and_then(|(t, _)| one_line(&t));
        let said = said.unwrap_or_default();
        if is_typed_part(&said) {
            last = 0;
        } else if lone_number(&said) == Some(last + 1) && (found.is_empty() || words > 0) {
            if found.is_empty() && words > 300 {
                return Vec::new();
            }
            (last, words) = (last + 1, 0);
            found.push((i, format!("Chapter {}", said.trim_end_matches('.'))));
        } else {
            words += count_words(t);
        }
    }
    if found.len() < 2 || words == 0 {
        found.clear();
    }
    found
}

/// A paragraph's words without the marks of its notes, and those marks.
/// `labels` are the notes of a Markdown draft. In Word it has its own.
fn without_marks(b: &Block, labels: &HashSet<String>) -> Option<(String, Option<Block>)> {
    match b {
        Block::Para(t) => Some(footnotes::off_the_heading(t, labels)),
        Block::Noted(t, own) => {
            let own = own.iter().map(|l| crate::footnotes::normalize(l)).collect();
            Some(footnotes::off_the_heading(t, &own))
        }
        _ => None,
    }
}

/// Word has a style for the book's name, and some writers give it to every
/// chapter. With no real headings, those are the chapters: from the first one
/// that reads as a chapter, or that has more under it than a title page has.
fn titles_as_chapters(blocks: &mut [Block], labels: &HashSet<String>) {
    const TITLE_PAGE: usize = 60;
    let reads = |t: &str| is_part(t) || is_plain_chapter(t);
    // Each title, and the words under it.
    let mut titles: Vec<(usize, usize)> = Vec::new();
    for (i, b) in blocks.iter().enumerate() {
        match b {
            Block::Heading(..) => return,
            Block::Title(_) => titles.push((i, 0)),
            Block::Break | Block::HeadingNote(..) => {}
            _ if without_marks(b, labels)
                .and_then(|(t, _)| heading_text(&t))
                .is_some_and(|t| is_typed_chapter(&t)) =>
            {
                return;
            }
            Block::Para(t) | Block::Code(t) | Block::Noted(t, _) => {
                if let Some(last) = titles.last_mut() {
                    last.1 += count_words(t);
                }
            }
        }
    }
    if titles.len() < 2 {
        return;
    }
    let first = titles.iter().position(|&(i, words)| {
        words > TITLE_PAGE || matches!(&blocks[i], Block::Title(t) if reads(t))
    });
    for &(i, _) in titles.iter().skip(first.unwrap_or(titles.len())) {
        if let Block::Title(t) = &blocks[i] {
            blocks[i] = Block::Heading(1, t.clone());
        }
    }
}

/// Each line of a typed table of contents reads as a chapter with nothing in
/// it. Where the headings at the front of a draft come again below, in their
/// order and with the story under them, the first ones are only words.
fn contents_as_words(blocks: &mut [Block]) {
    /// The words that can stand under one line of it: its name, or a page.
    const UNDER: usize = 12;
    struct Entry {
        at: usize,
        says: Vec<String>,
        words: usize,
    }
    let mut heads: Vec<Entry> = Vec::new();
    for (at, b) in blocks.iter().enumerate() {
        match b {
            Block::Heading(_, t) => heads.push(Entry {
                at,
                says: (t.split(|c: char| !c.is_alphanumeric()))
                    .filter(|w| !w.is_empty())
                    .map(str::to_lowercase)
                    .collect(),
                words: 0,
            }),
            Block::Para(t) | Block::Code(t) | Block::Noted(t, _) | Block::Title(t) => {
                if let Some(head) = heads.last_mut() {
                    head.words += count_words(t);
                }
            }
            Block::Break | Block::HeadingNote(..) => {}
        }
    }
    // One of them has the page or the name that the other leaves out.
    let same = |a: &Entry, b: &Entry| {
        let (short, long) = if a.says.len() < b.says.len() {
            (a, b)
        } else {
            (b, a)
        };
        long.says.starts_with(&short.says)
            && !long.says.get(short.says.len()).is_some_and(|next| {
                NUMBER_WORDS.contains(&next.as_str()) || PLACE_WORDS.contains(&next.as_str())
            })
    };
    let words = |heads: &[Entry]| heads.iter().map(|h| h.words).sum::<usize>();
    // One time for all of it, or for the chapters of each part.
    for _ in 0..50 {
        let list = (0..heads.len().min(4)).find_map(|from| {
            let again = (from + 2..heads.len()).find(|&i| same(&heads[from], &heads[i]))?;
            let mut below = heads[again..].iter();
            let list = &heads[from..again];
            (list
                .iter()
                .all(|a| a.words <= UNDER && below.any(|b| same(a, b)))
                && words(&heads[again..]) > (10 * words(list)).max(50 * list.len()))
            .then_some(from..again)
        });
        let Some(list) = list else { return };
        for entry in heads.drain(list) {
            if let Block::Heading(_, t) = &blocks[entry.at] {
                blocks[entry.at] = Block::Para(t.clone());
            }
        }
    }
}

/// Turn the draft's blocks into parts, chapters and scenes.
fn build(
    mut blocks: Vec<Block>,
    front_title: Option<String>,
    fallback: String,
    notes: &Notes,
) -> Result<Draft> {
    // A scene break that has a style of its own.
    for b in &mut blocks {
        if matches!(b, Block::Heading(_, t) | Block::Title(t) if is_break(t)) {
            *b = Block::Break;
        }
    }
    // What the notes of a Markdown draft are called.
    let labels: HashSet<String> = (blocks.iter())
        .filter_map(|b| match b {
            Block::Code(t) => Some(t.strip_prefix("[^")?.split_once("]:")?.0),
            _ => None,
        })
        .map(crate::footnotes::normalize)
        .collect();
    titles_as_chapters(&mut blocks, &labels);
    // With no headings marked, lines that read as headings count as them. So
    // do the sure ones ("Chapter Two") where only the book's name is marked,
    // or a few other lines, and no chapter is.
    let marked: Vec<(u8, bool)> = blocks
        .iter()
        .filter_map(|b| match b {
            Block::Heading(l, t) => Some((*l, is_part(t) || is_plain_chapter(t))),
            _ => None,
        })
        .collect();
    let said = |b: &Block| heading_text(&without_marks(b, &labels)?.0);
    let typed = (blocks.iter().filter_map(said))
        .filter(|t| is_heading_line(t))
        .count();
    let top = marked.iter().map(|m| m.0).min().unwrap_or(1);
    let only_sure = !marked.is_empty();
    if !only_sure || (marked.iter().all(|m| !m.1) && (marked.len() == 1 || typed > marked.len())) {
        let numbers = if only_sure || blocks.iter().filter_map(said).any(|t| is_typed_chapter(&t)) {
            Vec::new()
        } else {
            counted(&blocks, &labels)
        };
        // The marks of a heading's notes stand under it.
        let mut marks: HashMap<usize, Block> = HashMap::new();
        let mut take_marks = |i: usize, b: &Block| {
            marks.extend(without_marks(b, &labels).and_then(|(_, marks)| Some((i, marks?))));
        };
        for (i, b) in blocks.iter_mut().enumerate() {
            if let Some(t) = said(b)
                && (is_typed_chapter(&t) || is_typed_part(&t))
                && (!only_sure || is_heading_line(&t))
            {
                take_marks(i, b);
                *b = Block::Heading(
                    if is_part(&t) {
                        top
                    } else {
                        top.saturating_add(1)
                    },
                    t,
                );
            }
        }
        for (i, title) in numbers {
            take_marks(i, &blocks[i]);
            blocks[i] = Block::Heading(top.saturating_add(1), title);
        }
        if !marks.is_empty() {
            let with_marks = blocks.into_iter().enumerate();
            blocks = with_marks
                .flat_map(|(i, b)| std::iter::once(b).chain(marks.remove(&i)))
                .collect();
        }
    }
    contents_as_words(&mut blocks);
    let mut title = front_title;
    if title.is_none() {
        title = blocks.iter().find_map(|b| match b {
            Block::Title(t) => Some(t.clone()),
            _ => None,
        });
    }
    // One top-level heading above deeper ones is the book's title, unless
    // it reads as a chapter ("Prologue").
    let levels: Vec<u8> = blocks
        .iter()
        .filter_map(|b| match b {
            Block::Heading(l, t) if !is_part(t) => Some(*l),
            _ => None,
        })
        .collect();
    if let Some(&top) = levels.iter().min() {
        let at_top = levels.iter().filter(|&&l| l == top).count();
        let first_heading = blocks.iter().position(|b| matches!(b, Block::Heading(..)));
        if at_top == 1
            && levels.iter().any(|&l| l > top)
            && let Some(i) = first_heading
            && let Block::Heading(l, t) = &blocks[i]
            && *l == top
            && !is_part(t)
            && !is_plain_chapter(t)
        {
            // Where the file has another title of its own, this one's words
            // are kept with what comes before the first chapter.
            let t = t.clone();
            title.get_or_insert_with(|| t.clone());
            blocks[i] = Block::Title(t);
        }
    }
    let is_the_title = |t: &str, title: &Option<String>| {
        let plain = |t: &str| t.trim().to_lowercase();
        title.as_ref().is_some_and(|title| plain(title) == plain(t))
    };
    // The chapters are the level most "Chapter …" headings sit at; with
    // none named that way, the highest level that isn't a part.
    let mut named = [0; 256];
    for block in &blocks {
        if let Block::Heading(level, title) = block
            && is_plain_chapter(title)
            && title.to_lowercase().starts_with("chapter")
        {
            named[usize::from(*level)] += 1;
        }
    }
    let chapter_level = (1..=u8::MAX)
        .filter(|&level| named[usize::from(level)] > 0)
        .max_by_key(|&level| named[usize::from(level)])
        .or_else(|| {
            blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Heading(l, t) if !is_part(t) => Some(*l),
                    _ => None,
                })
                .min()
        });
    // "Prologue" above the chapters' level is a chapter too.
    let heads_chapter = |l: u8, t: &str| {
        Some(l) == chapter_level || (is_plain_chapter(t) && chapter_level.is_some_and(|c| l <= c))
    };
    for b in &mut blocks {
        if let Block::Heading(_, t) = b {
            *t = tidy(t);
        }
    }
    // A draft with chapters: anything before the first one isn't a chapter.
    let structured = blocks.iter().any(|b| matches!(b, Block::Heading(..)));
    let mut started = !structured;
    let mut before = DraftText::default();
    let mut written = 0;

    let mut parts: Vec<ShapePart> = Vec::new();
    let mut part: Option<ShapePart> = None;
    let mut chapters: Vec<ShapeChapter> = Vec::new();
    let mut chapter: Option<ShapeChapter> = None;
    let mut scene_title: Option<String> = None;
    let mut body = DraftText::default();

    fn close_scene(chapter: &mut Option<ShapeChapter>, title: &mut Option<String>, text: String) {
        let titled = title.take();
        if text.trim().is_empty() && titled.is_none() {
            return;
        }
        let ch = chapter.get_or_insert_with(|| ShapeChapter {
            title: "Opening".into(),
            scenes: Vec::new(),
        });
        let n = ch.scenes.len() + 1;
        ch.scenes.push(ShapeScene {
            title: titled.unwrap_or_else(|| crate::manuscript::numbered("Scene", n)),
            status: "draft",
            target: None,
            body: text,
        });
    }
    fn close_chapter(chapters: &mut Vec<ShapeChapter>, chapter: &mut Option<ShapeChapter>) {
        if let Some(c) = chapter.take() {
            chapters.push(c);
        }
    }

    // A heading above the chapters with a chapter right under it is a part,
    // whatever its name: "Summer".
    let named_part = |i: usize| {
        let above = |b: &Block| matches!(b, Block::Heading(l, t) if chapter_level.is_some_and(|c| *l < c) && !is_plain_chapter(t));
        above(&blocks[i])
            && matches!(blocks[i + 1..].iter().find(|b| !matches!(b, Block::Break | Block::HeadingNote(..))),
                Some(b @ Block::Heading(l, t)) if heads_chapter(*l, t) && !is_part(t) && !above(b))
    };
    let parts_at: Vec<bool> = (0..blocks.len())
        .map(|i| matches!(&blocks[i], Block::Heading(_, t) if is_part(t)) || named_part(i))
        .collect();
    let mut after_part = false;
    let mut ends_in_code = false;
    for (b, heads_a_part) in blocks.into_iter().zip(parts_at) {
        ends_in_code = matches!(b, Block::Code(_));
        // A part's own notes can start its first chapter. A standalone
        // comment or reference has a place of its own in the draft.
        let part_notes = after_part;
        after_part = heads_a_part || (after_part && matches!(b, Block::HeadingNote(..)));
        let heads_a_chapter = match &b {
            Block::Heading(l, t) => heads_a_part || heads_chapter(*l, t),
            _ => false,
        };
        if !started && !heads_a_chapter {
            match b {
                Block::Title(t) if is_the_title(&t, &title) => {}
                Block::Title(t) | Block::Heading(_, t) | Block::Para(t) | Block::Code(t) => {
                    before.paragraphs.push(t);
                }
                Block::Noted(t, labels) | Block::HeadingNote(t, labels) => {
                    before.paragraphs.push(t);
                    before.references.extend(labels);
                }
                Block::Break => {}
            }
            continue;
        }
        started = true;
        match b {
            // The title is the book's name; a second one is just words.
            Block::Title(t) if is_the_title(&t, &title) => {}
            Block::Title(t) => body.paragraphs.push(t),
            Block::Heading(_, t) if heads_a_part => {
                let text = body.take(notes, &mut written)?;
                close_scene(&mut chapter, &mut scene_title, text);
                close_chapter(&mut chapters, &mut chapter);
                let earlier = std::mem::take(&mut chapters);
                match part.take() {
                    Some(mut p) => {
                        p.chapters = earlier;
                        parts.push(p);
                    }
                    // Chapters before the first part (a prologue) stand on
                    // their own, ahead of it.
                    None if !earlier.is_empty() => parts.push(ShapePart {
                        title: None,
                        chapters: earlier,
                    }),
                    None => {}
                }
                part = Some(ShapePart {
                    title: Some(t),
                    chapters: Vec::new(),
                });
            }
            // One more heading above the chapters, with words of its own
            // ("Thanks"), is a chapter too.
            Block::Heading(l, t)
                if heads_chapter(l, &t) || chapter_level.is_some_and(|c| l < c) =>
            {
                if !part_notes {
                    let text = body.take(notes, &mut written)?;
                    close_scene(&mut chapter, &mut scene_title, text);
                    close_chapter(&mut chapters, &mut chapter);
                }
                // "1" alone isn't a name anyone could find in the outline.
                let title = if t.chars().all(|c| c.is_ascii_digit() || c == '.') && !t.is_empty() {
                    format!("Chapter {}", t.trim_end_matches('.'))
                } else {
                    t
                };
                chapter = Some(ShapeChapter {
                    title,
                    scenes: Vec::new(),
                });
            }
            Block::Heading(_, t) => {
                let text = body.take(notes, &mut written)?;
                close_scene(&mut chapter, &mut scene_title, text);
                scene_title = Some(t);
            }
            Block::Break => {
                let text = body.take(notes, &mut written)?;
                close_scene(&mut chapter, &mut scene_title, text);
            }
            Block::Para(t) | Block::Code(t) => body.paragraphs.push(t),
            Block::Noted(t, labels) | Block::HeadingNote(t, labels) => {
                body.paragraphs.push(t);
                body.references.extend(labels);
            }
        }
    }
    // "END" or "THE END" closing a manuscript is a marker, and the export
    // adds its own; kept, it would print twice.
    if !ends_in_code
        && body.paragraphs.last().is_some_and(|t| {
            matches!(
                t.trim().to_lowercase().trim_matches(['.', '*']),
                "end" | "the end"
            )
        })
    {
        body.paragraphs.pop();
    }
    let text = body.take(notes, &mut written)?;
    close_scene(&mut chapter, &mut scene_title, text);
    close_chapter(&mut chapters, &mut chapter);
    match part.take() {
        Some(mut p) => {
            p.chapters = chapters;
            parts.push(p);
        }
        None => parts.push(ShapePart {
            title: None,
            chapters,
        }),
    }
    // A draft with no chapter headings at all is one chapter.
    for p in &mut parts {
        for c in &mut p.chapters {
            if c.title == "Opening" && chapter_level.is_none() {
                c.title = "Chapter One".into();
            }
        }
    }
    parts.retain(|p| p.title.is_some() || !p.chapters.is_empty());
    let before = before.take(notes, &mut written)?;
    Ok(Draft {
        title: title.unwrap_or(fallback),
        shape: Shape {
            // A draft already past 80,000 aims for the next ten thousand.
            target_words: {
                let words: usize = parts
                    .iter()
                    .flat_map(|p| &p.chapters)
                    .flat_map(|c| &c.scenes)
                    .map(|s| count_words(&s.body))
                    .sum();
                80_000.max((words / 10_000 + 1) * 10_000)
            },
            daily_target: 1_000,
            part_label: part_word(&parts).into(),
            parts,
        },
        before,
    })
}

/// What the draft itself calls its parts, or what a new book would.
fn part_word(parts: &[ShapePart]) -> &'static str {
    let titles = parts.iter().filter_map(|p| p.title.as_deref());
    titles
        .filter_map(|t| t.split_whitespace().next())
        .find_map(|first| {
            let says = |w: &&str| w.eq_ignore_ascii_case(first);
            PART_WORDS.into_iter().chain(["Volume"]).find(says)
        })
        .unwrap_or(PART_WORDS[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(blocks: Vec<Block>, title: Option<String>, fallback: String) -> Draft {
        super::build(blocks, title, fallback, &Notes::new()).unwrap()
    }

    #[test]
    fn frontmatter_requires_a_complete_closing_fence() {
        let raw = "---\nWords that belong to the draft.\n---still prose\nLast words.\n";
        assert_eq!(split_frontmatter(raw), (None, raw));
        let raw = "---\ntitle: Draft\n---not a fence\n---\nBody.\n";
        assert_eq!(split_frontmatter(raw), (None, raw));
        let raw = "---\ntitle: Draft\n---not-a-fence: metadata\n---\nBody.\n";
        assert_eq!(split_frontmatter(raw), (Some("Draft".into()), "Body.\n"));
    }

    #[test]
    fn tag_depth_is_counted_before_parsing() {
        for (xml, depth) in [
            ("", 0),
            ("<a/>", 0),
            ("<a><b/><b></b></a>", 2),
            (
                "<?xml version='1.0'?><!-- <x><x><x> --><a><![CDATA[<x><x>]]></a>",
                1,
            ),
            (r#"<a t="/>"><b t='</a>'><c/></b></a>"#, 2),
            ("<a><b", 1),
            ("</a></a><a>", 1),
        ] {
            assert_eq!(word::xml_shape(xml).0, depth, "{xml}");
        }
        let nested = |n| "<a>".repeat(n) + &"</a>".repeat(n);
        assert!(word::parse(&nested(word::MAX_DEPTH), "test").is_ok());
        assert!(word::parse(&nested(word::MAX_DEPTH + 1), "test").is_err());
        let wide = |n: usize| {
            let all: String = (0..n).map(|i| format!(" a{i}='>'")).collect();
            format!("<a{all}/>")
        };
        assert!(word::parse(&wide(word::MAX_ATTRIBUTES), "test").is_ok());
        assert!(word::parse(&wide(word::MAX_ATTRIBUTES + 1), "test").is_err());
    }

    #[test]
    fn a_draft_built_to_fill_the_laptop_is_refused() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("grimoire-huge-draft-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let word = |document: &str, footnotes: &str| {
            let path = dir.join("draft.docx");
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            for (name, body, tag) in [
                ("word/document.xml", document, "document"),
                ("word/footnotes.xml", footnotes, "footnotes"),
            ] {
                zip.start_file(name, options).unwrap();
                write!(zip, r#"<w:{tag} xmlns:w="{W}">{body}</w:{tag}>"#).unwrap();
            }
            zip.finish().unwrap();
            read(&path).map(|_| ()).map_err(|e| format!("{e:#}"))
        };
        let para = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");

        // A file that claims little and unpacks to a lot.
        let path = dir.join("bomb.docx");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        zip.start_file(
            "word/document.xml",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        std::io::copy(
            &mut std::io::repeat(b' ').take(MAX_DRAFT_BYTES + 1),
            &mut zip,
        )
        .unwrap();
        zip.finish().unwrap();
        assert!(path.metadata().unwrap().len() < 1024 * 1024);
        assert!(format!("{:#}", read(&path).unwrap_err()).contains("64 MB"));

        // Text boxes in text boxes are read once for each one around them.
        let boxes = |n: usize| "<w:p>".repeat(n) + &para("Text.") + &"</w:p>".repeat(n);
        assert_eq!(word(&boxes(4), ""), Ok(()));
        assert!(word(&boxes(5), "").unwrap_err().contains("nested"));
        let note = |body: &str| format!(r#"<w:footnote w:id="1">{body}</w:footnote>"#);
        let noted = r#"<w:p><w:r><w:t>A</w:t><w:footnoteReference w:id="1"/></w:r></w:p>"#;
        assert_eq!(word(noted, &note(&boxes(4))), Ok(()));
        assert!(
            word(noted, &note(&boxes(5)))
                .unwrap_err()
                .contains("nested")
        );

        // Tags inside tags, without end.
        let deep = "<w:p>".repeat(50_000) + &"</w:p>".repeat(50_000);
        assert!(word(&deep, "").unwrap_err().contains("nested"));

        // One long footnote is written once for a scene, however often the scene has it, and
        // again for every other scene.
        let note = "word ".repeat(20_000);
        let used = r#"<w:p><w:r><w:t>x</w:t><w:footnoteReference w:id="7"/></w:r></w:p>"#;
        let uses = (used.to_owned() + &para("***")).repeat(1_000);
        let notes = format!(r#"<w:footnote w:id="7">{}</w:footnote>"#, para(&note));
        assert!(word(&uses, &notes).unwrap_err().contains("64 MB"));
        assert_eq!(word(&used.repeat(1_000), &notes), Ok(()));
        // The same with chapters that only their wording gives away.
        let chapters: String = (1..=1_000)
            .map(|n| para(&format!("Chapter {n}")) + used)
            .collect();
        assert!(word(&chapters, &notes).unwrap_err().contains("64 MB"));
        // Only what is written counts: 500 of these make 48 MiB.
        let short = format!(
            r#"<w:footnote w:id="7">{}</w:footnote>"#,
            para("word").repeat(10_000)
        );
        let scenes = (used.to_owned() + &para("***")).repeat(500);
        assert_eq!(word(&scenes, &short), Ok(()));
        // The text and the notes count together.
        let long = para(&"word ".repeat(8 * 1024 * 1024));
        let some = (used.to_owned() + &para("***")).repeat(400);
        assert_eq!(word(&some, &notes), Ok(()));
        assert!(word(&(long + &some), &notes).unwrap_err().contains("64 MB"));

        // Thousands of tiny scenes, each one a file.
        let text = dir.join("scenes.txt");
        std::fs::write(&text, "x\n\n***\n\n".repeat(MAX_SCENES + 1)).unwrap();
        assert!(format!("{:#}", read(&text).unwrap_err()).contains("10,000 chapters or scenes"));
        // Thousands of chapters with nothing in them, each one a folder.
        let text = dir.join("chapters.md");
        std::fs::write(&text, "## A\n\n".repeat(MAX_SCENES + 1) + "One word.").unwrap();
        assert!(format!("{:#}", read(&text).unwrap_err()).contains("10,000 chapters or scenes"));

        // A text file longer than any draft.
        std::fs::File::create(&text)
            .unwrap()
            .set_len(MAX_DRAFT_BYTES + 1)
            .unwrap();
        assert!(format!("{:#}", read(&text).unwrap_err()).contains("64 MB"));

        assert_eq!(word(&para("An ordinary draft."), ""), Ok(()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_draft_with_thousands_of_empty_parts_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("parts.txt");
        let parts = |n: usize| "Part One\n\n".repeat(n) + "One word.";
        std::fs::write(&path, parts(MAX_SCENES + 1)).unwrap();
        assert!(read(&path).is_err_and(|e| format!("{e:#}").contains("10,000 parts")));
        std::fs::write(&path, parts(MAX_SCENES)).unwrap();
        assert_eq!(read(&path).unwrap().shape.parts.len(), MAX_SCENES);
    }

    #[test]
    fn importing_word_preserves_shared_and_multiline_footnotes_in_each_scene() {
        use std::io::Write;

        let path =
            std::env::temp_dir().join(format!("grimoire-word-notes-{}.docx", std::process::id()));
        let mut zip = zip::ZipWriter::new(std::fs::File::create_new(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("word/document.xml", options).unwrap();
        write!(
            zip,
            r#"<w:document xmlns:w="{W}"><w:body>
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr>
                <w:r><w:t>Chapter One</w:t><w:footnoteReference w:id="9"/></w:r>
            </w:p>
            <w:p><w:r><w:rPr><w:i/></w:rPr><w:t>Résumé</w:t></w:r>
                <w:r><w:footnoteReference w:id="7"/><w:t>.</w:t></w:r>
                <w:del><w:r><w:footnoteReference w:id="90"/></w:r></w:del>
            </w:p>
            <w:p><w:r><w:t>Again</w:t><w:footnoteReference w:id="7"/></w:r></w:p>
            <w:p><w:r><w:t>* * *</w:t></w:r></w:p>
            <w:p><w:r><w:t>In the next scene</w:t><w:footnoteReference w:id="7"/></w:r></w:p>
            </w:body></w:document>"#
        )
        .unwrap();
        zip.start_file("word/footnotes.xml", options).unwrap();
        write!(
            zip,
            r#"<w:footnotes xmlns:w="{W}">
            <w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>
            <w:footnote w:id="7">
                <w:p><w:r><w:footnoteRef/><w:t>First paragraph.</w:t></w:r></w:p>
                <w:p><w:r><w:rPr><w:b/></w:rPr><w:t>λ second paragraph.</w:t></w:r></w:p>
            </w:footnote>
            <w:footnote w:id="9"><w:p><w:r><w:t>Heading context.</w:t></w:r></w:p></w:footnote>
            </w:footnotes>"#
        ).unwrap();
        zip.finish().unwrap();

        let draft = read(&path);
        std::fs::remove_file(&path).unwrap();
        let draft = draft.unwrap();
        let chapter = &draft.shape.parts[0].chapters[0];
        assert_eq!(chapter.title, "Chapter One");
        assert_eq!(chapter.scenes.len(), 2);
        assert!(chapter.scenes[0].body.contains("*Résumé*[^docx-7]."));
        for scene in &chapter.scenes {
            let notes = crate::footnotes::analyze_footnotes(&scene.body);
            assert!(notes.missing_definitions.is_empty());
            assert!(notes.duplicate_definitions.is_empty());
            assert!(notes.unused_definitions.is_empty());
            assert_eq!(
                notes.definitions["docx-7"].content,
                "First paragraph.\n\n    **λ second paragraph.**"
            );
        }
        assert!(chapter.scenes[0].body.contains("Heading context."));
        assert!(!chapter.scenes[1].body.contains("Heading context."));
    }

    fn words(s: &str) -> usize {
        s.split_whitespace().count()
    }

    /// Each part's title, and its chapters' titles with their scenes'.
    type Outline = Vec<(Option<String>, Vec<(String, Vec<String>)>)>;

    fn shape_of(d: &Draft) -> Outline {
        d.shape
            .parts
            .iter()
            .map(|p| {
                (
                    p.title.clone(),
                    p.chapters
                        .iter()
                        .map(|c| {
                            (
                                c.title.clone(),
                                c.scenes.iter().map(|s| s.title.clone()).collect(),
                            )
                        })
                        .collect(),
                )
            })
            .collect()
    }

    #[test]
    fn markdown_splits_at_chapters_and_scene_breaks_and_keeps_every_word() {
        let md = "---\ntitle: The Salt Archive\n---\n\nA note before it all.\n\n## Chapter One\n\nThe rain had stopped.\n\n\\#\n\nOren had promised.\n\n## CHAPTER TWO\n\nShe crossed the lot.\n";
        let (front, body) = split_frontmatter(md);
        let d = build(text_blocks(body, true), front, "x".into());
        assert_eq!(d.title, "The Salt Archive");
        assert_eq!(d.before, "A note before it all.");
        assert_eq!(
            shape_of(&d),
            vec![(
                None,
                vec![
                    (
                        "Chapter One".into(),
                        vec!["Scene One".into(), "Scene Two".into()]
                    ),
                    ("Chapter Two".into(), vec!["Scene One".into()]),
                ]
            )]
        );
        let body_words = words(
            "A note before it all. The rain had stopped. Oren had promised. She crossed the lot.",
        );
        assert_eq!(d.words(), body_words);
    }

    #[test]
    fn a_draft_keeps_its_own_word_for_its_big_pieces() {
        for (heading, word) in [
            ("# Part One\n\n## Chapter 1\n\n", "Part"),
            ("# Act 1\n\n## Chapter 1\n\n", "Act"),
            ("# BOOK ONE\n\n## Chapter 1\n\n", "Book"),
            ("# VOLUME I\n\n## Chapter 1\n\n", "Volume"),
            ("# Chapter 1\n\n", "Part"),
        ] {
            let md = format!("{heading}Boats.\n");
            let d = build(text_blocks(&md, true), None, "x".into());
            assert_eq!(d.shape.part_label, word, "{heading}");
        }
    }

    #[test]
    fn a_lone_top_heading_is_the_title_and_parts_hold_chapters() {
        let md = "# Wolf Winter\n\n## Prologue\n\nCold.\n\n# Part One\n\n## 1\n\nSnow.\n\n## 2\n\nMore snow.\n\n# Part Two\n\n## 3\n\n### The Thaw\n\nWater.\n";
        let d = build(text_blocks(md, true), None, "x".into());
        assert_eq!(d.title, "Wolf Winter");
        assert_eq!(
            shape_of(&d),
            vec![
                (None, vec![("Prologue".into(), vec!["Scene One".into()])]),
                (
                    Some("Part One".into()),
                    vec![
                        ("Chapter 1".into(), vec!["Scene One".into()]),
                        ("Chapter 2".into(), vec!["Scene One".into()]),
                    ]
                ),
                (
                    Some("Part Two".into()),
                    vec![("Chapter 3".into(), vec!["The Thaw".into()])]
                ),
            ]
        );
    }

    #[test]
    fn a_prologue_above_the_chapters_level_is_a_chapter_not_the_title() {
        let md = "# Prologue\n\nBefore the war.\n\n# Part One\n\n## Chapter 1\n\nBoats.\n\n## Chapter 2\n\n### The Pier\n\nGone.\n";
        let d = build(text_blocks(md, true), None, "Harbour".into());
        assert_eq!(d.title, "Harbour");
        assert_eq!(
            shape_of(&d),
            vec![
                (None, vec![("Prologue".into(), vec!["Scene One".into()])]),
                (
                    Some("Part One".into()),
                    vec![
                        ("Chapter 1".into(), vec!["Scene One".into()]),
                        ("Chapter 2".into(), vec!["The Pier".into()]),
                    ]
                ),
            ]
        );
    }

    #[test]
    fn plain_text_finds_chapter_lines_and_a_file_with_none_is_one_chapter() {
        let txt = "CHAPTER ONE\n\nIt began\nwith a letter.\n\n#\n\nThen another.\n\nChapter 2: The Reply\n\nNo one wrote back.\n\nTHE END\n";
        let d = build(text_blocks(txt, false), None, "Letters".into());
        assert_eq!(d.title, "Letters");
        assert_eq!(d.words(), 11, "THE END is left for the export to add");
        assert_eq!(
            shape_of(&d),
            vec![(
                None,
                vec![
                    (
                        "Chapter One".into(),
                        vec!["Scene One".into(), "Scene Two".into()]
                    ),
                    ("Chapter 2: The Reply".into(), vec!["Scene One".into()]),
                ]
            )]
        );
        let none = build(
            text_blocks("Just a story.\n\n***\n\nThe last line.", false),
            None,
            "Tiny".into(),
        );
        assert_eq!(
            shape_of(&none),
            vec![(
                None,
                vec![(
                    "Chapter One".into(),
                    vec!["Scene One".into(), "Scene Two".into()]
                )]
            )]
        );
    }

    #[test]
    fn review_word_notes_survive_import() {
        use std::io::{Cursor, Write};
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, body) in [
            (
                "document",
                "<w:body><w:p><w:r><w:t>Main prose</w:t><w:footnoteReference w:id='2'/><w:endnoteReference w:id='3'/></w:r></w:p></w:body>",
            ),
            (
                "footnotes",
                "<w:footnote w:id='2'><w:p><w:r><w:t>footnote words</w:t></w:r></w:p></w:footnote>",
            ),
            (
                "endnotes",
                "<w:endnote w:id='3'><w:p><w:r><w:t>endnote words</w:t></w:r></w:p></w:endnote>",
            ),
        ] {
            z.start_file(
                format!("word/{name}.xml"),
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            write!(z, "<w:{name} xmlns:w='{W}'>{body}</w:{name}>").unwrap();
        }
        let draft = read_bytes(
            "review-notes",
            "draft.docx",
            &z.finish().unwrap().into_inner(),
        );
        let text = all_text(&draft);
        assert!(text.contains("footnote words") && text.contains("endnote words"));
    }

    /// The outline of the finished book, as the desk shows it.
    fn outline_of(draft: &Draft, tag: &str) -> Vec<String> {
        let root = std::env::temp_dir().join(format!("grimoire-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        make_book(&root, draft).unwrap();
        let book = crate::project::Project::load(&root).unwrap();
        let titles = book
            .nodes
            .iter()
            .filter(|n| n.in_manuscript && n.kind == crate::project::Kind::Container)
            .map(|n| n.title.clone())
            .collect();
        std::fs::remove_dir_all(&root).unwrap();
        titles
    }

    #[test]
    fn a_heading_keeps_its_colon_and_its_question_mark_in_the_book() {
        use std::io::{Cursor, Write};
        let headings = ["Chapter 1: The Wall", "Chapter 2: Who Is There?"];
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let body: String = headings
            .iter()
            .map(|h| {
                format!(
                    "<w:p><w:pPr><w:pStyle w:val='Heading1'/></w:pPr><w:r><w:t>{h}</w:t></w:r></w:p>\
                     <w:p><w:r><w:t>Words.</w:t></w:r></w:p>"
                )
            })
            .collect();
        z.start_file(
            "word/document.xml",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        write!(
            z,
            "<w:document xmlns:w='{W}'><w:body>{body}</w:body></w:document>"
        )
        .unwrap();
        let word = read_bytes(
            "heading-marks",
            "draft.docx",
            &z.finish().unwrap().into_inner(),
        );
        let titles = |d: &Draft| -> Vec<String> {
            d.shape.parts[0]
                .chapters
                .iter()
                .map(|c| c.title.clone())
                .collect()
        };
        assert_eq!(titles(&word), headings);
        assert_eq!(outline_of(&word, "heading-marks-word"), headings);
        let markdown: String = headings
            .iter()
            .map(|h| format!("# {h}\n\nWords.\n\n"))
            .collect();
        let markdown = read_bytes("heading-marks", "draft.md", markdown.as_bytes());
        assert_eq!(titles(&markdown), headings);
        assert_eq!(outline_of(&markdown, "heading-marks-md"), headings);
    }

    #[test]
    fn review_failed_import_leaves_no_book_on_the_shelf() {
        let root =
            std::env::temp_dir().join(format!("grimoire-import-blocked-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("manuscript"), "another file").unwrap();
        let draft = read_bytes("review-partial", "draft.txt", b"My scene.");
        assert!(make_book(&root, &draft).is_err());
        assert!(!root.join("project.toml").exists());
        assert_eq!(
            std::fs::read_to_string(root.join("manuscript")).unwrap(),
            "another file"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The manuscript comes last. When something is in its way, what went in
    /// before it goes out again.
    #[test]
    fn an_import_that_stops_halfway_takes_everything_out_again() {
        let dir = std::env::temp_dir().join(format!("grimoire-import-half-{}", std::process::id()));
        let (staging, root) = (dir.join("staging"), dir.join("root"));
        for d in [&staging, &root] {
            std::fs::create_dir_all(d.join("manuscript")).unwrap();
        }
        std::fs::write(staging.join("project.toml"), "title = \"New\"").unwrap();
        std::fs::write(root.join("manuscript/01-Mine.md"), "Mine.").unwrap();
        assert!(move_in(&staging, &root, &mut false).is_err());
        assert!(!root.join("project.toml").exists());
        assert!(staging.join("project.toml").exists());
        let mine = std::fs::read_to_string(root.join("manuscript/01-Mine.md"));
        assert_eq!(mine.unwrap(), "Mine.");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn word_keeps_italics_and_reads_heading_styles_by_name() {
        let body = r#"
            <w:p><w:pPr><w:pStyle w:val="Titel"/></w:pPr><w:r><w:t>The Long Night</w:t></w:r></w:p>
            <w:p><w:pPr><w:pStyle w:val="berschrift1"/></w:pPr><w:r><w:t>The Lamp</w:t></w:r></w:p>
            <w:p><w:r><w:t xml:space="preserve">It was </w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t xml:space="preserve">very </w:t></w:r><w:r><w:t>late.</w:t></w:r></w:p>
            <w:p><w:r><w:t>* * *</w:t></w:r></w:p>
            <w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Morning.</w:t></w:r><w:del><w:r><w:t>gone</w:t></w:r></w:del></w:p>"#;
        let styles = r#"
            <w:style w:type="paragraph" w:styleId="Titel"><w:name w:val="Title"/></w:style>
            <w:style w:type="paragraph" w:styleId="berschrift1"><w:name w:val="heading 1"/></w:style>"#;
        let d = word_with("by-name", body, &[("word/styles.xml", styles)]);
        assert_eq!(d.title, "The Long Night");
        assert_eq!(
            chapters_of(&d),
            [("The Lamp", vec!["It was *very* late.", "**Morning.**"])]
        );
        // With no styles in the file, the names that Word gives them do.
        let d = word(
            "by-id",
            &body
                .replace("Titel", "Title")
                .replace("berschrift1", "Heading2"),
        );
        assert_eq!(d.title, "The Long Night");
        assert_eq!(chapters_of(&d)[0].0, "The Lamp");
    }

    /// Write `bytes` as `name` in a fresh folder for `tag`, and read it in.
    fn read_bytes(tag: &str, name: &str, bytes: &[u8]) -> Draft {
        let d = std::env::temp_dir().join(format!("grimoire-import-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join(name);
        std::fs::write(&path, bytes).unwrap();
        let draft = read(&path).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
        draft
    }

    fn all_text(d: &Draft) -> String {
        d.shape
            .parts
            .iter()
            .flat_map(|p| &p.chapters)
            .flat_map(|c| &c.scenes)
            .map(|s| s.body.as_str())
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    #[test]
    fn text_in_other_encodings_comes_in_as_written() {
        // Windows-1252: curly quotes, an em dash and an accent.
        let d = read_bytes(
            "cp1252",
            "lantern.txt",
            b"Chapter One\r\n\r\n\x93Hello,\x94 she said \x97 caf\xe9 n\x92 all.\r\n",
        );
        assert_eq!(
            all_text(&d),
            "\u{201c}Hello,\u{201d} she said \u{2014} caf\u{e9} n\u{2019} all."
        );

        // A UTF-8 byte order mark doesn't hide the front matter.
        let d = read_bytes(
            "bom8",
            "lantern.md",
            "\u{feff}---\ntitle: The Lantern\n---\n\n# Chapter One\n\nWords here.\n".as_bytes(),
        );
        assert_eq!(d.title, "The Lantern");
        assert_eq!(all_text(&d), "Words here.");

        // UTF-16, both ways round.
        let text = "Chapter One\r\n\r\nCaf\u{e9} \u{201c}noir\u{201d}.\r\n";
        let mut le = vec![0xFF, 0xFE];
        let mut be = vec![0xFE, 0xFF];
        for u in text.encode_utf16() {
            le.extend_from_slice(&u.to_le_bytes());
            be.extend_from_slice(&u.to_be_bytes());
        }
        for (tag, bytes) in [("utf16le", le), ("utf16be", be)] {
            let d = read_bytes(tag, "noir.txt", &bytes);
            assert_eq!(all_text(&d), "Caf\u{e9} \u{201c}noir\u{201d}.", "{tag}");
            assert_eq!(shape_of(&d)[0].1[0].0, "Chapter One", "{tag}");
        }
    }

    #[test]
    fn plain_text_with_a_paragraph_on_each_line_still_finds_its_chapters() {
        let txt = "Chapter One\nIt began with a letter.\nShe read it twice.\nChapter Two\nNo one wrote back.\n";
        let d = build(text_blocks(txt, false), None, "Letters".into());
        assert_eq!(
            shape_of(&d),
            vec![(
                None,
                vec![
                    ("Chapter One".into(), vec!["Scene One".into()]),
                    ("Chapter Two".into(), vec!["Scene One".into()]),
                ]
            )]
        );
        assert_eq!(
            all_text(&d),
            "It began with a letter.\nShe read it twice.\n\nNo one wrote back.",
            "each line stays its own paragraph"
        );
        // A wrapped line that only starts with the word is still prose.
        let txt = "It began with a letter that turned the page on the next\nchapter of her life, and she knew it.\n";
        let d = build(text_blocks(txt, false), None, "Letters".into());
        assert_eq!(d.chapters(), 1);
        assert!(all_text(&d).contains("chapter of her life"));
    }

    #[test]
    fn hard_wrapped_paragraphs_are_joined_back_into_one() {
        let txt = "CHAPTER ONE\n\n\
                   The rain had stopped by the time Ada Quill reached the\n\
                   harbour, and the boats knocked together in the dark like\n\
                   old friends who had run out of things to say.\n\n\
                   She waited at the end of the pier for a long while, counting\n\
                   the lamps along the far shore until she lost her place.\n";
        let d = build(text_blocks(txt, false), None, "Harbour".into());
        assert_eq!(
            all_text(&d),
            "The rain had stopped by the time Ada Quill reached the \
             harbour, and the boats knocked together in the dark like \
             old friends who had run out of things to say.\n\n\
             She waited at the end of the pier for a long while, counting \
             the lamps along the far shore until she lost her place."
        );
        // Short lines with blank lines between them (verse, a list) stay
        // as they are.
        let verse = "The wind\nthe salt\nthe door\n\nand then\nthe tide\n";
        let d = build(text_blocks(verse, false), None, "Verse".into());
        assert_eq!(
            all_text(&d),
            "The wind\nthe salt\nthe door\n\nand then\nthe tide"
        );
    }

    #[test]
    fn only_real_front_matter_is_taken_as_front_matter() {
        let md = "---\ntitle: The Lantern\nauthor: Ada Quill\ntags:\n  - fiction\n---\n\nWords.\n";
        assert_eq!(
            split_frontmatter(md),
            (Some("The Lantern".into()), "\nWords.\n")
        );
        // Prose between two rules is the story, not front matter.
        let story = "---\n\nThe night was cold. She said: not now.\n\n---\n\nMorning came.\n";
        let (front, body) = split_frontmatter(story);
        assert_eq!(front, None);
        assert_eq!(body, story);
        let d = build(text_blocks(body, true), front, "Night".into());
        assert!(all_text(&d).contains("The night was cold. She said: not now."));
        assert!(all_text(&d).contains("Morning came."));
    }

    /// The folder may be the one the terminal stands in, or a drive: a new
    /// folder in its place would leave the writer in one that's gone.
    #[test]
    fn a_draft_goes_into_the_empty_folder_that_is_there() {
        let dir = std::env::temp_dir().join(format!("grimoire-import-here-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.join("Here");
        std::fs::create_dir_all(&root).unwrap();
        #[cfg(unix)]
        let same = {
            use std::os::unix::fs::MetadataExt;
            |p: &Path| std::fs::metadata(p).unwrap().ino()
        };
        #[cfg(windows)]
        let same = |p: &Path| crate::names::file_number(p).map(|n| [n[0], n[1]]);
        let before = same(&root);
        let draft = build(
            text_blocks("# Chapter One\n\nThe lamp went out.\n", true),
            None,
            "The Lamp".into(),
        );
        make_book(&root, &draft).unwrap();
        assert_eq!(same(&root), before, "another folder in its place");
        let p = crate::project::Project::load(&root).unwrap();
        assert!(
            p.nodes
                .iter()
                .any(|n| n.body.contains("The lamp went out."))
        );
        // Nothing is left beside the book, in it or around it.
        for at in [&dir, &root] {
            for e in std::fs::read_dir(at).unwrap() {
                let name = e.unwrap().file_name();
                assert!(!crate::atomic::is_temp(Path::new(&name)), "{name:?}");
            }
        }
        // A second time there are things in it, and they stay.
        assert!(make_book(&root, &draft).is_err());
        assert!(root.join("manuscript").is_dir());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn md(text: &str) -> Draft {
        build(text_blocks(text, true), None, "x".into())
    }

    /// A Markdown file with this text, as it comes in.
    fn md_file(tag: &str, text: &str) -> Draft {
        let d = crate::atomic::drive::scratch(tag);
        let file = d.join("lamp.md");
        std::fs::write(&file, text).unwrap();
        read(&file).unwrap()
    }

    #[test]
    fn notes_at_the_end_of_each_chapter_go_with_their_own_scenes() {
        let d = md_file(
            "notes-again",
            "# Chapter One\n\nThe tide[^1] went out.\n\n***\n\nWren[^2] woke.\n\n\
             [^1]: A low one.\n[^2]: The bird.\n\n\
             # Chapter Two\n\nBo[^1] slept.\n\n***\n\nIt rained.\n\n[^1]: The cat.\n",
        );
        assert_eq!(
            chapters_of(&d),
            [
                (
                    "Chapter One",
                    vec![
                        "The tide[^1] went out.\n\n[^1]: A low one.",
                        "Wren[^2] woke.\n\n[^2]: The bird."
                    ]
                ),
                (
                    "Chapter Two",
                    vec!["Bo[^1] slept.\n\n[^1]: The cat.", "It rained."]
                ),
            ]
        );
    }

    #[test]
    fn a_note_goes_whole_and_with_the_notes_it_mentions() {
        let d = md_file(
            "notes-whole",
            "# One\n\nThe tide[^a] went out.\n\n# Two\n\nThe tide[^A] came in.\n\n***\n\n\
             [^a]: A low one.[^b]\n\n    So said Bo.\n\n[^b]: In June.\n\n[^c]: Nobody asked.\n",
        );
        let note = "[^a]: A low one.[^b]\n\n    So said Bo.\n\n[^b]: In June.";
        assert_eq!(
            chapters_of(&d),
            [
                ("One", vec![&*format!("The tide[^a] went out.\n\n{note}")]),
                (
                    "Two",
                    vec![
                        &*format!("The tide[^A] came in.\n\n{note}"),
                        "[^c]: Nobody asked."
                    ]
                ),
            ]
        );
        // The last scene was there for the notes alone.
        let d = md_file(
            "notes-alone",
            "# One\n\nThe tide[^a] went out.\n\n***\n\n[^a]: A low one.\n",
        );
        assert_eq!(
            chapters_of(&d),
            [("One", vec!["The tide[^a] went out.\n\n[^a]: A low one."])]
        );
    }

    /// Every chapter of the draft counts its notes from 1.
    #[test]
    fn a_note_used_again_in_a_later_scene_is_its_own_chapters() {
        let d = md_file(
            "notes-again-later",
            "# One\n\nThe tide[^1] went out.\n\n[^1]: A low one.\n\n***\n\nIt[^1] came in.\n\n\
             # Two\n\nBo[^1] slept.\n\n[^1]: The cat.\n",
        );
        assert_eq!(
            chapters_of(&d),
            [
                (
                    "One",
                    vec![
                        "The tide[^1] went out.\n\n[^1]: A low one.",
                        "It[^1] came in.\n\n[^1]: A low one."
                    ]
                ),
                ("Two", vec!["Bo[^1] slept.\n\n[^1]: The cat."]),
            ]
        );
    }

    #[test]
    fn a_note_nobody_asked_for_keeps_the_notes_it_mentions() {
        let d = md_file(
            "notes-kept",
            "# One\n\nThe tide[^b] went out.\n\n# Two\n\nIt came in.\n\n\
             [^a]: Background.[^b]\n\n[^b]: In June.[^c]\n\n[^c]: The last one.\n",
        );
        let notes = "[^b]: In June.[^c]\n\n[^c]: The last one.";
        assert_eq!(
            chapters_of(&d),
            [
                ("One", vec![&*format!("The tide[^b] went out.\n\n{notes}")]),
                (
                    "Two",
                    vec![&*format!("It came in.\n\n[^a]: Background.[^b]\n\n{notes}")]
                ),
            ]
        );
    }

    /// Nobody asked for either, so they stand together, once.
    #[test]
    fn a_note_nobody_asked_for_brings_its_own_from_another_scene_once() {
        for (a, b) in [("Context.[^b]", "Detail."), ("Context.[^b]", "Detail.[^a]")] {
            let text =
                format!("# One\n\nIt rained.\n\n[^a]: {a}\n\n# Two\n\nIt snowed.\n\n[^b]: {b}\n");
            let first = format!("It rained.\n\n[^a]: {a}\n\n[^b]: {b}");
            assert_eq!(
                chapters_of(&md_file("notes-once", &text)),
                [("One", vec![&*first]), ("Two", vec!["It snowed."])]
            );
            // The same with the other one first.
            let text = format!(
                "# One\n\nIt snowed.\n\n[^b]: Detail.\n\n# Two\n\nIt rained.\n\n[^a]: {a}\n"
            );
            let last = format!("It rained.\n\n[^a]: {a}\n\n[^b]: Detail.");
            assert_eq!(
                chapters_of(&md_file("notes-once", &text)),
                [("One", vec!["It snowed."]), ("Two", vec![&*last])]
            );
        }
    }

    /// The note it mentions has to stay, and the one with that number is another.
    #[test]
    fn a_note_that_moves_never_mentions_a_strangers_note() {
        for stays in [
            "> [^1]: Second.",
            "[^1]: Second %% with half\n\na comment. %% And this.",
        ] {
            let text = format!(
                "# One\n\nBo[^out] and Wren[^1].\n\n[^1]: First.\n\n\
                 # Two\n\nIt rained.\n\n[^out]: Context.[^1]\n\n{stays}\n"
            );
            let first = "Bo[^out] and Wren[^1].\n\n[^1]: First.\n\n[^out]: Context.[^1-2]";
            assert_eq!(
                chapters_of(&md_file("notes-stranger", &text)),
                [
                    ("One", vec![first]),
                    ("Two", vec![&*format!("It rained.\n\n{stays}")])
                ]
            );
        }
    }

    /// What a note says further down is the note's, whatever it looks like.
    #[test]
    fn a_note_keeps_its_lines_that_look_like_something_else() {
        for more in [
            "    Chapter Two\n    More of it.",
            "    ***\n    More of it.",
            "    More of it.\n    ---\n    And more.",
            "\n    # Not a chapter\n\n    More of it.",
            "\n    Part One\n\n    More of it.",
        ] {
            let note = format!("[^n]: Context for this note.\n{more}");
            let text = format!("# One\n\nThe tide[^n].\n\n{note}\n\n# Two\n\nIt rained.\n");
            let d = md_file("notes-lines", &text);
            assert_eq!(
                chapters_of(&d),
                [
                    ("One", vec![&*format!("The tide[^n].\n\n{note}")]),
                    ("Two", vec!["It rained."]),
                ],
                "{more}"
            );
        }
    }

    /// A note that goes to another chapter takes the notes it mentions along,
    /// and not the ones with the same number there.
    #[test]
    fn a_note_that_moves_still_mentions_its_own_notes() {
        let d = md_file(
            "notes-own",
            "# One\n\nBo[^out] and Wren[^1].\n\n[^1]: First.\n\n\
             # Two\n\nAnn[^1].\n\n[^out]: Context.[^1]\n\n    And so on.[^1]\n\n[^1]: Second.[^out]\n",
        );
        assert_eq!(
            chapters_of(&d),
            [
                (
                    "One",
                    vec![
                        "Bo[^out] and Wren[^1].\n\n[^1]: First.\n\n\
                         [^out]: Context.[^1-2]\n\n    And so on.[^1-2]\n\n[^1-2]: Second.[^out]"
                    ]
                ),
                (
                    "Two",
                    vec![
                        "Ann[^1].\n\n[^out]: Context.[^1]\n\n    And so on.[^1]\n\n[^1]: Second.[^out]"
                    ]
                ),
            ]
        );
    }

    #[test]
    fn a_note_on_a_markdown_heading_stands_under_it() {
        let d = md_file(
            "notes-heading",
            "# The Door[^1]\n\nIt was shut.\n\n# The Key [^9]\n\nIt was lost.\n\n[^1]: Of oak.\n",
        );
        assert_eq!(
            chapters_of(&d),
            [
                ("The Door", vec!["[^1]\n\nIt was shut.\n\n[^1]: Of oak."]),
                ("The Key [^9]", vec!["It was lost."]),
            ]
        );
    }

    /// The same where nothing but its words says that a line is a heading.
    #[test]
    fn a_note_on_a_typed_heading_stands_under_it() {
        let d = md_file(
            "notes-typed-heading",
            "Chapter One[^1]\n\nIt was shut.\n\nChapter Two\nThe Key[^2]\n\nIt was lost.\n\n\
             Chapter Three[^3]\nIt was found.\n\nChapter Four[^4]\nThe Lock\n\nIt held.\n\n\
             [^1]: Of oak.\n[^2]: Of brass.\n[^3]: By Bo.\n[^4]: Of iron.\n",
        );
        assert_eq!(
            chapters_of(&d),
            [
                ("Chapter One", vec!["[^1]\n\nIt was shut.\n\n[^1]: Of oak."]),
                (
                    "Chapter Two: The Key",
                    vec!["[^2]\n\nIt was lost.\n\n[^2]: Of brass."]
                ),
                (
                    "Chapter Three",
                    vec!["[^3]\n\nIt was found.\n\n[^3]: By Bo."]
                ),
                (
                    "Chapter Four: The Lock",
                    vec!["[^4]\n\nIt held.\n\n[^4]: Of iron."]
                ),
            ]
        );
        let d = md_file(
            "notes-counted",
            "1[^1]\n\nIt was shut.\n\n2\n\nIt was lost[^9].\n\n[^1]: Of oak.\n",
        );
        assert_eq!(
            chapters_of(&d),
            [
                ("Chapter 1", vec!["[^1]\n\nIt was shut.\n\n[^1]: Of oak."]),
                ("Chapter 2", vec!["It was lost[^9]."]),
            ]
        );
        // And in Word.
        let noted = "<w:p><w:r><w:t>Chapter One</w:t></w:r>\
                     <w:r><w:footnoteReference w:id='2'/></w:r></w:p>";
        let notes = "<w:footnote w:id='2'><w:p><w:r><w:t>Of oak.</w:t></w:r></w:p></w:footnote>";
        let body = [
            noted,
            &wp("It was shut."),
            &wp("Chapter Two"),
            &wp("It rained."),
        ]
        .concat();
        let d = word_with("notes-typed-word", &body, &[("word/footnotes.xml", notes)]);
        assert_eq!(
            chapters_of(&d),
            [
                (
                    "Chapter One",
                    vec!["[^docx-2]\n\nIt was shut.\n\n[^docx-2]: Of oak."]
                ),
                ("Chapter Two", vec!["It rained."]),
            ]
        );
    }

    /// The scene that held only the notes of others goes, wherever it stood.
    /// One that the writer named stays, with words or without.
    #[test]
    fn a_scene_that_had_only_notes_leaves_no_gap() {
        let scenes = |tag: &str, text: &str| -> Vec<(String, String)> {
            let mut d = md_file(tag, text);
            let chapter = d.shape.parts.remove(0).chapters.remove(0);
            let scenes = chapter.scenes.into_iter();
            scenes.map(|s| (s.title, s.body)).collect()
        };
        let pair = |(a, b): (&str, &str)| (a.to_string(), b.to_string());
        assert_eq!(
            scenes(
                "notes-between",
                "Body[^a]\n\n***\n\n[^a]: Context.\n\n***\n\nLast.\n"
            ),
            [
                ("Scene One", "Body[^a]\n\n[^a]: Context."),
                ("Scene Two", "Last.")
            ]
            .map(pair)
        );
        assert_eq!(
            scenes(
                "notes-named",
                "# Chapter One\n\n## The Door\n\nBody[^a]\n\n## Sources\n\n[^a]: Context.\n\n\
                 ## Scene Three\n\n## Scene Four\n"
            ),
            [
                ("The Door", "Body[^a]\n\n[^a]: Context."),
                ("Sources", ""),
                ("Scene Three", ""),
                ("Scene Four", "")
            ]
            .map(pair)
        );
    }

    /// Lines broken at a fixed width are joined again, and a note is still a note.
    #[test]
    fn notes_line_under_line_in_a_wrapped_draft_stay_apart() {
        let long = "The tide went out past the last of the stones and the lamp";
        let d = md_file(
            "notes-wrapped",
            &format!(
                "# One\n\n{long}[^1]\n{long}[^2]\nburned.\n\n# Two\n\n{long}\n{long}\n{long}\n{long}\n{long}\n{long}\nburned.\n\n\
                 [^1]: A low one.\n[^2]: The old one,\n    of brass.\n"
            ),
        );
        let first = chapters_of(&d)[0].1[0].to_string();
        assert!(
            first.ends_with("burned.\n\n[^1]: A low one.\n\n[^2]: The old one, of brass."),
            "{first}"
        );
        // And what a note says in a paragraph of its own stays the note's.
        let d = md_file(
            "notes-wrapped-more",
            &format!(
                "# One\n\n{long}[^1]\n{long}\n{long}\n{long}\n{long}\n{long}\nburned.\n\n[^1]: A low one.\n\n    So said\n    Bo.\n"
            ),
        );
        let first = chapters_of(&d)[0].1[0].to_string();
        assert!(
            first.ends_with("burned.\n\n[^1]: A low one.\n\n    So said Bo."),
            "{first}"
        );
    }

    #[test]
    fn a_note_goes_to_its_mark_with_a_whole_comment() {
        let text = "# One\n\nThe tide[^1] went out.\n\n# Two\n\nIt rained.\n\n[^1]: A note %% with\n\na comment. %%\n";
        let d = md_file("notes-comment", text);
        let found = chapters_of(&d);
        assert_eq!(found[1], ("Two", vec!["It rained."]));
        let first = found[0].1[0];
        assert!(first.starts_with("The tide[^1] went out.\n\n[^1]: A note %% with\n"));
        let public = crate::notes::strip_notes(first);
        assert_eq!(public.trim(), "The tide[^1] went out.\n\n[^1]: A note");
    }

    #[test]
    fn a_comment_or_source_that_looks_like_a_note_stays_where_it_is() {
        for rest in [
            "%% [^1]: Not yet. %%",
            "```\n[^1]: Not a note.\n```",
            "> [^1]: In a quotation.",
            "[^1]: A note %% with half\n\na comment. %% And this.",
        ] {
            let text = format!("# One\n\nThe tide[^1] went out.\n\n# Two\n\n{rest}\n");
            let d = md_file("notes-not", &text);
            assert_eq!(
                chapters_of(&d),
                [("One", vec!["The tide[^1] went out."]), ("Two", vec![rest])]
            );
        }
    }

    #[test]
    fn what_a_draft_says_at_its_top_goes_to_the_notes() {
        let top = "author: Ada Quill\nsynopsis: |\n  Wren keeps a lamp.\n\n  Ships come.\ntags:\n- sea\n- night";
        let d = md_file(
            "top",
            &format!(
                "---\ntitle: The Lamp\npov:\nstatus: draft\n{top}\n---\n\nBy Ada.\n\n# One\n\nIt burned.\n"
            ),
        );
        assert_eq!(
            (&*d.title, &*d.before),
            ("The Lamp", &*format!("{top}\n\nBy Ada."))
        );
        // A scene of WrOS's own says nothing more there.
        let d = md_file(
            "top-own",
            "---\ntitle: One\npov:\nstatus: draft\nsynopsis:\n---\n\nIt burned.\n",
        );
        assert_eq!(d.before, "");
    }

    fn txt(text: &str) -> Draft {
        build(text_blocks(text, false), None, "x".into())
    }

    fn part_titles(d: &Draft) -> Vec<Option<&str>> {
        d.shape.parts.iter().map(|p| p.title.as_deref()).collect()
    }

    #[test]
    fn a_part_with_nothing_in_it_yet_keeps_its_place() {
        let d = txt(
            "Part One\n\nChapter One\n\nIt was dark.\n\nPart Two: The Ferry\n\nPart Three: The Sea\n",
        );
        assert_eq!(
            part_titles(&d),
            [
                Some("Part One"),
                Some("Part Two: The Ferry"),
                Some("Part Three: The Sea")
            ]
        );
        let kept = outline_of(&d, "empty-parts");
        assert!(kept.iter().any(|t| t == "Part Three: The Sea"), "{kept:?}");
    }

    #[test]
    fn a_title_with_a_line_under_it_is_a_heading() {
        let d = md(
            "Chapter One\n===========\n\nIt was dark.\n\nThe Door\n--------\n\nShe left.\n---\nShe came back.\n",
        );
        let scenes: Vec<_> = d.shape.parts[0].chapters[0]
            .scenes
            .iter()
            .map(|s| (s.title.as_str(), s.body.as_str()))
            .collect();
        assert_eq!(d.shape.parts[0].chapters[0].title, "Chapter One");
        assert_eq!(
            scenes,
            [
                ("Scene One", "It was dark."),
                ("The Door", "She left."),
                ("Scene Three", "She came back.")
            ]
        );
        let d = txt("THE LAMP\n========\n\nChapter One\n-----------\n\nIt was dark.\n");
        assert_eq!(d.title, "THE LAMP");
        assert_eq!(d.before, "");
        assert_eq!(d.shape.parts[0].chapters[0].title, "Chapter One");
        assert_eq!(all_text(&d), "It was dark.");
    }

    #[test]
    fn a_heading_keeps_every_word_and_sign_of_its_own() {
        let d = md("## A Song in C#\n\nShe sang.\n\n## The End of It ##\n\nHe left.\n");
        let titles: Vec<_> = d.shape.parts[0]
            .chapters
            .iter()
            .map(|c| c.title.as_str())
            .collect();
        assert_eq!(titles, ["A Song in C#", "The End of It"]);
        // The file's own title is another one than the heading's.
        let d = read_bytes(
            "two-titles",
            "lamp.md",
            b"---\ntitle: The Lamp\n---\n\n# The Lamp, or the Long Night\n\n## Chapter One\n\nIt was dark.\n",
        );
        assert_eq!(d.title, "The Lamp");
        assert_eq!(d.before, "The Lamp, or the Long Night");
    }

    #[test]
    fn parts_with_names_of_their_own_are_parts() {
        let d = md(
            "# Summer\n\n## Chapter 1\n\nHot.\n\n## Chapter 2\n\nHotter.\n\n# Winter\n\n## Chapter 3\n\nCold.\n\n# Thanks\n\nTo Vess.\n",
        );
        assert_eq!(
            shape_of(&d)
                .iter()
                .map(|(t, c)| (
                    t.as_deref(),
                    c.iter().map(|c| c.0.as_str()).collect::<Vec<_>>()
                ))
                .collect::<Vec<_>>(),
            [
                (Some("Summer"), vec!["Chapter 1", "Chapter 2"]),
                (Some("Winter"), vec!["Chapter 3", "Thanks"]),
            ]
        );
    }

    #[test]
    fn one_wrong_byte_spoils_only_itself() {
        let mut raw = "“Hello,” she said — café.\n\nIt isn".as_bytes().to_vec();
        raw.push(0x92);
        raw.extend("t “over”.\n".as_bytes());
        let d = read_bytes("mixed", "lantern.txt", &raw);
        assert_eq!(
            all_text(&d),
            "“Hello,” she said — café.\n\nIt isn’t “over”."
        );
    }

    #[test]
    fn a_text_from_an_old_mac_has_its_lines_and_its_quotes() {
        let d = read_bytes(
            "old-mac",
            "lantern.txt",
            b"Chapter One\r\r\xd2Hello,\xd3 she said \xd1 caf\x8e n\xd5 all.\r\rHe left.\r",
        );
        assert_eq!(d.shape.parts[0].chapters[0].title, "Chapter One");
        assert_eq!(all_text(&d), "“Hello,” she said — café n’ all.\n\nHe left.");
    }

    #[test]
    fn a_number_in_roman_letters_stays_one() {
        let titles = |text: &str| -> Vec<String> {
            let d = txt(text);
            let parts = d.shape.parts.iter();
            parts
                .flat_map(|p| {
                    let own = p.title.clone().into_iter();
                    own.chain(p.chapters.iter().map(|c| c.title.clone()))
                })
                .collect()
        };
        assert_eq!(
            titles(
                "PART II: THE SEA\n\nCHAPTER III\n\nIt was dark.\n\nCHAPTER IV. THE MIX\n\nHe left.\n\nCHAPTER XLIX - LIV\n\nShe left.\n"
            ),
            [
                "Part II: The Sea",
                "Chapter III",
                "Chapter IV. The Mix",
                "Chapter XLIX - Liv"
            ]
        );
    }

    /// A draft of anything a writer's file may hold, in any order. Each word
    /// that starts with "w" stands in it once.
    fn any_draft(d: &mut crate::dice::Dice, markdown: bool) -> (String, usize) {
        let mut n = 0;
        let mut out = String::new();
        let wrapped = d.often(20);
        let few_signs = d.often(50);
        for _ in 0..1 + d.below(14) {
            let mut some = |most: usize, d: &mut crate::dice::Dice| -> String {
                let many = 1 + d.below(most);
                let words: Vec<String> = (0..many)
                    .map(|_| {
                        n += 1;
                        let (before, after) = match d.below(if few_signs { 40 } else { 12 }) {
                            0 => ("“", "”"),
                            1 => ("*", "*"),
                            2 => ("", ","),
                            3 => ("", "."),
                            4 => ("caf\u{e9} ", " —"),
                            5 => ("", "#"),
                            _ => ("", ""),
                        };
                        format!("{before}w{n}w{after}")
                    })
                    .collect();
                words.join(" ")
            };
            let numbers = ["One", "2", "III", "Twenty-Three", "4."];
            let piece = match d.below(22) {
                0 | 1 => format!("Chapter {}", d.pick(&numbers)),
                2 => format!("Chapter {}: {}", d.pick(&numbers), some(4, d)),
                3 => format!("CHAPTER {}", some(3, d).to_uppercase()),
                4 => format!("Part {}", d.pick(&numbers)),
                5 => format!("PART {}: {}", d.pick(&numbers), some(3, d)),
                6 => d.pick(&["Prologue", "Epilogue", "INTERLUDE"]).to_string(),
                7 | 8 if markdown => format!("{} {}", "#".repeat(1 + d.below(4)), some(4, d)),
                9 if markdown => format!(
                    "{} Chapter {}: {}",
                    "#".repeat(1 + d.below(3)),
                    d.pick(&numbers),
                    some(3, d)
                ),
                10 => {
                    let title = some(4, d);
                    let long = if d.often(50) {
                        title.chars().count()
                    } else {
                        3
                    };
                    format!("{title}\n{}", d.pick(&["=", "-"]).repeat(long))
                }
                11 | 12 => d
                    .pick(&["***", "* * *", "#", "---", "⁂", "~", "§"])
                    .to_string(),
                13 => {
                    let lines: Vec<String> = (0..2 + d.below(3)).map(|_| some(9, d)).collect();
                    lines.join("\n")
                }
                14 => format!("   {}  ", some(6, d)),
                _ => some(30, d),
            };
            out.push_str(&piece);
            out.push_str(match d.below(10) {
                0 => "\n",
                1 => "\n\n\n",
                _ if wrapped => "\n\n",
                _ => "\n\n",
            });
        }
        (out, n)
    }

    /// Every "w17w" of the draft, in the order the book has them. The book's
    /// own title comes first.
    fn marks_in(d: &Draft) -> (Vec<usize>, Vec<usize>) {
        let find = |text: &str| -> Vec<usize> {
            text.to_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter_map(|w| w.strip_prefix('w')?.strip_suffix('w')?.parse().ok())
                .collect()
        };
        let mut inside = find(&d.before);
        for p in &d.shape.parts {
            inside.extend(find(p.title.as_deref().unwrap_or("")));
            for c in &p.chapters {
                inside.extend(find(&c.title));
                for s in &c.scenes {
                    inside.extend(find(&s.title));
                    inside.extend(find(&s.body));
                }
            }
        }
        (find(&d.title), inside)
    }

    #[test]
    fn any_draft_comes_in_with_every_word_once_and_in_order() {
        crate::dice::many(20_000, |seed, d| {
            let markdown = d.often(60);
            let (text, words) = any_draft(d, markdown);
            let front = d.often(20).then(|| "The Lamp".to_string());
            let draft = build(text_blocks(&text, markdown), front, "x".into());
            let (title, inside) = marks_in(&draft);
            let ordered = inside.windows(2).all(|w| w[0] < w[1]);
            let mut all = [title, inside].concat();
            all.sort_unstable();
            assert!(
                ordered && all == (1..=words).collect::<Vec<_>>(),
                "seed {seed}, markdown {markdown}\n{text}\n----\n{:?}\n{:?}\nbefore: {:?}",
                draft.title,
                shape_of(&draft),
                draft.before,
            );
        });
    }

    #[test]
    fn any_text_reads_the_same_however_it_was_saved() {
        crate::dice::many(20_000, |seed, d| {
            let (text, _) = any_draft(d, true);
            let utf16 = |le: bool| -> Vec<u8> {
                text.encode_utf16()
                    .flat_map(|u| if le { u.to_le_bytes() } else { u.to_be_bytes() })
                    .collect()
            };
            // Two or three signs alone don't tell how they were saved.
            let raw: Vec<u8> = match d.below(if text.len() > 20 { 6 } else { 4 }) {
                0 => text.clone().into_bytes(),
                1 => [&[0xEF, 0xBB, 0xBF], text.as_bytes()].concat(),
                2 => [vec![0xFF, 0xFE], utf16(true)].concat(),
                3 => [vec![0xFE, 0xFF], utf16(false)].concat(),
                4 => utf16(true),
                _ => utf16(false),
            };
            assert_eq!(decode(&raw), text, "seed {seed}");
        });
    }

    #[test]
    fn markdown_from_another_program_comes_in_as_it_reads() {
        // A web word processor writes bold headings and a backslash in front
        // of every sign that could mean something.
        let d = md(
            "# **THE LAMP**\n\n## **Chapter 1**\n\nWait\\! It wasn\\'t *the* end\\. 5 \\* 3\\.\n\n\\*\\*\\*\n\nShe left\\-\n\n\\* \\* \\*\n\nHe stayed, in C:\\Lamps.\\\nAnd left\\.\n\n## *Chapter 2:* The ***Argo***\n\nIt sank.\n",
        );
        assert_eq!(d.title, "THE LAMP");
        assert_eq!(
            chapters_of(&d),
            [
                (
                    "Chapter 1",
                    vec![
                        "Wait! It wasn't *the* end. 5 * 3.",
                        "She left-",
                        "He stayed, in C:\\Lamps.\nAnd left."
                    ]
                ),
                ("Chapter 2: The Argo", vec!["It sank."])
            ]
        );
        // In plain text a backslash is one.
        let d = txt("Chapter 1\n\nWait\\! 5 \\* 3.\n");
        assert_eq!(all_text(&d), "Wait\\! 5 \\* 3.");
    }

    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

    /// A Word file made of these parts ("word/document.xml" and its text).
    fn word_file(parts: &[(&str, String)]) -> Vec<u8> {
        use std::io::{Cursor, Write};
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, xml) in parts {
            z.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(xml.as_bytes()).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    /// The draft of a Word file with this inside its body.
    fn word(tag: &str, body: &str) -> Draft {
        word_with(tag, body, &[])
    }

    fn word_with(tag: &str, body: &str, others: &[(&str, &str)]) -> Draft {
        read_bytes(tag, "lamp.docx", &word_bytes(body, others))
    }

    fn word_bytes(body: &str, others: &[(&str, &str)]) -> Vec<u8> {
        let spaces = format!(
            "xmlns:w='{W}' xmlns:mc='http://schemas.openxmlformats.org/markup-compatibility/2006' xmlns:v='urn:schemas-microsoft-com:vml' xmlns:o='urn:schemas-microsoft-com:office:office'"
        );
        let mut parts = vec![(
            "word/document.xml",
            format!("<w:document {spaces}><w:body>{body}</w:body></w:document>"),
        )];
        for (name, inside) in others {
            let kind = name
                .trim_start_matches("word/")
                .trim_end_matches(".xml")
                .to_string();
            parts.push((name, format!("<w:{kind} {spaces}>{inside}</w:{kind}>")));
        }
        word_file(&parts)
    }

    /// A paragraph of plain words.
    fn wp(text: &str) -> String {
        format!("<w:p><w:r><w:t xml:space='preserve'>{text}</w:t></w:r></w:p>")
    }

    /// A paragraph with these properties around its words.
    fn wps(props: &str, text: &str) -> String {
        format!("<w:p><w:pPr>{props}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>")
    }

    /// Each chapter's title with the words of its scenes.
    fn chapters_of(d: &Draft) -> Vec<(&str, Vec<&str>)> {
        d.shape
            .parts
            .iter()
            .flat_map(|p| &p.chapters)
            .map(|c| {
                let scenes = c.scenes.iter().map(|s| s.body.as_str()).collect();
                (c.title.as_str(), scenes)
            })
            .collect()
    }

    #[test]
    fn r6_text_word_numbering_aliases_share_a_definition_and_counter() {
        let lists = "<w:abstractNum w:abstractNumId='02'><w:lvl w:ilvl='0'><w:numFmt w:val='decimal'/><w:lvlText w:val='%1.'/></w:lvl></w:abstractNum>            <w:num w:numId='3'><w:abstractNumId w:val='+2'/><w:lvlOverride w:ilvl='0'><w:startOverride w:val='7'/></w:lvlOverride></w:num>";
        let item = |id, words| {
            wps(
                &format!("<w:numPr><w:numId w:val='{id}'/></w:numPr>"),
                words,
            )
        };
        let d = word_with(
            "numbering-aliases",
            &(item("03", "Seven") + &item("3", "Eight")),
            &[("word/numbering.xml", lists)],
        );
        assert_eq!(chapters_of(&d)[0].1, ["7. Seven\n\n8. Eight"]);
    }

    fn two_items(tag: &str, lists: &str) -> String {
        let item = |words| wps("<w:numPr><w:numId w:val='3'/></w:numPr>", words);
        let body = item("Low") + &item("High");
        let d = word_with(tag, &body, &[("word/numbering.xml", lists)]);
        chapters_of(&d)[0].1[0].to_string()
    }

    /// The format says so, and Word counts that way.
    #[test]
    fn a_word_list_that_doesnt_say_where_it_starts_starts_at_nought() {
        let lists = "<w:abstractNum w:abstractNumId='0'><w:lvl w:ilvl='0'><w:numFmt w:val='decimal'/><w:lvlText w:val='(%1)'/></w:lvl></w:abstractNum>\
            <w:num w:numId='3'><w:abstractNumId w:val='0'/></w:num>";
        assert_eq!(two_items("list-nought", lists), "(0) Low\n\n(1) High");
    }

    /// A list style's own plan has the levels. The others only name the style.
    #[test]
    fn a_word_list_with_a_list_style_keeps_its_numbers() {
        let lists = "<w:abstractNum w:abstractNumId='0'><w:numStyleLink w:val='Steps'/></w:abstractNum>\
            <w:abstractNum w:abstractNumId='1'><w:styleLink w:val='Steps'/><w:lvl w:ilvl='0'><w:start w:val='4'/><w:numFmt w:val='decimal'/><w:lvlText w:val='(%1)'/></w:lvl></w:abstractNum>\
            <w:num w:numId='3'><w:abstractNumId w:val='0'/></w:num><w:num w:numId='4'><w:abstractNumId w:val='1'/></w:num>";
        assert_eq!(two_items("list-style", lists), "(4) Low\n\n(5) High");
        // Two that only name each other have none.
        let lists = "<w:abstractNum w:abstractNumId='0'><w:numStyleLink w:val='A'/><w:styleLink w:val='B'/></w:abstractNum>\
            <w:abstractNum w:abstractNumId='1'><w:numStyleLink w:val='B'/><w:styleLink w:val='A'/></w:abstractNum>\
            <w:num w:numId='3'><w:abstractNumId w:val='0'/></w:num>";
        assert_eq!(two_items("list-round", lists), "Low\n\nHigh");
    }

    /// A list style's numbers come from the list that the style names, and
    /// that list can change some of its plan.
    #[test]
    fn a_word_list_style_keeps_what_its_own_list_changes() {
        let style = "<w:style w:type='numbering' w:styleId='Steps'><w:name w:val='Steps'/><w:pPr><w:numPr><w:numId w:val='4'/></w:numPr></w:pPr></w:style>";
        let count = |tag, own: &str, steps: &str| {
            let lists = format!(
                "<w:abstractNum w:abstractNumId='0'><w:numStyleLink w:val='Steps'/></w:abstractNum>\
                <w:abstractNum w:abstractNumId='1'><w:styleLink w:val='Steps'/><w:lvl w:ilvl='0'><w:start w:val='1'/><w:numFmt w:val='decimal'/><w:lvlText w:val='(%1)'/></w:lvl></w:abstractNum>\
                <w:num w:numId='3'><w:abstractNumId w:val='0'/>{own}</w:num><w:num w:numId='4'><w:abstractNumId w:val='1'/>{steps}</w:num>"
            );
            let item = |words| wps("<w:numPr><w:numId w:val='3'/></w:numPr>", words);
            let parts = [("word/numbering.xml", &*lists), ("word/styles.xml", style)];
            let d = word_with(tag, &(item("Low") + &item("High")), &parts);
            chapters_of(&d)[0].1[0].to_string()
        };
        let start =
            |n| format!("<w:lvlOverride w:ilvl='0'><w:startOverride w:val='{n}'/></w:lvlOverride>");
        let level = "<w:lvlOverride w:ilvl='0'><w:lvl w:ilvl='0'><w:start w:val='2'/><w:numFmt w:val='decimal'/><w:lvlText w:val='[%1]'/></w:lvl></w:lvlOverride>";
        assert_eq!(count("steps", "", ""), "(1) Low\n\n(2) High");
        assert_eq!(count("steps-start", "", &start(5)), "(5) Low\n\n(6) High");
        assert_eq!(
            count("steps-own", &start(8), &start(5)),
            "(8) Low\n\n(9) High"
        );
        // Word doesn't look at the start that stands in a changed level.
        assert_eq!(count("steps-level", "", level), "[1] Low\n\n[2] High");
    }

    /// The lists of these two share a plan: the second says what it changes.
    fn in_two_lists(tag: &str, change: &str, items: &[(u8, u8)]) -> String {
        let level = |at: u8, more: &str| {
            format!(
                "<w:lvl w:ilvl='{at}'><w:start w:val='1'/>{more}<w:numFmt w:val='decimal'/><w:lvlText w:val='%{}.'/></w:lvl>",
                at + 1
            )
        };
        let lists = format!(
            "<w:abstractNum w:abstractNumId='0'>{}{}</w:abstractNum>\
            <w:num w:numId='1'><w:abstractNumId w:val='0'/></w:num>\
            <w:num w:numId='2'><w:abstractNumId w:val='0'/>{change}</w:num>",
            level(0, ""),
            level(1, "<w:lvlRestart w:val='0'/>"),
        );
        let item = |(list, at): &(u8, u8)| {
            wps(
                &format!("<w:numPr><w:ilvl w:val='{at}'/><w:numId w:val='{list}'/></w:numPr>"),
                "x",
            )
        };
        let body: String = items.iter().map(item).collect();
        let d = word_with(tag, &body, &[("word/numbering.xml", &lists)]);
        chapters_of(&d)[0].1[0]
            .replace(". x", "")
            .replace("\n\n", " ")
    }

    #[test]
    fn a_word_list_that_starts_again_counts_on_from_there() {
        let again = "<w:lvlOverride w:ilvl='0'><w:startOverride w:val='1'/></w:lvlOverride>";
        let items = [(1, 0), (1, 0), (2, 0), (1, 0), (2, 0)];
        assert_eq!(in_two_lists("again", again, &items), "1 2 1 2 3");
        let at_five = "<w:lvlOverride w:ilvl='0'><w:startOverride w:val='5'/></w:lvlOverride>";
        assert_eq!(in_two_lists("at-five", at_five, &items), "1 2 5 6 7");
        assert_eq!(in_two_lists("no-change", "", &items), "1 2 3 4 5");
    }

    /// Word doesn't look at the rule for it that stands in a changed level.
    #[test]
    fn a_changed_word_level_goes_on_where_its_plan_says() {
        let change = "<w:lvlOverride w:ilvl='1'><w:lvl w:ilvl='1'><w:start w:val='4'/><w:lvlRestart w:val='1'/><w:numFmt w:val='decimal'/><w:lvlText w:val='%2.'/></w:lvl></w:lvlOverride>";
        let items = [(2, 0), (2, 1), (2, 0), (2, 1)];
        assert_eq!(in_two_lists("changed", change, &items), "1 1 2 2");
    }

    /// Word numbers a paragraph that names no style as the usual one says.
    #[test]
    fn a_word_list_on_the_usual_style_keeps_its_numbers() {
        let style = "<w:style w:type='paragraph' w:default='1' w:styleId='Normal'><w:name w:val='Normal'/><w:pPr><w:numPr><w:numId w:val='3'/></w:numPr></w:pPr></w:style>";
        let lists = "<w:abstractNum w:abstractNumId='0'><w:lvl w:ilvl='0'><w:start w:val='1'/><w:numFmt w:val='decimal'/><w:lvlText w:val='(%1)'/></w:lvl></w:abstractNum>\
            <w:num w:numId='3'><w:abstractNumId w:val='0'/></w:num>";
        let without = wps("<w:numPr><w:numId w:val='0'/></w:numPr>", "Plain");
        let body = wp("Low") + &without + &wps("<w:pStyle w:val='Normal'/>", "High");
        let parts = [("word/numbering.xml", lists), ("word/styles.xml", style)];
        let d = word_with("usual-list", &body, &parts);
        assert_eq!(chapters_of(&d)[0].1, ["(1) Low\n\nPlain\n\n(2) High"]);
    }

    /// Word leaves out a label that wants the number of a deeper level.
    #[test]
    fn a_word_label_with_a_deeper_number_is_left_out() {
        let lists = |label: &str| {
            format!(
                "<w:abstractNum w:abstractNumId='0'><w:lvl w:ilvl='0'><w:start w:val='1'/><w:numFmt w:val='decimal'/><w:lvlText w:val='{label}'/></w:lvl></w:abstractNum>\
                <w:num w:numId='3'><w:abstractNumId w:val='0'/></w:num>"
            )
        };
        assert_eq!(two_items("list-deep", &lists("%1.%2")), "Low\n\nHigh");
        assert_eq!(
            two_items("list-percent", &lists("5% %1:")),
            "5% 1: Low\n\n5% 2: High"
        );
    }

    /// What a list writes are words of the draft too.
    #[test]
    fn a_word_label_is_whole_or_the_draft_is_refused() {
        let lists = |label: &str| {
            format!(
                "<w:abstractNum w:abstractNumId='0'><w:lvl w:ilvl='0'><w:start w:val='1'/><w:numFmt w:val='decimal'/><w:lvlText w:val='{label}'/></w:lvl></w:abstractNum>\
                <w:num w:numId='3'><w:abstractNumId w:val='0'/></w:num>"
            )
        };
        let label = "a".repeat(100);
        assert_eq!(
            two_items("list-long", &lists(&label)),
            format!("{label} Low\n\n{label} High")
        );
        let item = wps("<w:numPr><w:numId w:val='3'/></w:numPr>", "Low");
        let label = lists(&"a".repeat(101));
        let file = word_bytes(&item, &[("word/numbering.xml", &label)]);
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("lamp.docx");
        std::fs::write(&at, file).unwrap();
        assert!(read(&at).is_err());
    }

    #[test]
    fn r6_text_word_part_headings_keep_their_names_and_annotations() {
        let part = |name| {
            format!(
                "<w:p><w:pPr><w:pStyle w:val='Heading1'/></w:pPr><w:r><w:t>{name}</w:t><w:footnoteReference w:id='1'/><w:commentReference w:id='1'/></w:r></w:p>"
            )
        };
        let chapter = |name| wps("<w:pStyle w:val='Heading2'/>", name);
        let body = part("Summer")
            + &chapter("Chapter One")
            + &wp("Warm light.")
            + &part("Winter")
            + &chapter("Chapter Two")
            + &wp("Cold light.");
        let footnote = format!("<w:footnote w:id='1'>{}</w:footnote>", wp("A long day."));
        let comment = format!("<w:comment w:id='1'>{}</w:comment>", wp("Check season."));
        let d = word_with(
            "annotated-parts",
            &body,
            &[
                ("word/footnotes.xml", &footnote),
                ("word/comments.xml", &comment),
            ],
        );
        let parts: Vec<_> = d.shape.parts.iter().map(|p| p.title.as_deref()).collect();
        assert_eq!(parts, [Some("Summer"), Some("Winter")]);
        let chapters = chapters_of(&d);
        assert_eq!(
            chapters.iter().map(|c| c.0).collect::<Vec<_>>(),
            ["Chapter One", "Chapter Two"]
        );
        let first = chapters[0].1.join("\n");
        for words in ["Warm light.", "A long day.", "Check season."] {
            assert!(first.contains(words), "{first}");
        }
    }

    /// The same in a file with no heading styles, where the names are only
    /// typed.
    #[test]
    fn notes_on_a_typed_part_go_to_its_first_chapter() {
        let part = |name| {
            format!(
                "<w:p><w:r><w:t>{name}</w:t><w:footnoteReference w:id='1'/><w:commentReference w:id='1'/></w:r></w:p>"
            )
        };
        let body = part("Part One")
            + &wp("Chapter One")
            + &wp("Warm light.")
            + &part("Part Two")
            + &wp("Chapter Two")
            + &wp("Cold light.");
        let footnote = format!("<w:footnote w:id='1'>{}</w:footnote>", wp("A long day."));
        let comment = format!("<w:comment w:id='1'>{}</w:comment>", wp("Check season."));
        let notes = [
            ("word/footnotes.xml", &*footnote),
            ("word/comments.xml", &*comment),
        ];
        let d = word_with("typed-parts", &body, &notes);
        assert_eq!(part_titles(&d), [Some("Part One"), Some("Part Two")]);
        let chapters = chapters_of(&d);
        assert_eq!(
            chapters.iter().map(|c| c.0).collect::<Vec<_>>(),
            ["Chapter One", "Chapter Two"]
        );
        let first = chapters[0].1.join("\n");
        for words in ["Warm light.", "A long day.", "Check season."] {
            assert!(first.contains(words), "{first}");
        }
    }

    #[test]
    fn r6_text_word_comments_keep_percent_signs_inside_one_note() {
        let body = "<w:p><w:r><w:t>The bell.</w:t><w:commentReference w:id='1'/></w:r></w:p>";
        let comment = format!(
            "<w:comment w:id='1' w:author='A%%B'>{}</w:comment>",
            wp("Keep 50%% and increase by 10%")
        );
        let d = word_with("comment-percent", body, &[("word/comments.xml", &comment)]);
        let chapters = chapters_of(&d);
        let scene = chapters[0].1[0];
        let ranges = crate::notes::note_ranges(scene);
        assert_eq!(ranges.len(), 1, "{scene}");
        let (start, end) = ranges[0];
        assert_eq!(
            &scene[start..end],
            "%% A%\\%B: Keep 50%\\% and increase by 10% %%"
        );
    }

    #[test]
    fn r7_text_markdown_code_cannot_become_an_outline_heading() {
        let d = md("Before.\n\n    Chapter Seven\n\nAfter.\n\n    THE END");
        assert!(d.before.is_empty(), "{:?}", d.before);
        let chapters = chapters_of(&d);
        assert_ne!(chapters[0].0, "Chapter Seven");
        assert_eq!(
            chapters[0].1,
            ["Before.\n\n    Chapter Seven\n\nAfter.\n\n    THE END"]
        );
    }

    #[test]
    fn r7_text_markdown_only_removes_a_backslash_at_a_real_hard_break() {
        let d = md("Use C:\\\n\nThen D:\\\ncontinued here.\n\nNow E:\\");
        let chapters = chapters_of(&d);
        let scene = chapters[0].1[0];
        assert!(scene.contains("Use C:\\\\\n\n"), "{scene}");
        assert!(scene.contains("Then D:\ncontinued here."), "{scene}");
        assert!(scene.trim_end().ends_with("Now E:\\\\"), "{scene}");
    }

    /// Alone at the end of a line it would say that the paragraph goes on.
    #[test]
    fn a_backslash_at_the_end_of_a_line_from_word_stays() {
        let bold = "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Then D:\\</w:t></w:r></w:p>";
        let body = [wp("Use C:\\"), bold.into(), wp("Or E:\\\\"), wp("No more.")].concat();
        let d = word("backslash-at-the-end", &body);
        let said = all_text(&d);
        let lines: Vec<&str> = said.lines().filter(|l| !l.is_empty()).collect();
        let ends = ["Use C:\\", "Then D:\\", "Or E:\\\\", "No more."];
        assert_eq!(lines.len(), ends.len(), "{said}");
        for (line, end) in lines.iter().zip(ends) {
            let face = crate::clean::Line::read(line, crate::clean::At::default());
            let words: String = face.letters().into_iter().collect();
            assert!(words == end && !face.goes_on, "{line:?}: {words}");
        }
    }

    #[test]
    fn a_backslash_at_the_end_of_a_line_in_plain_text_stays() {
        let d = txt("Chapter 1\n\nUse C:\\\n\nThe end.\n");
        let said = all_text(&d);
        let first = said.lines().next().unwrap();
        let face = crate::clean::Line::read(first, crate::clean::At::default());
        let words: String = face.letters().into_iter().collect();
        assert!(words == "Use C:\\" && !face.goes_on, "{said}");
    }

    /// The sign of a note is no bracket of the words before it.
    #[test]
    fn a_note_behind_a_backslash_in_word_stays_a_note() {
        let body =
            "<w:p><w:r><w:t>Use C:\\</w:t></w:r><w:r><w:footnoteReference w:id='2'/></w:r></w:p>";
        let note = format!("<w:footnote w:id='2'>{}</w:footnote>", wp("A drive."));
        let d = word_with("backslash-and-note", body, &[("word/footnotes.xml", &note)]);
        let said = all_text(&d);
        let analysis = crate::footnotes::analyze_footnotes(&said);
        assert!(said.starts_with("Use C:\\\\[^"), "{said}");
        assert_eq!(analysis.references.len(), 1, "{said}");
    }

    #[test]
    fn r7_text_word_headings_in_comments_do_not_end_the_note() {
        let body = "<w:p><w:r><w:t>The bell.</w:t><w:commentReference w:id='1'/></w:r></w:p>";
        let comment = format!(
            "<w:comment w:id='1'>{}{}</w:comment>",
            wps("<w:pStyle w:val='Heading1'/>", "Keep 50%%"),
            wp("And 60%%."),
        );
        let d = word_with(
            "heading-comment-percent",
            body,
            &[("word/comments.xml", &comment)],
        );
        let chapters = chapters_of(&d);
        let scene = chapters[0].1[0];
        let ranges = crate::notes::note_ranges(scene);
        assert_eq!(ranges.len(), 1, "{scene}");
        let (start, end) = ranges[0];
        assert_eq!(&scene[start..end], "%% Comment: Keep 50%\\% And 60%\\%. %%");
    }

    #[test]
    fn r7_text_word_bullets_do_not_become_plain_paragraphs() {
        let list = "<w:numPr><w:ilvl w:val='0'/><w:numId w:val='1'/></w:numPr>";
        let numbering = "<w:abstractNum w:abstractNumId='1'><w:lvl w:ilvl='0'>\
                         <w:numFmt w:val='bullet'/><w:lvlText w:val='•'/></w:lvl></w:abstractNum>\
                         <w:num w:numId='1'><w:abstractNumId w:val='1'/></w:num>";
        let body = format!("{}{}", wps(list, "Map"), wps(list, "Lantern"));
        let d = word_with("word-bullets", &body, &[("word/numbering.xml", numbering)]);
        let chapters = chapters_of(&d);
        assert_eq!(chapters[0].1, ["• Map\n\n• Lantern"]);
    }

    #[test]
    fn r6_text_word_heading_nine_does_not_hide_inferred_chapters() {
        for level in [8, 9] {
            let title = wps(&format!("<w:pStyle w:val='Heading{level}'/>"), "The Lamp");
            let body = title
                + &wp("Chapter One")
                + &wp("Light at dawn.")
                + &wp("Chapter Two")
                + &wp("Rain at dusk.");
            let d = word(&format!("deep-chapter-{level}"), &body);
            assert_eq!(d.title, "The Lamp");
            assert_eq!(
                chapters_of(&d),
                [
                    ("Chapter One", vec!["Light at dawn."]),
                    ("Chapter Two", vec!["Rain at dusk."])
                ]
            );
        }
    }

    #[test]
    fn r5_text_word_matches_numeric_notes_and_comments() {
        let body = "<w:p><w:r><w:t>The lamp.</w:t><w:footnoteReference w:id='7'/><w:endnoteReference w:id='08'/><w:commentReference w:id='+9'/></w:r></w:p>";
        let note = format!("<w:footnote w:id='07'>{}</w:footnote>", wp("Blue wick."));
        let end = format!("<w:endnote w:id='+8'>{}</w:endnote>", wp("Clay rim."));
        let comment = format!("<w:comment w:id='09'>{}</w:comment>", wp("Keep this."));
        let d = word_with(
            "numeric-notes",
            body,
            &[
                ("word/footnotes.xml", &note),
                ("word/endnotes.xml", &end),
                ("word/comments.xml", &comment),
            ],
        );
        let chapters = chapters_of(&d);
        let text = chapters[0].1[0];
        for wanted in [
            "[^docx-7]: Blue wick.",
            "[^docx-end-8]: Clay rim.",
            "Keep this.",
        ] {
            assert!(text.contains(wanted), "{text}");
        }
    }

    #[test]
    fn r5_text_word_keeps_words_at_an_invalid_list_level() {
        let lists = "<w:abstractNum w:abstractNumId='0'><w:lvl w:ilvl='8'><w:numFmt w:val='decimal'/><w:lvlText w:val='%9.'/></w:lvl></w:abstractNum>
            <w:num w:numId='4'><w:abstractNumId w:val='0'/><w:lvlOverride w:ilvl='8'><w:startOverride w:val='12'/></w:lvlOverride></w:num>";
        let item = |n, text| {
            wps(
                &format!("<w:numPr><w:ilvl w:val='{n}'/><w:numId w:val='4'/></w:numPr>"),
                text,
            )
        };
        let body = item(9, "Loose handle.") + &item(8, "Steady flame.");
        let d = word_with("list-level", &body, &[("word/numbering.xml", lists)]);
        assert_eq!(chapters_of(&d)[0].1, ["Loose handle.\n\n12. Steady flame."]);
    }

    /// Not every program numbers them as Word does.
    #[test]
    fn word_notes_without_a_number_keep_their_own_words() {
        let note = |id: &str, t: &str| format!("<w:footnote w:id='{id}'>{}</w:footnote>", wp(t));
        let notes = note("a", "Blue wick.") + &note("b", "Clay rim.");
        let mark = |id: &str| format!("<w:r><w:footnoteReference w:id='{id}'/></w:r>");
        let body = format!(
            "{}<w:p><w:r><w:t>It was dark.</w:t></w:r>{}{}{}</w:p>",
            wp("Chapter One"),
            mark("a"),
            mark("b"),
            mark("a"),
        );
        let d = word_with("odd-notes", &body, &[("word/footnotes.xml", &notes)]);
        assert_eq!(
            chapters_of(&d)[0].1,
            [
                "It was dark.[^docx-unknown][^docx-unknown-2][^docx-unknown]\n\n\
              [^docx-unknown]: Blue wick.\n\n[^docx-unknown-2]: Clay rim."
            ]
        );
    }

    #[test]
    fn r5_text_word_distinguishes_literal_and_actual_note_references() {
        let notes = format!("<w:footnote w:id='7'>{}</w:footnote>", wp("Blue wick."));
        let body = [
            wp("Chapter One"),
            "<w:p><w:r><w:t>Here [^docx-7] is typed.</w:t><w:footnoteReference w:id='7'/></w:r></w:p>".into(),
            wp("Chapter Two"),
            wp("Here [^docx-7] is only typed."),
        ].concat();
        let d = word_with("literal-notes", &body, &[("word/footnotes.xml", &notes)]);
        let chapters = chapters_of(&d);
        assert_eq!(
            chapters[0].1,
            [r"Here \[^docx-7] is typed.[^docx-7]

[^docx-7]: Blue wick."]
        );
        assert_eq!(chapters[1].1, [r"Here \[^docx-7] is only typed."]);
    }

    #[test]
    fn r5_text_markdown_code_keeps_literal_backslashes() {
        let text = r"Before.

```text
C:\
Two \\
# Still inside the fence
```

After.";
        let d = read_bytes("markdown-code", "lamp.md", text.as_bytes());
        let chapters = chapters_of(&d);
        assert_eq!(chapters.len(), 1);
        assert_eq!(chapters[0].1, [text]);
    }

    #[test]
    fn a_chapter_line_that_is_only_bold_in_word_starts_a_chapter() {
        let bold = |t: &str| format!("<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>{t}</w:t></w:r></w:p>");
        let d = word(
            "bold",
            &[
                bold("Chapter One"),
                wp("It was dark."),
                bold("CHAPTER TWO: THE DOOR"),
                wp("She left."),
            ]
            .concat(),
        );
        assert_eq!(
            chapters_of(&d),
            [
                ("Chapter One", vec!["It was dark."]),
                ("Chapter Two: The Door", vec!["She left."])
            ]
        );
    }

    #[test]
    fn chapters_that_are_only_a_number_are_chapters() {
        let d = txt("The Lamp\n\n1\n\nIt was dark.\n\n2\n\nShe left.\n\n3\n\nIt burned.\n");
        assert_eq!(
            chapters_of(&d),
            [
                ("Chapter 1", vec!["It was dark."]),
                ("Chapter 2", vec!["She left."]),
                ("Chapter 3", vec!["It burned."])
            ]
        );
        assert_eq!(d.before, "The Lamp");
        // Numbers that don't count up from one are the story's.
        let d = txt("He looked at the board.\n\n7\n\nThen it changed.\n\n12\n\nHe ran.\n");
        assert_eq!(d.shape.parts[0].chapters.len(), 1);
    }

    #[test]
    fn words_moved_or_boxed_in_word_come_in_once() {
        let moved = "<w:p><w:r><w:t>One.</w:t></w:r></w:p><w:p><w:moveFrom w:id='1'><w:r><w:t>Moved.</w:t></w:r></w:moveFrom></w:p><w:p><w:r><w:t>Two.</w:t></w:r></w:p><w:p><w:moveTo w:id='2'><w:r><w:t>Moved.</w:t></w:r></w:moveTo></w:p>";
        assert_eq!(all_text(&word("moved", moved)), "One.\n\nTwo.\n\nMoved.");
        let inside = "<w:txbxContent><w:p><w:r><w:t>A sign.</w:t></w:r></w:p></w:txbxContent>";
        let boxed = format!(
            "<w:p><w:r><w:t xml:space='preserve'>Before it, </w:t></w:r><w:r><mc:AlternateContent><mc:Choice Requires='wps'>{inside}</mc:Choice><mc:Fallback><w:pict>{inside}</w:pict></mc:Fallback></mc:AlternateContent></w:r><w:r><w:t>after it.</w:t></w:r></w:p>"
        );
        assert_eq!(
            all_text(&word("boxed", &boxed)),
            "Before it, after it.\n\nA sign."
        );
    }

    #[test]
    fn no_two_words_of_a_word_file_grow_together() {
        let d = word(
            "joined",
            "<w:p><w:r><w:t>twenty</w:t><w:noBreakHyphen/><w:t>three</w:t></w:r><w:r><w:br w:type='textWrapping'/><w:t>lamps</w:t></w:r><w:r><w:br w:type='page'/><w:t>and</w:t><w:cr/><w:t>one co</w:t><w:softHyphen/><w:t>rner</w:t></w:r></w:p>",
        );
        assert_eq!(all_text(&d), "twenty-three\nlamps\nand\none corner");
        // A big first letter is a paragraph of its own in the file.
        let d = word(
            "drop-cap",
            &[
                wps("<w:framePr w:dropCap='drop' w:lines='3'/>", "I"),
                wp("t was dark."),
            ]
            .concat(),
        );
        assert_eq!(all_text(&d), "It was dark.");
    }

    #[test]
    fn a_scene_break_that_word_drew_as_a_line_is_one() {
        // `***` and Enter: Word takes the stars away and draws a line under
        // the paragraph above.
        let line =
            "<w:pBdr><w:bottom w:val='dotted' w:sz='24' w:space='1' w:color='auto'/></w:pBdr>";
        let rule = "<w:p><w:r><w:pict><v:rect style='width:0;height:1.5pt' o:hr='t'/></w:pict></w:r></w:p>";
        let d = word(
            "lines",
            &[
                wp("One."),
                wps(line, "Two."),
                wp("Three."),
                wps(line, ""),
                wp("Four."),
                rule.to_string(),
                wp("Five."),
            ]
            .concat(),
        );
        assert_eq!(
            chapters_of(&d),
            [(
                "Chapter One",
                vec!["One.\n\nTwo.", "Three.", "Four.", "Five."]
            )]
        );
    }

    #[test]
    fn a_heading_word_numbers_by_itself_is_a_chapter() {
        let styles = "<w:style w:type='paragraph' w:styleId='Kap'><w:name w:val='Chapter Title'/><w:basedOn w:val='H1'/></w:style><w:style w:type='paragraph' w:styleId='H1'><w:name w:val='heading 1'/><w:pPr><w:numPr><w:numId w:val='3'/></w:numPr><w:outlineLvl w:val='0'/></w:pPr></w:style><w:style w:type='paragraph' w:styleId='Mine'><w:name w:val='My own'/><w:pPr><w:outlineLvl w:val='0'/></w:pPr></w:style>";
        let empty = "<w:p><w:pPr><w:pStyle w:val='Kap'/></w:pPr></w:p>";
        let d = word_with(
            "numbered",
            &[
                empty.to_string(),
                wp("It was dark."),
                wps("<w:pStyle w:val='Kap'/>", "The Door"),
                wp("She left."),
                empty.to_string(),
                wp("It burned."),
                wps("<w:pStyle w:val='Mine'/>", "The Ferry"),
                wp("He stayed."),
            ]
            .concat(),
            &[("word/styles.xml", styles)],
        );
        assert_eq!(
            chapters_of(&d),
            [
                ("Chapter 1", vec!["It was dark."]),
                ("The Door", vec!["She left."]),
                ("Chapter 3", vec!["It burned."]),
                ("The Ferry", vec!["He stayed."])
            ]
        );
    }

    #[test]
    fn a_word_file_with_its_parts_under_other_names_opens() {
        let rels = |targets: &[(&str, &str)]| {
            let each: String = targets
                .iter()
                .map(|(kind, target)| format!("<Relationship Id='r{kind}' Type='http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}' Target='{target}'/>"))
                .collect();
            format!(
                "<Relationships xmlns='http://schemas.openxmlformats.org/package/2006/relationships'>{each}</Relationships>"
            )
        };
        let strict = "http://purl.oclc.org/ooxml/wordprocessingml/main";
        let d = read_bytes(
            "renamed-parts",
            "lamp.docx",
            &word_file(&[
                (
                    "_rels/.rels",
                    rels(&[("officeDocument", "/word/document2.xml")]),
                ),
                (
                    "word/_rels/document2.xml.rels",
                    rels(&[("styles", "styles2.xml"), ("footnotes", "footnotes2.xml")]),
                ),
                (
                    "word/document2.xml",
                    format!(
                        "<w:document xmlns:w='{strict}'><w:body><w:p><w:pPr><w:pStyle w:val='a1'/></w:pPr><w:r><w:t>The Door</w:t></w:r></w:p><w:p><w:r><w:t>It was dark.</w:t><w:footnoteReference w:id='2'/><w:footnoteReference w:id='9'/></w:r></w:p></w:body></w:document>"
                    ),
                ),
                (
                    "word/styles2.xml",
                    format!(
                        "<w:styles xmlns:w='{strict}'><w:style w:type='paragraph' w:styleId='a1'><w:name w:val='heading 1'/></w:style></w:styles>"
                    ),
                ),
                (
                    "word/footnotes2.xml",
                    format!(
                        "<w:footnotes xmlns:w='{strict}'><w:footnote w:id='2'><w:p><w:r><w:t>So they say.</w:t></w:r></w:p></w:footnote></w:footnotes>"
                    ),
                ),
            ]),
        );
        // A note that the file has lost doesn't keep the book out.
        assert_eq!(
            chapters_of(&d),
            [(
                "The Door",
                vec![
                    "It was dark.[^docx-2][^docx-9]\n\n[^docx-2]: So they say.\n\n[^docx-9]: (This note has no words in the Word file.)"
                ]
            )]
        );
    }

    #[test]
    fn r2_text_failed_rollback_keeps_the_staging_folder() {
        let d = tempfile::tempdir().unwrap();
        let draft = word("rollback-r2", &wp("A line."));
        BLOCK_ROLLBACK.set(true);
        let why = format!("{:#}", make_book(d.path(), &draft).unwrap_err());
        let staging = std::fs::read_dir(d.path())
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| crate::atomic::is_temp(p))
            .expect("staged files");
        assert!(why.contains(&*staging.display().to_string()), "{why}");
        assert!(staging.join("manuscript").exists());
    }
    /// Another program can write in the new project before it is all there.
    #[test]
    fn what_was_written_in_a_project_before_its_import_failed_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let draft = word("import-mine", &wp("A line."));
        WRITE_BEFORE_LAST.set(true);
        let why = format!("{:#}", make_book(d.path(), &draft).unwrap_err());
        let staging = std::fs::read_dir(d.path())
            .unwrap()
            .flatten()
            .map(|e| e.path());
        let mut staging = staging.filter(|p| crate::atomic::is_temp(p));
        let staging = staging.next().expect("what was written");
        let about = std::fs::read_to_string(staging.join("project.toml")).unwrap();
        assert!(about.ends_with("# Mine.\n"), "{about}");
        assert!(why.contains(&*staging.display().to_string()), "{why}");

        // With nothing written in it, nothing is left either.
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("book")).unwrap();
        let staging = d.path().join("staged");
        build_import(&staging, &draft).unwrap();
        let root = d.path().join("book");
        std::fs::write(root.join("manuscript"), "Other.").unwrap();
        let mut preserve = false;
        move_in(&staging, &root, &mut preserve).unwrap_err();
        assert!(!preserve);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
    }

    /// Comments can stand in a file with any name, and only that list knows it.
    #[test]
    fn a_word_file_with_a_damaged_list_of_its_parts_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("tide.docx");
        let parts = |rels: &str| {
            let body = "<w:p><w:r><w:t>The tide.</w:t><w:commentReference w:id='1'/></w:r></w:p>";
            let said = wp("Low or high?");
            [
                (
                    "word/document.xml",
                    format!("<w:document xmlns:w='{W}'><w:body>{body}</w:body></w:document>"),
                ),
                (
                    "word/annotations.xml",
                    format!(
                        "<w:comments xmlns:w='{W}'><w:comment w:id='1'>{said}</w:comment></w:comments>"
                    ),
                ),
                ("word/_rels/document.xml.rels", rels.to_string()),
            ]
        };
        let whole = "<Relationships xmlns='http://schemas.openxmlformats.org/package/2006/relationships'><Relationship Id='r1' Type='http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments' Target='annotations.xml'/></Relationships>";
        std::fs::write(&f, word_file(&parts(whole))).unwrap();
        assert!(all_text(&read(&f).unwrap()).contains("Low or high?"));
        std::fs::write(&f, word_file(&parts(&whole[..90]))).unwrap();
        let why = read(&f).unwrap_err().to_string();
        assert!(why.contains("damaged"), "{why}");
    }

    #[test]
    fn r2_text_mixed_word_chunks_are_refused() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("tide.docx");
        let xml = format!(
            "<w:document xmlns:w='{W}'><w:body>{}<w:altChunk/></w:body></w:document>",
            wp("Ordinary.")
        );
        std::fs::write(&f, word_file(&[("word/document.xml", xml)])).unwrap();
        assert!(read(&f).is_err());
    }
    #[test]
    fn r2_text_removed_border_is_not_a_break() {
        let d = word(
            "nil-r2",
            &(wps("<w:pBdr><w:bottom w:val='nil'/></w:pBdr>", "Near.") + &wp("Far.")),
        );
        assert_eq!(d.scenes(), 1);
    }
    #[test]
    fn r2_text_a_styled_ornament_divides_scenes() {
        let d = word(
            "ornament-r2",
            &(wp("Near.")
                + "<w:p><w:pPr><w:outlineLvl w:val='0'/></w:pPr><w:r><w:sym w:font='Wingdings' w:char='F09F'/></w:r></w:p>"
                + &wp("Far.")),
        );
        assert_eq!(d.scenes(), 2);
    }
    #[test]
    fn r2_text_numbering_continues_across_parts() {
        let lists = "<w:abstractNum w:abstractNumId='0'><w:lvl w:ilvl='0'><w:start w:val='1'/><w:lvlText w:val='Part %1'/></w:lvl><w:lvl w:ilvl='1'><w:start w:val='1'/><w:lvlRestart w:val='0'/><w:lvlText w:val='Chapter %2'/></w:lvl></w:abstractNum><w:num w:numId='3'><w:abstractNumId w:val='0'/></w:num>";
        let heading = |at| {
            format!(
                "<w:p><w:pPr><w:numPr><w:ilvl w:val='{at}'/><w:numId w:val='3'/></w:numPr><w:outlineLvl w:val='{at}'/></w:pPr></w:p>"
            )
        };
        let body = [
            heading(0),
            heading(1),
            wp("Near."),
            heading(0),
            heading(1),
            wp("Far."),
        ]
        .concat();
        let d = word_with("restart-r2", &body, &[("word/numbering.xml", lists)]);
        assert_eq!(
            chapters_of(&d),
            [("Chapter 1", vec!["Near."]), ("Chapter 2", vec!["Far."])]
        );
    }
    #[test]
    fn r4_text_style_numbering_has_its_own_level() {
        let styles = "<w:style w:type='paragraph' w:styleId='H'><w:pPr><w:numPr><w:numId w:val='3'/></w:numPr><w:outlineLvl w:val='2'/></w:pPr></w:style>\
            <w:style w:type='paragraph' w:styleId='H2'><w:basedOn w:val='H'/></w:style>";
        let lists = "<w:abstractNum w:abstractNumId='0'><w:lvl w:ilvl='0'><w:pStyle w:val='H'/><w:start w:val='7'/><w:lvlText w:val='Chapter %1'/></w:lvl></w:abstractNum>\
            <w:num w:numId='3'><w:abstractNumId w:val='0'/></w:num>";
        let d = word_with(
            "style-level",
            &(wps("<w:pStyle w:val='H2'/>", "") + &wp("Tide.")),
            &[("word/styles.xml", styles), ("word/numbering.xml", lists)],
        );
        assert_eq!(chapters_of(&d), [("Chapter 7", vec!["Tide."])]);
    }

    #[test]
    fn r4_text_word_headings_keep_lettered_and_roman_numbers() {
        for (kind, start, want) in [
            ("upperLetter", 28, "BB"),
            ("lowerLetter", 2, "b"),
            ("lowerRoman", 6, "vi"),
        ] {
            let lists = format!(
                "<w:abstractNum w:abstractNumId='0'><w:lvl w:ilvl='0'><w:start w:val='{start}'/><w:numFmt w:val='{kind}'/><w:lvlText w:val='Index %1'/></w:lvl></w:abstractNum>\
                <w:num w:numId='3'><w:abstractNumId w:val='0'/></w:num>"
            );
            let d = word_with(
                kind,
                &(wps(
                    "<w:outlineLvl w:val='0'/><w:numPr><w:numId w:val='3'/></w:numPr>",
                    "",
                ) + &wp("Stone.")),
                &[("word/numbering.xml", &lists)],
            );
            assert_eq!(chapters_of(&d)[0].0, format!("Index {want}"));
        }
    }

    #[test]
    fn r4_text_word_lists_use_their_override_text() {
        let lists = "<w:abstractNum w:abstractNumId='0'><w:lvl w:ilvl='0'><w:start w:val='1'/><w:lvlText w:val='Chapter %1'/></w:lvl></w:abstractNum>\
            <w:num w:numId='3'><w:abstractNumId w:val='0'/><w:lvlOverride w:ilvl='0'><w:lvl w:ilvl='0'><w:start w:val='7'/><w:lvlText w:val='Part %1'/></w:lvl></w:lvlOverride></w:num>";
        let d = word_with(
            "override-level",
            &(wps(
                "<w:outlineLvl w:val='0'/><w:numPr><w:numId w:val='3'/></w:numPr>",
                "",
            ) + &wp("Tide.")),
            &[("word/numbering.xml", lists)],
        );
        assert_eq!(d.shape.parts[0].title.as_deref(), Some("Part 1"));
    }

    #[test]
    fn r4_text_word_keeps_unicode_symbols_between_paragraphs() {
        let d = word(
            "unicode-symbols",
            &(wp("Lake.")
                + "<w:p><w:r><w:sym w:font='Cambria Math' w:char='03B1'/></w:r></w:p>"
                + &wp("North.")),
        );
        let chapters = chapters_of(&d);
        assert_eq!(chapters.len(), 1);
        assert_eq!(chapters[0].1, ["Lake.\n\nα\n\nNorth."]);
    }

    #[test]
    fn a_numbered_heading_starts_where_its_list_says() {
        let styles = "<w:style w:type='paragraph' w:styleId='H1'><w:name w:val='heading 1'/><w:pPr><w:numPr><w:numId w:val='3'/></w:numPr><w:outlineLvl w:val='0'/></w:pPr></w:style>";
        // The second list has the plan of the first, and starts at twelve.
        let lists = "<w:abstractNum w:abstractNumId='0'><w:lvl w:ilvl='0'><w:start w:val='7'/><w:numFmt w:val='decimal'/><w:lvlText w:val='Chapter %1'/></w:lvl></w:abstractNum>\
            <w:num w:numId='3'><w:abstractNumId w:val='0'/></w:num>\
            <w:num w:numId='4'><w:abstractNumId w:val='0'/><w:lvlOverride w:ilvl='0'><w:startOverride w:val='12'/></w:lvlOverride></w:num>";
        let one = "<w:p><w:pPr><w:pStyle w:val='H1'/></w:pPr></w:p>";
        let other = "<w:p><w:pPr><w:pStyle w:val='H1'/><w:numPr><w:ilvl w:val='0'/><w:numId w:val='4'/></w:numPr></w:pPr></w:p>";
        let d = word_with(
            "numbered-from",
            &[
                one.to_string(),
                wp("It was dark."),
                one.to_string(),
                wp("She left."),
                other.to_string(),
                wp("It burned."),
                other.to_string(),
                wp("He stayed."),
            ]
            .concat(),
            &[("word/styles.xml", styles), ("word/numbering.xml", lists)],
        );
        assert_eq!(
            chapters_of(&d),
            [
                ("Chapter 7", vec!["It was dark."]),
                ("Chapter 8", vec!["She left."]),
                ("Chapter 12", vec!["It burned."]),
                ("Chapter 13", vec!["He stayed."])
            ]
        );
    }

    #[test]
    fn numbered_lists_import_every_word_and_number_from_word() {
        let lists = "<w:abstractNum w:abstractNumId='0'><w:lvl w:ilvl='0'><w:start w:val='7'/><w:numFmt w:val='decimal'/><w:lvlText w:val='%1.'/></w:lvl></w:abstractNum>\
            <w:num w:numId='3'><w:abstractNumId w:val='0'/></w:num>";
        let item = |words| wps("<w:numPr><w:numId w:val='3'/></w:numPr>", words);
        let d = word_with(
            "numbered-lists",
            &(item("Seven") + &wp("A pause") + &item("Eight")),
            &[("word/numbering.xml", lists)],
        );
        let chapters = chapters_of(&d);
        assert_eq!(chapters[0].1, ["7. Seven\n\nA pause\n\n8. Eight"]);
    }

    /// Some writers indent their lists, and some have a bracket behind a number.
    #[test]
    fn a_list_comes_in_however_it_was_typed() {
        use crate::{clean::Block, editor::Editor};
        let kinds = |text: &str| {
            let d = md_file("list-typed", text);
            let text = chapters_of(&d)[0].1.join("\n\n");
            let mut e = Editor::from_text(&text);
            e.clean = true;
            let of = |word: &str| {
                let y = e.lines.iter().position(|l| l.contains(word));
                let y = y.unwrap_or_else(|| panic!("{word}: {text:?}"));
                (e.face(y).block, e.lines[y].trim_start().to_string())
            };
            (of("First"), of("Second"))
        };
        for list in [
            "1. First\n2. Second",
            "1) First\n2) Second",
            "  1. First\n  2. Second",
            "  1) First\n  2) Second",
            "1.\tFirst\n2.\tSecond",
            "1)\tFirst\n2)\tSecond",
            " 1.  First\n\n 2.  Second",
        ] {
            let (one, two) = (Block::Number(1), Block::Number(2));
            let want = ((one, "1. First".into()), (two, "2. Second".into()));
            assert_eq!(kinds(list), want, "{list:?}");
        }
        // These are words, or belong to another item.
        for (words, want) in [
            ("He had\n 1\\) First\n\nSecond", "1) First"),
            ("1)First\n\nSecond", "1)First"),
            ("- Low\n  1) First\n  2) Second", "1) First"),
            ("- First\n- Second", "- First"),
        ] {
            assert_eq!(kinds(words).0.1, want, "{words:?}");
        }
    }

    #[test]
    fn numbered_lists_import_keep_markdown_prose_escaped() {
        use crate::{clean::Block, editor::Editor};

        let d = read_bytes(
            "numbered-lists-markdown",
            "pages.md",
            b"7. Seven\n8. Eight\n\n1. First\n\n2\\. February\n\n2. Second\n\n1) New list\n2) Continues",
        );
        let chapters = chapters_of(&d);
        let mut editor = Editor::from_text(chapters[0].1[0]);
        editor.clean = true;
        for (text, block) in [
            ("Seven", Block::Text),
            ("Eight", Block::Text),
            ("February", Block::Text),
            ("Second", Block::Number(2)),
            ("New list", Block::Number(1)),
            ("Continues", Block::Number(2)),
        ] {
            let y = editor.lines.iter().position(|l| l.contains(text)).unwrap();
            assert_eq!(editor.face(y).block, block, "{text}");
        }
    }

    #[test]
    fn words_that_only_begin_like_a_note_bring_none_in() {
        let body = [
            "<w:p><w:r><w:t>It was dark.</w:t><w:footnoteReference w:id='7'/></w:r></w:p>".into(),
            wp("***"),
            wp("He typed [^docx-7"),
        ]
        .concat();
        let note =
            "<w:footnote w:id='7'><w:p><w:r><w:t>So they say.</w:t></w:r></w:p></w:footnote>";
        let d = word_with("note-begun", &body, &[("word/footnotes.xml", note)]);
        assert_eq!(
            chapters_of(&d),
            [(
                "Chapter One",
                vec![
                    "It was dark.[^docx-7]\n\n[^docx-7]: So they say.",
                    "He typed [^docx-7"
                ]
            )]
        );
    }

    /// Words in a paragraph, with these properties of their own.
    fn wr(props: &str, text: &str) -> String {
        format!("<w:r><w:rPr>{props}</w:rPr><w:t xml:space='preserve'>{text}</w:t></w:r>")
    }

    #[test]
    fn a_comment_in_word_comes_in_as_a_note() {
        let mark = |id: u8| format!("<w:r><w:commentReference w:id='{id}'/></w:r>");
        let body = [
            format!(
                "<w:p><w:pPr><w:pStyle w:val='Heading1'/></w:pPr>{}{}</w:p>",
                wr("", "The Door"),
                mark(1)
            ),
            format!(
                "<w:p>{}{}{}</w:p>",
                wr("", "It was dark"),
                mark(2),
                wr("", ", and cold. ")
            ),
            format!("<w:p>{}{}</w:p>", wr("", "Chapter Two"), mark(3)),
            wp("She left."),
        ]
        .concat();
        let comments = "
            <w:comment w:id='1' w:author='Ada Quill'><w:p><w:r><w:t>A better name?</w:t></w:r></w:p></w:comment>
            <w:comment w:id='2' w:author='Bo'><w:p><w:r><w:t>How dark? 100%%</w:t></w:r></w:p><w:p><w:r><w:t>Say it.</w:t></w:r></w:p></w:comment>
            <w:comment w:id='3'><w:p><w:r><w:t>Too soon</w:t></w:r></w:p></w:comment>";
        let d = word_with("comments", &body, &[("word/comments.xml", comments)]);
        assert_eq!(d.title, "The Door");
        assert_eq!(
            d.before,
            "%% Ada Quill: A better name? %%\n\nIt was dark %% Bo: How dark? 100%\\% Say it. %%, and cold."
        );
        assert_eq!(
            chapters_of(&d),
            [("Chapter Two", vec!["%% Comment: Too soon %%\n\nShe left."])]
        );
        // They are no words of the story, and the book has them nowhere.
        let story = crate::notes::strip_notes(&d.before);
        assert_eq!(story.trim(), "It was dark, and cold.");
        assert_eq!(d.words(), 5 + 2);
    }

    #[test]
    fn words_that_word_underlines_or_slants_in_a_style_are_in_italics() {
        let body = [
            format!(
                "<w:p>{}{}{}{}</w:p>",
                wr("", "She read "),
                wr("<w:u w:val='single'/>", "The Lamp"),
                wr("<w:u w:val='none'/>", " and "),
                "<w:hyperlink><w:r><w:rPr><w:u w:val='single'/></w:rPr><w:t>lamp.example</w:t></w:r></w:hyperlink>"
            ),
            // A letter that is all in italics, with one word upright.
            format!(
                "<w:p><w:pPr><w:pStyle w:val='letter'/></w:pPr>{}{}{}</w:p>",
                wr("", "Dear Bo, the "),
                wr("<w:rStyle w:val='emph'/>", "Argo"),
                wr("", " is gone.")
            ),
            // One quoted word, and stars that the writer typed.
            format!("<w:p>{}{}</w:p>", wr("<w:i/>", "Never"), wr("", ", he *said*.")),
        ]
        .concat();
        let styles = "
            <w:style w:type='paragraph' w:default='1' w:styleId='plain'><w:name w:val='Normal'/><w:rPr><w:b/></w:rPr></w:style>
            <w:style w:type='paragraph' w:styleId='letter'><w:name w:val='Letter'/><w:basedOn w:val='plain'/><w:rPr><w:i/></w:rPr></w:style>
            <w:style w:type='character' w:styleId='emph'><w:name w:val='Emphasis'/></w:style>";
        let d = word_with("looks", &body, &[("word/styles.xml", styles)]);
        assert_eq!(
            all_text(&d),
            "She read *The Lamp* and lamp.example\n\n*Dear Bo, the* Argo *is gone.*\n\n*Never*, he *said*."
        );
    }

    /// The line under a link is the link's, also where a style draws it.
    #[test]
    fn words_that_a_style_underlines_in_word_are_in_italics() {
        let link = wr("<w:rStyle w:val='link'/>", "lamp.example");
        let body = [
            "<w:p>".to_string(),
            wr("<w:rStyle w:val='title'/>", "The Lamp"),
            wr("", " and "),
            wr("<w:rStyle w:val='based'/>", "The Door"),
            wr("", " and "),
            wr("<w:rStyle w:val='title'/><w:u w:val='none'/>", "a key"),
            wr("", " and "),
            wr("<w:rStyle w:val='plain'/>", "a lock"),
            wr("", " at "),
            link.clone(),
            wr("", " or "),
            format!("<w:hyperlink>{link}</w:hyperlink></w:p>"),
        ]
        .concat();
        let styles = "
            <w:style w:type='character' w:styleId='title'><w:name w:val='Work'/><w:rPr><w:u w:val='single'/></w:rPr></w:style>
            <w:style w:type='character' w:styleId='based'><w:name w:val='Work 2'/><w:basedOn w:val='title'/></w:style>
            <w:style w:type='character' w:styleId='plain'><w:name w:val='Work 3'/><w:basedOn w:val='title'/><w:rPr><w:u w:val='none'/></w:rPr></w:style>
            <w:style w:type='character' w:styleId='link'><w:name w:val='Hyperlink'/><w:rPr><w:u w:val='single'/></w:rPr></w:style>";
        let d = word_with("underlined-style", &body, &[("word/styles.xml", styles)]);
        assert_eq!(
            all_text(&d),
            "*The Lamp* and *The Door* and a key and a lock at lamp.example or lamp.example"
        );
    }

    /// A paragraph's own style can draw the line too. Under all of the book it
    /// would only be how the book looks.
    #[test]
    fn a_paragraph_that_its_style_underlines_in_word_is_in_italics() {
        let body = [
            wps("<w:pStyle w:val='sign'/>", "No lamps"),
            format!(
                "<w:p><w:pPr><w:pStyle w:val='sign'/></w:pPr>{}{}<w:hyperlink>{}</w:hyperlink></w:p>",
                wr("", "No doors"),
                wr("<w:u w:val='none'/>", " at "),
                wr("", "lamp.example")
            ),
            wps("<w:pStyle w:val='bare'/>", "No signs"),
            wp("She read it."),
        ]
        .concat();
        let styles = "
            <w:style w:type='paragraph' w:default='1' w:styleId='usual'><w:name w:val='Normal'/><w:rPr><w:u w:val='single'/></w:rPr></w:style>
            <w:style w:type='paragraph' w:styleId='sign'><w:name w:val='Sign'/><w:rPr><w:u w:val='single'/></w:rPr></w:style>
            <w:style w:type='paragraph' w:styleId='bare'><w:name w:val='Bare'/><w:basedOn w:val='sign'/><w:rPr><w:u w:val='none'/></w:rPr></w:style>";
        let d = word_with("underlined-para", &body, &[("word/styles.xml", styles)]);
        assert_eq!(
            all_text(&d),
            "*No lamps*\n\n*No doors* at lamp.example\n\nNo signs\n\nShe read it."
        );
    }

    #[test]
    fn a_line_that_ends_early_in_word_keeps_its_italics_and_its_place() {
        let br = "<w:r><w:br/></w:r>";
        let d = word(
            "soft-lines",
            &[
                // "Chapter One" and its name on two lines of one heading.
                format!(
                    "<w:p><w:pPr><w:pStyle w:val='Heading1'/></w:pPr>{}{br}{}</w:p>",
                    wr("", "Chapter One"),
                    wr("", "The Door")
                ),
                // A verse, all in italics.
                "<w:p><w:r><w:rPr><w:i/></w:rPr><w:t>The lamp</w:t><w:br/><w:t>is out.</w:t></w:r></w:p>"
                    .into(),
                // A draft whose lines all end that way.
                format!(
                    "<w:p>{}{br}{}{br}{br}{}{br}{}</w:p>",
                    wr("<w:b/>", "Chapter Two"),
                    wr("", "She left."),
                    wr("", "* * *"),
                    wr("", "He stayed.")
                ),
            ]
            .concat(),
        );
        assert_eq!(
            chapters_of(&d),
            [(
                "Chapter One: The Door",
                vec![
                    "*The lamp*\n*is out.*\n\n**Chapter Two**\n\nShe left.",
                    "He stayed."
                ]
            ),]
        );
    }

    #[test]
    fn what_word_shows_beside_or_in_the_words_is_there() {
        let math = "xmlns:m='http://schemas.openxmlformats.org/officeDocument/2006/math'";
        let d = word(
            "beside",
            &[
                "<w:p><w:r><w:ruby><w:rubyPr/><w:rt><w:r><w:t>kanji</w:t></w:r></w:rt><w:rubyBase><w:r><w:t>漢字</w:t></w:r></w:rubyBase></w:ruby></w:r><w:r><w:t>, he wrote.</w:t></w:r></w:p>".to_string(),
                format!("<w:p><w:r><w:t>Then </w:t></w:r><m:oMath {math}><m:r><m:t>a+b</m:t></m:r></m:oMath><w:r><w:t xml:space='preserve'> was all.</w:t></w:r></w:p>"),
                "<w:p><w:r><w:t>Fine </w:t></w:r><w:r><w:sym w:font='Wingdings' w:char='F04A'/></w:r></w:p>".to_string(),
                "<w:p><w:r><w:sym w:font='Wingdings' w:char='F09F'/></w:r></w:p>".to_string(),
                wp("It was 100%% dark."),
                wp("# 5 was his."),
                wp("&gt; or less."),
                wp("❦"),
                wp("The end of it."),
            ]
            .concat(),
        );
        let story = &d.shape.parts[0].chapters[0].scenes;
        let bodies: Vec<&str> = story.iter().map(|s| s.body.as_str()).collect();
        assert_eq!(
            bodies[0],
            "漢字(kanji), he wrote.\n\nThen a+b was all.\n\nFine ☺"
        );
        assert_eq!(
            bodies[1],
            "It was 100%\\% dark.\n\n\\# 5 was his.\n\n\\> or less."
        );
        assert_eq!(bodies[2], "The end of it.");
    }

    #[test]
    fn a_word_file_that_cant_be_read_says_why() {
        let why = |name: &str, bytes: &[u8]| {
            let d = std::env::temp_dir()
                .join(format!("grimoire-import-why-{name}-{}", std::process::id()));
            std::fs::write(&d, bytes).unwrap();
            let path = d.with_extension("docx");
            std::fs::rename(&d, &path).unwrap();
            let said = crate::project::short_reason(&read(&path).unwrap_err());
            std::fs::remove_file(&path).unwrap();
            said
        };
        // An old .doc with a new ending, or one with a password.
        let old = why("old", &[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
        assert!(old.contains("save it as a new .docx"), "{old}");
        assert!(why("text", b"It was dark.").contains("isn't a Word file"));
        let empty = word_file(&[("hello.txt", "Hello.".into())]);
        assert!(why("empty", &empty).contains("no document inside"));
        let cut = word_file(&[("word/document.xml", "<w:document><w:body><w:p>".into())]);
        assert!(why("cut", &cut).contains("damaged"));
    }

    #[test]
    fn chapters_in_words_title_style_are_chapters() {
        let title = |t: &str| wps("<w:pStyle w:val='Title'/>", t);
        let night = "It was dark. ".repeat(30);
        // Every chapter's name in the style that is made for the book's.
        let d = word(
            "titles",
            &[
                title("The Door"),
                wp(night.trim()),
                title("The Ferry"),
                wp("She left."),
            ]
            .concat(),
        );
        assert_eq!(d.title, "Lamp");
        assert_eq!(
            chapters_of(&d),
            [
                ("The Door", vec![night.trim()]),
                ("The Ferry", vec!["She left."])
            ]
        );
        // The book's name first, with a line under it, then its chapters.
        let d = word(
            "titles-and-name",
            &[
                title("The Lamp"),
                wp("by Ada Quill"),
                title("Chapter One"),
                wp("It was dark."),
                title("Chapter Two"),
                wp("She left."),
            ]
            .concat(),
        );
        assert_eq!(
            (d.title.as_str(), d.before.as_str()),
            ("The Lamp", "by Ada Quill")
        );
        assert_eq!(
            chapters_of(&d),
            [
                ("Chapter One", vec!["It was dark."]),
                ("Chapter Two", vec!["She left."])
            ]
        );
        // A name on two lines is one name, with real headings under it.
        let heading = |t: &str| wps("<w:pStyle w:val='Heading1'/>", t);
        let d = word(
            "title-twice",
            &[
                title("The Lamp"),
                title("A Story"),
                heading("One Night"),
                wp("It was dark."),
                heading("One Day"),
                wp("She left."),
            ]
            .concat(),
        );
        assert_eq!(
            (d.title.as_str(), d.before.as_str()),
            ("The Lamp", "A Story")
        );
        assert_eq!(chapters_of(&d)[1], ("One Day", vec!["She left."]));
    }

    /// An old text file breaks its lines at a width, and any word can come to
    /// stand at the start of one.
    #[test]
    fn a_broken_line_that_starts_with_chapter_stays_in_its_paragraph() {
        let story = [
            "It was a long evening, and she had the old book open on her",
            "knees by the fire that the others had let go down. She thought",
            "Chapter Nine the best of them, and it was the one she always",
            "read aloud when there was nobody there to hear her do so. It",
            "was about the sea, and a lamp that somebody had left alight.",
        ];
        let d = txt(&format!(
            "CHAPTER ONE\n\n{}\n\nThen she slept.\n",
            story.join("\n")
        ));
        assert_eq!(
            chapters_of(&d),
            [(
                "Chapter One",
                vec![&*format!("{}\n\nThen she slept.", story.join(" "))]
            )]
        );
    }

    /// The list of chapters at the front of a draft that was saved as text.
    /// Each line of it reads as a chapter with nothing in it.
    #[test]
    fn r3_text_numbers() {
        let story = "Salt and stone. ".repeat(45);
        let draft = txt(&format!(
            "Chapter One\n\nFirst.\n\nChapter Two\n\nNext.\n\nChapter One Hundred\n\n{story}\n\nChapter Two Hundred\n\n{story}"
        ));
        assert_eq!(draft.chapters(), 4);
        assert!(!draft.before.contains("First."));
    }

    #[test]
    fn r3_text_extreme_heading() {
        let body = r#"<w:p><w:pPr><w:pStyle w:val="Deep"/></w:pPr><w:r><w:t>Roads</w:t></w:r></w:p>
            <w:p><w:r><w:t>Chapter One</w:t></w:r></w:p>
            <w:p><w:r><w:t>Stone.</w:t></w:r></w:p>"#;
        let style = r#"<w:style w:type="paragraph" w:styleId="Deep"><w:name w:val="heading 255"/></w:style>"#;
        let draft = word_with("deep-heading", body, &[("word/styles.xml", style)]);
        assert!(
            chapters_of(&draft)
                .iter()
                .any(|(_, scenes)| scenes.iter().any(|s| s.contains("Stone.")))
        );
    }

    /// 99 numbers were written out for each short paragraph.
    #[test]
    fn a_plain_paragraph_is_no_work_for_the_numbers() {
        use crate::manuscript::NUMBERED;
        let work = |text| {
            NUMBERED.set(0);
            let _ = txt(text);
            NUMBERED.get()
        };
        let one = work("She waited.");
        assert_eq!(work("She waited.\n\nShe waited.\n\nShe waited."), one);
        let d = txt("One\n\nShe waited.\n\nTWO\n\nShe waited.");
        assert_eq!(chapters_of(&d).len(), 2, "they are counted");
    }

    #[test]
    fn r3_text_roman_work() {
        ROMANS.set(0);
        let _ = txt("She waited.\n\nShe waited.\n\nShe waited.");
        assert_eq!(ROMANS.get(), 0);
        let _ = txt("II\n\nShe waited.\n\nIII\n\nShe waited.");
        assert_ne!(ROMANS.get(), 0, "they are counted");
    }

    #[test]
    fn r3_text_partial_import() {
        use crate::atomic::drive;
        let d = tempfile::tempdir().unwrap();
        let stage = d.path().join("stage");
        let dest = d.path().join("dest");
        std::fs::create_dir(&stage).unwrap();
        std::fs::create_dir(&dest).unwrap();
        std::fs::write(stage.join("novel.toml"), "title='Lake'").unwrap();
        let _back = drive::that_cant(drive::Cant {
            claim: true,
            ..Default::default()
        });
        drive::when_claimed(|to| {
            let stage = to.parent().unwrap().join("../stage");
            let waiting = std::fs::read_dir(stage)
                .unwrap()
                .flatten()
                .map(|e| e.path())
                .find(|name| std::fs::read(name).is_ok_and(|b| b == b"title='Lake'"))
                .filter(|name| crate::atomic::is_temp(name))
                .expect("the source is waiting under a reserved name");
            std::fs::remove_file(waiting).unwrap();
        });
        let mut preserve = false;
        let err = move_in(&stage, &dest, &mut preserve).unwrap_err();
        assert!(preserve && err.to_string().contains("novel.toml"));
        assert_eq!(
            std::fs::read_to_string(dest.join("novel.toml")).unwrap(),
            "title='Lake'"
        );
    }

    #[test]
    fn a_typed_table_of_contents_makes_no_chapters() {
        let story = "It was dark, and she had the lamp with her. ".repeat(20);
        let story = story.trim();
        let d = txt(&format!(
            "The Lamp\n\nContents\n\nChapter One\t1\nChapter Two . . . . 9\n\
             Chapter Three: The Sea ...... 15\n\n\
             Chapter One\n\n{story}\n\nChapter Two\n\n{story}\n\n\
             Chapter Three: The Sea\n\n{story}\n"
        ));
        assert_eq!(
            chapters_of(&d),
            [
                ("Chapter One", vec![story]),
                ("Chapter Two", vec![story]),
                ("Chapter Three: The Sea", vec![story])
            ]
        );
        assert_eq!(
            d.before,
            "The Lamp\n\nContents\n\nChapter One\t1\n\nChapter Two . . . . 9\n\n\
             Chapter Three: The Sea ...... 15"
        );

        // One that begins again at each part, with names the chapters have on
        // a line of their own.
        let d = txt(&format!(
            "CONTENTS\n\nBOOK THE FIRST\n\n  CHAPTER I    The Door\n  CHAPTER II   The Lamp\n\n\
             BOOK THE SECOND\n\n  CHAPTER I    The Sea\n  CHAPTER II   The Boat\n\n\n\
             BOOK THE FIRST\n\nCHAPTER I.\nThe Door\n\n{story}\n\nCHAPTER II.\nThe Lamp\n\n{story}\n\n\
             BOOK THE SECOND\n\nCHAPTER I.\nThe Sea\n\n{story}\n\nCHAPTER II.\nThe Boat\n\n{story}\n"
        ));
        assert_eq!(
            part_titles(&d),
            [Some("Book The First"), Some("Book The Second")]
        );
        assert_eq!(d.chapters(), 4);
        assert_eq!(d.scenes(), 4);
        assert_eq!(count_words(&d.before), 1 + 2 * 3 + 4 * 4);

        // Chapters with next to nothing in them yet are no table of contents.
        let d = txt(
            "Chapter One\n\nShe finds it.\n\nChapter Two\n\nShe loses it.\n\n\
             Chapter One\n\nShe is back.\n\nChapter Two\n\nShe stays.\n",
        );
        assert_eq!(d.chapters(), 4);
        assert_eq!(d.before, "");
    }

    #[test]
    fn a_chapter_has_the_name_that_stands_under_its_number() {
        let d = txt(
            "CHAPTER I.\nThe Door\n\nIt was dark.\n\nChapter Two\nTHE LAMP\n\nShe left.\n\n\
             PROLOGUE\nBefore the Sea\n\nIt rained.\n\n\
             Chapter Three\nShe had it.\n\nIt burned.\n\n\
             Chapter Four: The End\nOf the World\n\nIt was over.\n",
        );
        assert_eq!(
            chapters_of(&d),
            [
                ("Chapter I: The Door", vec!["It was dark."]),
                ("Chapter Two: THE LAMP", vec!["She left."]),
                ("Prologue: Before the Sea", vec!["It rained."]),
                ("Chapter Three", vec!["She had it.\n\nIt burned."]),
                (
                    "Chapter Four: The End",
                    vec!["Of the World\n\nIt was over."]
                )
            ]
        );
        // In Word, by its style. The same style elsewhere is a line of words.
        let d = word_with(
            "names",
            &[
                wps("<w:pStyle w:val=\"Heading1\"/>", "Chapter One"),
                wps("<w:pStyle w:val=\"X\"/>", "The Door"),
                wp("It was dark."),
                wps("<w:pStyle w:val=\"X\"/>", "A Letter"),
                wps("<w:pStyle w:val=\"Heading1\"/>", "Chapter Two: The Lamp"),
                wps("<w:pStyle w:val=\"X\"/>", "Midnight"),
                wp("She left."),
            ]
            .concat(),
            &[(
                "word/styles.xml",
                "<w:style w:type=\"paragraph\" w:styleId=\"Heading1\"><w:name w:val=\"heading 1\"/></w:style>\
                 <w:style w:type=\"paragraph\" w:styleId=\"X\"><w:name w:val=\"Chapter Title\"/></w:style>",
            )],
        );
        assert_eq!(
            chapters_of(&d),
            [
                ("Chapter One: The Door", vec!["It was dark.\n\nA Letter"]),
                ("Chapter Two: The Lamp", vec!["Midnight\n\nShe left."])
            ]
        );
        // Or with Shift and Enter between the two.
        let d = word(
            "names-typed",
            &[
                "<w:p><w:r><w:t>Chapter One</w:t><w:br/><w:t>The Door</w:t></w:r></w:p>".into(),
                wp("It was dark."),
                wp("Chapter Two"),
                wp("The Lamp"),
                wp("She left."),
            ]
            .concat(),
        );
        assert_eq!(
            chapters_of(&d),
            [
                ("Chapter One: The Door", vec!["It was dark."]),
                ("Chapter Two", vec!["The Lamp\n\nShe left."])
            ]
        );
    }

    /// Capitals are a style only where the number above has them too.
    #[test]
    fn a_name_under_a_chapters_number_keeps_its_capitals() {
        for (txt, name) in [
            ("Chapter One\nNASA\n\nIt was dark.\n", "Chapter One: NASA"),
            (
                "CHAPTER ONE\nTHE DOOR\n\nIt was dark.\n",
                "Chapter One: The Door",
            ),
        ] {
            let d = build(text_blocks(txt, false), None, "Lamp".into());
            assert_eq!(chapters_of(&d), [(name, vec!["It was dark."])]);
        }
    }

    #[test]
    fn a_headings_own_colon_stays() {
        let head = |runs: &str| {
            format!("<w:p><w:pPr><w:pStyle w:val='Heading1'/></w:pPr><w:r>{runs}</w:r></w:p>")
        };
        let d = word(
            "own-colon",
            &[
                head("<w:t>What She Said:</w:t>"),
                wp("It was dark."),
                head("<w:t>The Door</w:t><w:br/>"),
                wp("She left."),
                head("<w:t>The Lamp</w:t><w:br/><w:t>Is Out</w:t>"),
                wp("She came back."),
            ]
            .concat(),
        );
        assert_eq!(
            chapters_of(&d),
            [
                ("What She Said:", vec!["It was dark."]),
                ("The Door", vec!["She left."]),
                ("The Lamp: Is Out", vec!["She came back."]),
            ]
        );
    }

    /// A sentence that only starts like a heading is a sentence.
    #[test]
    fn a_sentence_that_starts_with_chapter_or_part_stays_in_the_story() {
        for line in [
            "Part I liked best.",
            "Part one of the plan went well.",
            "Book two of them a room, please.",
            "Act one more time like that, and you go.",
            "Chapter I wrote last, she said.",
            "Chapter nine was a disaster, and she knew it.",
            "Chapter and verse, she had it all!",
            "“Chapter two is the good one,” he said.",
            "Prologue to all that came next was the rain.",
            "Part of it was hers.",
            "Chapter nine, the long one, she had read twice.",
            "Chapter 3 was a disaster.",
        ] {
            let d = txt(&format!(
                "Chapter One\n\nIt was dark.\n\n{line}\n\nChapter Two\n\nShe left."
            ));
            assert_eq!(
                chapters_of(&d),
                [
                    ("Chapter One", vec![&*format!("It was dark.\n\n{line}")]),
                    ("Chapter Two", vec!["She left."])
                ],
                "{line}"
            );
        }
        for (line, title) in [
            ("Chapter 3 the door", "Chapter 3 the door"),
            ("CHAPTER THE THIRD.", "Chapter The Third."),
            ("Chapter Three. the door.", "Chapter Three. the door."),
            ("Chapter three.", "Chapter three."),
            ("Chapter III: what she saw.", "Chapter III: what she saw."),
            ("Chapter 3 - what she saw!", "Chapter 3 - what she saw!"),
            ("Chapter 3 What she saw.", "Chapter 3 What she saw."),
            ("Prologue: the rain.", "Prologue: the rain."),
            ("Chapter 3. One day later.", "Chapter 3. One day later."),
            (
                "Chapter IX, in which she falls.",
                "Chapter IX, in which she falls.",
            ),
        ] {
            let d = txt(&format!(
                "Chapter One\n\nIt was dark.\n\n{line}\n\nShe left."
            ));
            assert_eq!(
                chapters_of(&d),
                [
                    ("Chapter One", vec!["It was dark."]),
                    (title, vec!["She left."])
                ],
                "{line}"
            );
        }
    }

    /// A Word file of anything, in any order, that is made up as it goes.
    #[derive(Default)]
    struct Paper {
        words: usize,
        ids: usize,
        footnotes: String,
        /// The words of the footnotes.
        noted: Vec<usize>,
        comments: String,
        /// The words of the paragraph before, when its end is deleted.
        joined: Vec<(usize, bool)>,
    }

    impl Paper {
        /// The next one to three words, each of them in the file once.
        fn some(&mut self, d: &mut crate::dice::Dice, into: &mut Vec<usize>) -> String {
            let words: Vec<String> = (0..1 + d.below(3))
                .map(|_| {
                    self.words += 1;
                    into.push(self.words);
                    let (before, after) = *d.pick(&[
                        ("", ""),
                        ("", ""),
                        ("“", "”"),
                        ("", ","),
                        ("*", "*"),
                        ("", "."),
                        ("**", ""),
                    ]);
                    format!("{before}w{}w{after}", self.words)
                })
                .collect();
            words.join(d.pick(&[" ", " ", "-"]))
        }

        fn run(&mut self, d: &mut crate::dice::Dice, into: &mut Vec<usize>) -> String {
            let look = d.pick(&[
                "",
                "",
                "<w:i/>",
                "<w:b/>",
                "<w:i/><w:b/>",
                "<w:u w:val='single'/>",
            ]);
            let between = "<w:br/><w:t> </w:t>|<w:t> </w:t>|<w:tab/>|<w:noBreakHyphen/>|<w:cr/>|<w:t xml:space='preserve'> </w:t><w:br w:type='page'/>";
            let between: Vec<&str> = between.split('|').collect();
            format!(
                "<w:r><w:rPr>{look}</w:rPr><w:t xml:space='preserve'>{}</w:t>{}</w:r>",
                self.some(d, into),
                d.pick(&between)
            )
        }

        fn paragraph(
            &mut self,
            d: &mut crate::dice::Dice,
            deep: usize,
            want: &mut Vec<usize>,
        ) -> String {
            let style = *d.pick(&["", "", "", "", "Heading1", "Heading2", "Title", "Quote"]);
            let mut line = std::mem::take(&mut self.joined);
            let mut boxed: Vec<usize> = Vec::new();
            let mut inside = String::new();
            for _ in 0..d.below(6) {
                let mut here = Vec::new();
                match d.below(16) {
                    0 => inside.push_str("<w:del><w:r><w:delText>gone</w:delText></w:r></w:del>"),
                    1 => inside.push_str("<w:moveFrom><w:r><w:t>gone</w:t></w:r></w:moveFrom>"),
                    2 => inside.push_str("<w:r><w:instrText>gone</w:instrText></w:r>"),
                    3 => {
                        self.ids += 1;
                        let mut words = Vec::new();
                        let note = self.some(d, &mut words);
                        self.noted.append(&mut words);
                        self.footnotes.push_str(&format!(
                            "<w:footnote w:id='{}'><w:p><w:r><w:footnoteRef/><w:t>{note}</w:t></w:r></w:p></w:footnote>",
                            self.ids
                        ));
                        inside.push_str(&format!(
                            "<w:r><w:footnoteReference w:id='{}'/></w:r>",
                            self.ids
                        ));
                    }
                    4 => {
                        self.ids += 1;
                        let note = self.some(d, &mut here);
                        self.comments.push_str(&format!(
                            "<w:comment w:id='{}' w:author='Bo'><w:p><w:r><w:t>{note}</w:t></w:r></w:p></w:comment>",
                            self.ids
                        ));
                        inside.push_str(&format!(
                            "<w:r><w:commentReference w:id='{}'/></w:r>",
                            self.ids
                        ));
                        line.extend(here.drain(..).map(|w| (w, true)));
                    }
                    5 if deep < 3 => {
                        // In the file twice, for new and for old programs.
                        let around = std::mem::take(&mut self.joined);
                        let text = self.blocks(d, deep + 1, &mut boxed);
                        boxed.extend(self.joined.drain(..).map(|w| w.0));
                        self.joined = around;
                        inside.push_str(&format!("<w:r><mc:AlternateContent><mc:Choice><w:drawing><w:txbxContent>{text}</w:txbxContent></w:drawing></mc:Choice><mc:Fallback><w:pict><w:txbxContent>{text}</w:txbxContent></w:pict></mc:Fallback></mc:AlternateContent></w:r>"));
                    }
                    kind => {
                        let run = self.run(d, &mut here);
                        inside.push_str(&match kind {
                            6 => format!("<w:ins>{run}</w:ins>"),
                            7 => format!("<w:moveTo>{run}</w:moveTo>"),
                            8 => format!("<w:hyperlink>{run}</w:hyperlink>"),
                            9 => format!(
                                "<w:sdt><w:sdtPr/><w:sdtContent>{run}</w:sdtContent></w:sdt>"
                            ),
                            10 => format!("<w:smartTag>{run}</w:smartTag>"),
                            _ => run,
                        });
                    }
                }
                line.extend(here.into_iter().map(|w| (w, false)));
            }
            let (big, gone) = (d.often(4), d.often(4));
            let props = format!(
                "{}{}{}{}",
                if big {
                    "<w:framePr w:dropCap='drop'/>"
                } else {
                    ""
                },
                if d.often(5) {
                    "<w:pBdr><w:bottom w:val='single'/></w:pBdr>"
                } else {
                    ""
                },
                if d.often(5) {
                    "<w:numPr><w:numId w:val='1'/></w:numPr>"
                } else {
                    ""
                },
                if gone { "<w:rPr><w:del/></w:rPr>" } else { "" },
            );
            if big || gone {
                want.append(&mut boxed);
                self.joined = line;
            } else {
                // A comment on a heading stands after it.
                if ["Heading1", "Heading2", "Title"].contains(&style) {
                    line.sort_by_key(|w| w.1);
                }
                want.extend(line.into_iter().map(|w| w.0));
                want.append(&mut boxed);
            }
            format!("<w:p><w:pPr><w:pStyle w:val='{style}'/>{props}</w:pPr>{inside}</w:p>")
        }

        fn blocks(
            &mut self,
            d: &mut crate::dice::Dice,
            deep: usize,
            want: &mut Vec<usize>,
        ) -> String {
            let mut out = String::new();
            for _ in 0..1 + d.below(if deep == 0 { 12 } else { 3 }) {
                let piece = match d.below(14) {
                    0 if deep < 3 => {
                        want.extend(self.joined.drain(..).map(|w| w.0));
                        let mut cells = String::new();
                        for _ in 0..1 + d.below(3) {
                            let cell = self.blocks(d, deep + 1, want);
                            want.extend(self.joined.drain(..).map(|w| w.0));
                            cells.push_str(&format!("<w:tc>{cell}</w:tc>"));
                        }
                        format!("<w:tbl><w:tr>{cells}</w:tr></w:tbl>")
                    }
                    1 if deep < 3 => format!(
                        "<w:sdt><w:sdtContent>{}</w:sdtContent></w:sdt>",
                        self.blocks(d, deep + 1, want)
                    ),
                    2 | 3 if self.joined.is_empty() => wp(d.pick(&[
                        "* * *",
                        "#",
                        "Chapter One",
                        "CHAPTER TWO",
                        "Part Two",
                        "",
                        "❦",
                        "3",
                    ])),
                    _ => self.paragraph(d, deep, want),
                };
                out.push_str(&piece);
            }
            out
        }
    }

    #[test]
    fn any_word_file_comes_in_with_every_word_once_and_in_order() {
        crate::dice::many(3_000, |seed, d| {
            let mut paper = Paper::default();
            let mut want = Vec::new();
            let mut body = paper.blocks(d, 0, &mut want);
            want.extend(paper.joined.drain(..).map(|w| w.0));
            body.push_str(&wp(&paper.some(d, &mut want)));
            let others = [
                ("word/footnotes.xml", paper.footnotes.as_str()),
                ("word/comments.xml", paper.comments.as_str()),
            ];
            let draft = word_with(&format!("any-{seed}"), &body, &others);
            // The words of a footnote stand below its scene.
            let (title, all) = marks_in(&draft);
            let (mut noted, inside): (Vec<usize>, Vec<usize>) =
                all.into_iter().partition(|w| paper.noted.contains(w));
            noted.sort_unstable();
            assert_eq!(
                noted, paper.noted,
                "seed {seed}
{body}"
            );
            let expected: Vec<usize> = (want.iter().copied())
                .filter(|w| !title.contains(w))
                .collect();
            let all = format!(
                "{}\n\n{}\n\n{}",
                draft.title,
                draft.before,
                all_text(&draft)
            );
            assert!(
                inside == expected && !all.contains("gone"),
                "seed {seed}\n{body}\n----\ntitle {title:?}\nis   {inside:?}\nwant {expected:?}\n{all}"
            );
        });
    }

    #[test]
    fn a_scene_break_with_a_comment_or_a_style_is_still_one() {
        let d = word_with(
            "break-with-more",
            &[
                wp("One."),
                format!(
                    "<w:p>{}<w:r><w:commentReference w:id='1'/></w:r></w:p>",
                    wr("", "* * *")
                ),
                wp("Two."),
                wps("<w:pStyle w:val='Heading3'/>", "***"),
                wp("Three."),
                wps("<w:pStyle w:val='Title'/>", "#"),
                wp("Four."),
            ]
            .concat(),
            &[(
                "word/comments.xml",
                "<w:comment w:id='1' w:author='Bo'><w:p><w:r><w:t>Here?</w:t></w:r></w:p></w:comment>",
            )],
        );
        assert_eq!(
            chapters_of(&d),
            [(
                "Chapter One",
                vec!["One.", "%% Bo: Here? %%\n\nTwo.", "Three.", "Four."]
            )]
        );
        let d = md("One.\n\n## \\*\\*\\*\n\nTwo.\n\n### * * *\n\nThree.");
        assert_eq!(
            chapters_of(&d),
            [("Chapter One", vec!["One.", "Two.", "Three."])]
        );
    }

    const WRAPPED: &str = "\
She had read the letter so often that the paper was as soft as cloth, and
she knew each word before her eyes came to the place where it stood:
> Dear Mara, I have not much time, and the boat will not wait for me. The
> lamp that you left on the stair is still there, and I have not put out
> the light.
>
> Come home before the ice does. Bring the key with you, and bring Tom as
> well, if he will come.

She folded it along the old lines and put it back in the tin with the rest
of them, where the mice could not get at it.
";

    #[test]
    fn a_letter_in_a_hard_wrapped_draft_loses_no_line_and_no_sign_stays_in_it() {
        for d in [md(WRAPPED), txt(WRAPPED)] {
            assert_eq!(
                all_text(&d),
                "She had read the letter so often that the paper was as soft as cloth, and she knew each word before her eyes came to the place where it stood:\n\
                > Dear Mara, I have not much time, and the boat will not wait for me. The lamp that you left on the stair is still there, and I have not put out the light.\n\
                >\n\
                > Come home before the ice does. Bring the key with you, and bring Tom as well, if he will come.\n\
                \n\
                She folded it along the old lines and put it back in the tin with the rest of them, where the mice could not get at it."
            );
        }
        // The first line has the sign, and the rest of the paragraph has none.
        let lazy = WRAPPED.replace("> lamp that", "lamp that");
        assert_eq!(all_text(&md(&lazy)), all_text(&md(WRAPPED)));
        let twice = WRAPPED.replace("\n> ", "\n> > ").replace("\n>\n", "\n>>\n");
        assert_eq!(all_text(&md(&twice)), all_text(&md(WRAPPED)));
    }

    #[test]
    fn a_quoted_line_with_a_backslash_in_it_stays_a_quote() {
        let d = md("She read.\n\n> Come home\\!\n> > Tom \\- your Tom\n> \\> no quote\n");
        assert_eq!(
            all_text(&d),
            "She read.\n\n> Come home!\n> > Tom - your Tom\n> \\> no quote"
        );
    }

    #[test]
    fn a_line_that_markdown_breaks_on_purpose_stays_a_line() {
        let text = "\
Nobody had sung it since the winter that the harbour froze from wall to wall,
and Mara had to look for the words, one after the other, like dropped pins in
the dark. Her mother had known every verse of it, and so had her mother before
her, and between the two of them they had sung it to half of the children who
were born on that side of the water, in the years when there were children on
that side of the water, and when somebody still lit the lamp above the door at
six, and carried the news down to the boats, and carried the bread up again.

> The lamp is low,  
> the tide is high,\\
> and no one on the stair
> replies.

The board above the door had been painted by somebody who did not like guests:\\
KEEP OUT  
and under that, in chalk and in a much smaller hand, somebody had added please.
";
        assert_eq!(
            all_text(&md(text)),
            "Nobody had sung it since the winter that the harbour froze from wall to wall, and Mara had to look for the words, one after the other, like dropped pins in the dark. Her mother had known every verse of it, and so had her mother before her, and between the two of them they had sung it to half of the children who were born on that side of the water, in the years when there were children on that side of the water, and when somebody still lit the lamp above the door at six, and carried the news down to the boats, and carried the bread up again.\n\n\
            > The lamp is low,\n\
            > the tide is high,\n\
            > and no one on the stair replies.\n\n\
            The board above the door had been painted by somebody who did not like guests:\n\
            KEEP OUT\n\
            and under that, in chalk and in a much smaller hand, somebody had added please."
        );
        // In plain text the signs are only what they are.
        let plain = all_text(&txt(text));
        assert!(plain.contains("the tide is high,\\ and no one"), "{plain}");
    }

    /// The styles of a word processor that speaks German: only the names of
    /// its own styles are the same everywhere.
    const QUOTE_STYLES: &str = "<w:style w:type='paragraph' w:default='1' w:styleId='plain'><w:name w:val='Normal'/></w:style>\
        <w:style w:type='paragraph' w:styleId='Zitat'><w:name w:val='Quote'/><w:basedOn w:val='plain'/></w:style>\
        <w:style w:type='paragraph' w:styleId='lied'><w:name w:val='Lied'/><w:basedOn w:val='Zitat'/></w:style>\
        <w:style w:type='paragraph' w:styleId='vers'><w:name w:val='Verse'/><w:basedOn w:val='plain'/></w:style>";

    /// Paragraphs of a Word file in the style `id`: one for each line.
    fn styled(id: &str, lines: &[&str]) -> String {
        let props = format!("<w:pStyle w:val='{id}'/>");
        lines.iter().map(|l| wps(&props, l)).collect()
    }

    #[test]
    fn a_quote_in_a_word_draft_comes_in_as_a_quote() {
        let verses = ["The lamp is low,", "the tide is high.", "", "Nobody comes."];
        for id in ["Zitat", "lied", "vers"] {
            let body = format!(
                "{}{}{}{}{}",
                wp("She read it out."),
                styled(id, &verses),
                wp("Then she put it away."),
                styled(id, &["Come home."]),
                ["That was all.", "It rained.", "She slept."]
                    .map(wp)
                    .concat(),
            );
            let d = word_with(
                &format!("quote-{id}"),
                &body,
                &[("word/styles.xml", QUOTE_STYLES)],
            );
            assert_eq!(
                all_text(&d),
                "She read it out.\n\n\
                > The lamp is low,\n\
                > the tide is high.\n\n\
                > Nobody comes.\n\n\
                Then she put it away.\n\n\
                > Come home.\n\n\
                That was all.\n\n\
                It rained.\n\n\
                She slept."
            );
        }
        // A file with no list of styles: their ids are all there is.
        let body = wp("She read.")
            + &styled("Quote", &verses)
            + &["Then she slept.", "It rained."].map(wp).concat();
        let d = word_with("quote-no-styles", &body, &[]);
        assert_eq!(
            all_text(&d),
            "She read.\n\n> The lamp is low,\n> the tide is high.\n\n> Nobody comes.\n\nThen she slept.\n\nIt rained."
        );
    }

    #[test]
    fn the_lines_of_a_quoted_paragraph_stay_together_and_two_of_them_apart() {
        let verse = |a: &str, b: &str| {
            format!(
                "<w:p><w:pPr><w:pStyle w:val='Zitat'/></w:pPr><w:r><w:t>{a}</w:t><w:br/><w:t>{b}</w:t></w:r></w:p>"
            )
        };
        let body = [
            wp("She sang."),
            verse("The lamp is low,", "the tide is high."),
            verse("Nobody comes,", "and nobody goes."),
            wp("It was late. She sat down on the stair and she waited."),
        ];
        let styles = [("word/styles.xml", QUOTE_STYLES)];
        let d = word_with("quote-verses", &body.concat(), &styles);
        assert_eq!(
            all_text(&d),
            "She sang.\n\n\
            > The lamp is low,\n> the tide is high.\n\n\
            > Nobody comes,\n> and nobody goes.\n\n\
            It was late. She sat down on the stair and she waited."
        );
    }

    #[test]
    fn a_comment_on_a_line_of_a_song_doesnt_end_the_verse() {
        let line = |text: &str, more: &str| {
            format!(
                "<w:p><w:pPr><w:pStyle w:val='Zitat'/></w:pPr><w:r><w:t>{text}</w:t></w:r>{more}</w:p>"
            )
        };
        let body = [
            wp("She sang."),
            line("The lamp is low,", ""),
            line(
                "the tide is high,",
                "<w:r><w:commentReference w:id='1'/></w:r>",
            ),
            line("nobody comes.", ""),
            wp("It was late."),
            wp("She sat down."),
            wp("She waited."),
        ];
        let comment = "<w:comment w:id='1' w:author='Bo'><w:p><w:r><w:t>Too loud?</w:t></w:r></w:p></w:comment>";
        let d = word_with(
            "quote-comment",
            &body.concat(),
            &[
                ("word/styles.xml", QUOTE_STYLES),
                ("word/comments.xml", comment),
            ],
        );
        assert_eq!(
            all_text(&d),
            "She sang.\n\n\
            > The lamp is low,\n> the tide is high, %% Bo: Too loud? %%\n> nobody comes.\n\n\
            It was late.\n\nShe sat down.\n\nShe waited."
        );
    }

    #[test]
    fn a_style_for_quotes_hides_no_chapter_and_no_break() {
        let styles = [("word/styles.xml", QUOTE_STYLES)];
        let body = [
            wp("Chapter One"),
            wp("One."),
            styled("Zitat", &["***"]),
            wp("Two."),
            styled("Zitat", &["Chapter Two"]),
            wp("Three."),
            wp("Four."),
        ];
        let d = word_with("quote-chapter", &body.concat(), &styles);
        assert_eq!(
            chapters_of(&d),
            [
                ("Chapter One", vec!["One.", "Two."]),
                ("Chapter Two", vec!["Three.\n\nFour."]),
            ]
        );
        // Somebody wrote the whole book in it: then it's how the book looks.
        let body = styled("Zitat", &["One.", "Two.", "Three."]) + &wp("Four.");
        let d = word_with("quote-whole-book", &body, &styles);
        assert_eq!(all_text(&d), "One.\n\nTwo.\n\nThree.\n\nFour.");
    }
}
