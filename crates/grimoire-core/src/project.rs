//! Manuscript model: a project is a directory tree of plain Markdown files.
//!
//! Structure on disk is the source of truth — no central index to conflict in git:
//!
//!   project.toml                   project metadata
//!   Project-Format.md              how the project is laid out
//!   manuscript/01-Page-One/01-Chapter-One/01-the-archive.md
//!   characters/wren.md
//!   places/  front-matter/  notes/  research/  template-sheets/
//!
//! Each of those is a section of the tree ([`Area`]), in that order, with the
//! trash last. Directories are containers (pages, chapters). `.md` files are
//! scenes, notes and documents.
//! Ordering comes from the filename; a leading `01-` is stripped for display.
//! Scene metadata lives in YAML frontmatter, which we preserve verbatim so
//! Obsidian and anything else can read and write it without us mangling it.

use crate::front::{self, eol_of, get as front_get, one_line};
pub use crate::front::{get as front_scalar, set as set_front, set_list as set_front_list};
use crate::moving::{self, increment_number, split_number, tree_entries};
pub use crate::moving::{Moved, Spot, move_item, move_to, order_names, spot_for};
use crate::novel_toml;
use crate::project_files::{self, FileKind};
use crate::submission::{Choice as _, Contact, Manuscript};
use crate::sync::{self, Fingerprint, SaveOutcome, Stat};
use crate::{atomic, history, names};
use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use toml::Value;

/// The local Git rule created when WrOS starts a project.
pub const DEFAULT_GITIGNORE: &str = ".grimoire/\n";

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectMeta {
    pub title: String,
    pub author: String,
    pub draft: String,
    pub template: String,
    pub export_profile: String,
    /// Stable Outline tag identity for the project's side pane.
    pub outline_tag: Option<String>,
    pub mla: MlaDetails,
    pub target_words: usize,
    pub daily_target: usize,
    /// The day the writer would like to be done by, if there is one.
    pub finish_by: Option<chrono::NaiveDate>,
    /// What this book calls its largest division: "Part", or "Act", or "Book".
    /// Names new ones, and the app says it back to you everywhere.
    pub part_label: String,
    /// The order of the tree's sections, by [`Area::key`], when it's been
    /// rearranged. Missing ones follow in the usual order; the trash is last.
    pub sections: Vec<String>,
    /// The title page's contact block (`[contact]`).
    pub contact: Contact,
    /// How the submission manuscript looks (`[manuscript]`).
    pub manuscript: Manuscript,
    /// `[ebook]`: what the EPUB says about itself.
    pub ebook: EbookMeta,
    /// `[paperback]`: how the print edition is laid out.
    pub paperback: PaperbackMeta,
}

impl<'de> Deserialize<'de> for ProjectMeta {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Value::deserialize(d).map(|v| ProjectMeta::from_value(&v))
    }
}

/// A date in the settings, quoted or not. Anything else is no date.
fn day(v: &Value, key: &str) -> Option<chrono::NaiveDate> {
    let words = novel_toml::words(v, key)?;
    chrono::NaiveDate::parse_from_str(&words, "%Y-%m-%d").ok()
}

/// `[ebook]` in novel.toml. Every field is optional; an EPUB is valid
/// without any of them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EbookMeta {
    /// BCP 47, e.g. `en`, `en-GB`, `fr`. Empty means `en`.
    pub language: String,
    pub publisher: String,
    /// With or without hyphens; carried as a second identifier.
    pub isbn: String,
    /// The blurb readers see in their library.
    pub description: String,
    pub subjects: Vec<String>,
    pub series: String,
    /// This book's place in `series`.
    pub series_number: Option<f64>,
    /// e.g. "All rights reserved."
    pub rights: String,
    /// Publication date, `YYYY-MM-DD` (or just the year).
    pub published: String,
    /// A cover image, relative to the book. Empty means look for
    /// `cover.jpg` / `cover.png` in the book or its Ebook front matter.
    pub cover: String,
}

impl EbookMeta {
    fn from_value(v: &Value) -> EbookMeta {
        let words = |key| novel_toml::words(v, key).unwrap_or_default();
        EbookMeta {
            language: words("language"),
            publisher: words("publisher"),
            isbn: words("isbn"),
            description: words("description"),
            subjects: novel_toml::items(v, "subjects", ','),
            series: words("series"),
            series_number: novel_toml::figure(v, "series_number"),
            rights: words("rights"),
            published: words("published"),
            cover: words("cover"),
        }
    }

    pub fn language(&self) -> &str {
        let l = self.language.trim();
        if l.is_empty() { "en" } else { l }
    }
}

/// `[paperback]` in novel.toml.
#[derive(Debug, Clone, PartialEq)]
pub struct PaperbackMeta {
    /// `5x8`, `5.25x8`, `5.5x8.5` or `6x9` (inches).
    pub trim: String,
    /// The text face. Word and LibreOffice substitute when it's missing.
    pub font: String,
    /// Point size of the text.
    pub size: f64,
    /// What sits centred between scenes.
    pub ornament: String,
    /// A two-line drop cap on each chapter's first letter; otherwise its
    /// first words in small capitals.
    pub drop_cap: bool,
}

impl Default for PaperbackMeta {
    fn default() -> Self {
        Self {
            trim: "6x9".into(),
            font: "Garamond".into(),
            size: 11.0,
            ornament: "* * *".into(),
            drop_cap: false,
        }
    }
}

impl PaperbackMeta {
    fn from_value(v: &Value) -> PaperbackMeta {
        let usual = PaperbackMeta::default();
        PaperbackMeta {
            trim: novel_toml::words(v, "trim").unwrap_or(usual.trim),
            font: novel_toml::words(v, "font").unwrap_or(usual.font),
            size: novel_toml::figure(v, "size").unwrap_or(usual.size),
            ornament: novel_toml::words(v, "ornament").unwrap_or(usual.ornament),
            drop_cap: novel_toml::yes(v, "drop_cap").unwrap_or(usual.drop_cap),
        }
    }
}

impl Default for ProjectMeta {
    fn default() -> Self {
        Self {
            title: "Untitled".into(),
            author: String::new(),
            draft: String::new(),
            template: String::new(),
            export_profile: String::new(),
            outline_tag: None,
            mla: MlaDetails::default(),
            target_words: 80_000,
            daily_target: 1_000,
            finish_by: None,
            part_label: "Part".into(),
            sections: Vec::new(),
            contact: Contact::default(),
            manuscript: Manuscript::default(),
            ebook: EbookMeta::default(),
            paperback: PaperbackMeta::default(),
        }
    }
}

impl ProjectMeta {
    pub(crate) fn from_settings(text: &str) -> std::result::Result<Self, toml::de::Error> {
        let mut settings: toml::Table = toml::from_str(text)?;
        if let Some(tag) = settings.remove("brain_tag")
            && !settings.contains_key("outline_tag")
        {
            settings.insert("outline_tag".into(), tag);
        }
        Ok(ProjectMeta::from_value(&Value::Table(settings)))
    }

    pub fn uses_mla(&self) -> bool {
        self.export_profile == "mla-9"
    }

    /// A piece in sections with no chapters: an essay or an article.
    pub fn is_essay(&self) -> bool {
        self.template == "essay"
    }

    /// What a new chapter is called: a book of poems is made of poems.
    pub fn chapter_word(&self) -> &'static str {
        match self.template.as_str() {
            "poetry" => "Poem",
            _ => "Chapter",
        }
    }

    /// What `n` makes in the manuscript.
    pub fn scene_noun(&self) -> &'static str {
        match self.template.as_str() {
            "essay" | "non-fiction" => "section",
            "poetry" => "page",
            _ => "scene",
        }
    }

    /// Read key by key. A value of the wrong kind (a number where words
    /// belong, a typo) leaves that one setting as usual; it's never a reason
    /// to lose the others.
    fn from_value(v: &Value) -> ProjectMeta {
        let usual = ProjectMeta::default();
        let words = |key, usual| novel_toml::words(v, key).unwrap_or(usual);
        let count = |key, usual| match (v.get(key), novel_toml::figure(v, key)) {
            (Some(Value::Integer(n)), _) => usize::try_from(*n).unwrap_or(usual),
            (_, Some(n)) if n >= 0.0 => n as usize,
            _ => usual,
        };
        let empty = Value::Table(toml::Table::new());
        let table = |key| v.get(key).unwrap_or(&empty);
        ProjectMeta {
            title: words("title", usual.title),
            author: words("author", usual.author),
            draft: words("draft", usual.draft),
            template: words("template", usual.template),
            export_profile: words("export_profile", usual.export_profile),
            outline_tag: novel_toml::words(v, "outline_tag"),
            mla: MlaDetails::from_value(table("mla")),
            target_words: count("target_words", usual.target_words),
            daily_target: count("daily_target", usual.daily_target),
            finish_by: day(v, "finish_by"),
            part_label: words("part_label", usual.part_label),
            sections: novel_toml::items(v, "sections", ','),
            contact: Contact::from_value(table("contact")),
            manuscript: Manuscript::from_value(table("manuscript")),
            ebook: EbookMeta::from_value(table("ebook")),
            paperback: PaperbackMeta::from_value(table("paperback")),
        }
    }

    /// Every setting a box can change, the way the settings file keeps it.
    pub(crate) fn settings(&self) -> Vec<novel_toml::Setting> {
        let words = |s: &str| Some(Value::from(s.trim()));
        let count = |n: usize| Some(Value::from(n as i64));
        let (c, m) = (&self.contact, &self.manuscript);
        let (e, p) = (&self.ebook, &self.paperback);
        vec![
            ("", "title", words(&self.title)),
            ("", "author", words(&self.author)),
            ("", "target_words", count(self.target_words)),
            ("", "daily_target", count(self.daily_target)),
            (
                "",
                "finish_by",
                self.finish_by.map(|d| Value::from(d.to_string())),
            ),
            ("", "part_label", words(&self.part_label)),
            ("contact", "legal_name", words(&c.legal_name)),
            ("contact", "address", Some(novel_toml::list(&c.address))),
            ("contact", "phone", words(&c.phone)),
            ("contact", "email", words(&c.email)),
            ("contact", "agent", Some(novel_toml::list(&c.agent))),
            ("manuscript", "format", words(m.format.key())),
            ("manuscript", "paper", words(m.paper.key())),
            ("manuscript", "spacing", words(m.spacing.key())),
            (
                "manuscript",
                "chapter_heading",
                words(m.chapter_heading.key()),
            ),
            (
                "manuscript",
                "first_paragraph",
                words(m.first_paragraph.key()),
            ),
            ("manuscript", "ending", words(m.ending.key())),
            ("manuscript", "header_keyword", words(&m.header_keyword)),
            ("manuscript", "spaced_hyphen", words(m.spaced_hyphen.key())),
            ("ebook", "language", words(&e.language)),
            ("ebook", "publisher", words(&e.publisher)),
            ("ebook", "isbn", words(&e.isbn)),
            ("ebook", "description", words(&e.description)),
            ("ebook", "subjects", Some(novel_toml::list(&e.subjects))),
            ("ebook", "series", words(&e.series)),
            ("ebook", "series_number", e.series_number.map(Value::from)),
            ("ebook", "rights", words(&e.rights)),
            ("ebook", "published", words(&e.published)),
            ("ebook", "cover", words(&e.cover)),
            ("paperback", "trim", words(&p.trim)),
            ("paperback", "font", words(&p.font)),
            ("paperback", "size", Some(Value::from(p.size))),
            ("paperback", "ornament", words(&p.ornament)),
            ("paperback", "drop_cap", Some(Value::from(p.drop_cap))),
        ]
    }

    /// "Act" — capitalised, for naming a new one.
    pub fn part_word(&self) -> &str {
        let w = self.part_label.trim();
        if w.is_empty() { "Part" } else { w }
    }

    /// "act" — for a sentence.
    pub fn part_noun(&self) -> String {
        self.part_word().to_lowercase()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct MlaDetails {
    pub name: String,
    pub surname: String,
    pub instructor: String,
    pub course: String,
    pub date: String,
}

impl MlaDetails {
    fn from_value(v: &Value) -> MlaDetails {
        let words = |key| novel_toml::words(v, key).unwrap_or_default();
        MlaDetails {
            name: words("name"),
            surname: words("surname"),
            instructor: words("instructor"),
            course: words("course"),
            date: words("date"),
        }
    }

    pub fn fields(&self) -> [(&'static str, &str); 5] {
        [
            ("Name", &self.name),
            ("Running surname", &self.surname),
            ("Instructor", &self.instructor),
            ("Course", &self.course),
            ("Date", &self.date),
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Container,
    Scene,
    /// A section of the book — Manuscript, Characters, Trash. It folds like a
    /// folder, but it can't be renamed, moved or deleted.
    Category,
}

/// The sections of a book, top to bottom, the way the tree lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Area {
    /// `Project-Format.md`: one page, not a folder.
    Format,
    Manuscript,
    Characters,
    Places,
    FrontMatter,
    /// Pages after the story: about the author, also by, acknowledgements.
    BackMatter,
    Notes,
    Research,
    Templates,
    Trash,
}

impl Area {
    pub const ALL: [Area; 10] = [
        Area::Format,
        Area::Manuscript,
        Area::Characters,
        Area::Places,
        Area::FrontMatter,
        Area::BackMatter,
        Area::Notes,
        Area::Research,
        Area::Templates,
        Area::Trash,
    ];

    /// How novel.toml names it in `sections = [...]`.
    pub fn key(self) -> &'static str {
        match self {
            Area::Format => "format",
            Area::Manuscript => "manuscript",
            Area::Characters => "characters",
            Area::Places => "places",
            Area::FrontMatter => "front-matter",
            Area::BackMatter => "back-matter",
            Area::Notes => "notes",
            Area::Research => "research",
            Area::Templates => "template-sheets",
            Area::Trash => "trash",
        }
    }

    /// The sections in this book's order: as rearranged, then any not
    /// mentioned, and the trash always last.
    pub fn ordered(meta: &ProjectMeta) -> Vec<Area> {
        let mut out: Vec<Area> = Vec::new();
        for k in &meta.sections {
            if let Some(a) = Area::ALL.iter().copied().find(|a| a.key() == k.trim())
                && a != Area::Trash
                && !out.contains(&a)
            {
                out.push(a);
            }
        }
        for a in Area::ALL {
            if !out.contains(&a) {
                out.push(a);
            }
        }
        out.retain(|&a| a != Area::Trash);
        out.push(Area::Trash);
        out
    }

    pub fn title(self) -> &'static str {
        match self {
            Area::Format => "Project Format",
            Area::Manuscript => "Manuscript",
            Area::Characters => "Characters",
            Area::Places => "Places",
            Area::FrontMatter => "Front Matter",
            Area::BackMatter => "Back Matter",
            Area::Notes => "Notes",
            Area::Research => "Research",
            Area::Templates => "Template Sheets",
            Area::Trash => "Trash",
        }
    }

    /// The tree's symbol for it. Plain symbols, so every terminal font has them.
    pub fn icon(self) -> &'static str {
        match self {
            Area::Format => "ⓘ",
            Area::Manuscript => "▤",
            Area::Characters => "☺",
            Area::Places => "⌖",
            Area::FrontMatter => "❡",
            Area::BackMatter => "❧",
            Area::Notes => "≡",
            Area::Research => "✎",
            Area::Templates => "⊞",
            Area::Trash => "⌫",
        }
    }

    /// Where it lives on disk.
    pub fn path(self, root: &Path) -> PathBuf {
        match self {
            Area::Format => project_files::path(root, FileKind::Format),
            Area::Manuscript => root.join("manuscript"),
            Area::Characters => root.join("characters"),
            Area::Places => root.join("places"),
            Area::FrontMatter => root.join("front-matter"),
            Area::BackMatter => root.join("back-matter"),
            Area::Notes => root.join("notes"),
            Area::Research => root.join("research"),
            Area::Templates => root.join("template-sheets"),
            Area::Trash => trash_dir(root),
        }
    }

    /// The notebook: where the codex and the spellchecker learn the book's
    /// names. Template sheets aren't in it, or "Character Sketch" would be a
    /// character.
    pub fn is_notebook(self) -> bool {
        matches!(
            self,
            Area::Characters | Area::Places | Area::Notes | Area::Research
        )
    }
}

/// Why a file can't be read right now: a word for the tree, a sentence for
/// the status bar. Such a file is shown and kept, and never written until a
/// read succeeds again.
#[derive(Debug, Clone, PartialEq)]
pub struct Unavailable {
    pub tag: &'static str,
    pub why: String,
}

impl Unavailable {
    /// A read that failed: an online-only file with no connection (Dropbox,
    /// Google Drive, Box, OneDrive, pCloud Drive), a download that failed, a
    /// permission problem.
    pub fn from_io(e: &std::io::Error) -> Unavailable {
        let reason = e.to_string();
        let reason = match reason.find(" (os error") {
            Some(i) => reason[..i].to_string(),
            None => reason,
        };
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            Unavailable {
                tag: "can't read",
                why: format!("it can't be read ({reason})"),
            }
        } else {
            Unavailable {
                tag: "offline",
                why: format!(
                    "it can't be read right now. Not downloaded yet, or offline? ({reason})"
                ),
            }
        }
    }

    /// iCloud's older placeholder: the file is replaced by a hidden
    /// `.Name.md.icloud` until it downloads.
    pub fn icloud() -> Unavailable {
        Unavailable {
            tag: "in iCloud",
            why: "it's in iCloud and hasn't downloaded yet".into(),
        }
    }

    /// Another program took words out of it, and they can't go into its history.
    /// Here is the only place where they still are.
    fn no_room() -> Unavailable {
        Unavailable {
            tag: "disk full",
            why: "another program took words out of it, and the disk is too full to keep them in its history"
                .into(),
        }
    }

    /// Empty on disk where there were words: an online-only placeholder
    /// showing its size as nothing. Never taken for a scene cut to nothing.
    pub fn empty() -> Unavailable {
        Unavailable {
            tag: "downloading",
            why: "its file is empty just now, as if it hasn't downloaded yet".into(),
        }
    }
}

/// Is there nothing in this file, or nothing but the zeros that a crash can
/// leave where the words were?
fn hollow(bytes: &[u8]) -> bool {
    bytes.iter().all(|b| *b == 0)
}

/// How many words a scene's file has. None, when it's no text.
fn words_in(bytes: &[u8]) -> usize {
    std::str::from_utf8(bytes).map_or(0, |raw| {
        crate::notes::count_words(&split_frontmatter(raw).1)
    })
}

/// What the disk checks have seen of a scene between one look and the next.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DiskState {
    /// Set while the file can't be read. The words last read stay in memory;
    /// the file is never written until a read works again.
    pub unavailable: Option<Unavailable>,
    /// Checks in a row that found the file missing. Once is a sync client
    /// replacing it (or a folder blinking out and back); twice is gone.
    pub missing: u8,
    /// A change seen on disk but not taken in yet, by its size and time. A
    /// second look that finds it the same takes it in; a client still writing
    /// the file would have moved on.
    pub pending: Option<Stat>,
}

#[derive(Debug, Clone)]
pub struct Node {
    pub kind: Kind,
    /// Which section of the book it sits in.
    pub area: Area,
    pub title: String,
    pub path: PathBuf,
    pub depth: usize,
    pub expanded: bool,
    pub children: Vec<usize>,
    pub in_manuscript: bool,
    /// Include in compile. `compile: false` in frontmatter keeps
    /// a scene in the tree but out of the finished manuscript.
    pub compile: bool,
    /// Lives under front-matter/ — compiled first, never counted in the draft.
    pub front_matter: bool,
    /// Raw frontmatter block, without the `---` fences. Round-tripped untouched.
    pub front: Option<String>,
    pub body: String,
    pub dirty: bool,
    pub pov: Option<String>,
    pub status: Option<String>,
    /// What the file on disk looked like when it was last read or written.
    /// A save only goes ahead while the disk still matches, so a change made
    /// by Obsidian, a sync client or the phone is never overwritten.
    pub seen: Option<Fingerprint>,
    /// Size and time at that moment: the cheap check before hashing.
    pub stat: Option<Stat>,
    /// The file isn't UTF-8 text. It is shown as read (a best guess), and
    /// never written — saving it would destroy the bytes that couldn't be read.
    pub read_only: bool,
    /// A version parked beside its scene after a clash — Grimoire's own
    /// ("… (from laptop, …).md") or a sync app's conflicted copy. Shown,
    /// never compiled or counted.
    pub parked: bool,
    /// Another item in the same folder has this name but for capitals or
    /// accents (`wren.md` beside `Wren.md`). Linux keeps both; Dropbox, Box,
    /// Macs and Windows see one file. Shown so the writer can rename one —
    /// never renamed behind their back.
    pub clash: bool,
    /// Whose copy it is and of what, when `parked`.
    pub copy_of: Option<sync::CopyOf>,
    /// Between disk checks: unreadable, missing, or changing. See [`DiskState`].
    pub disk: DiskState,
}

impl Node {
    /// Take the file as it is on disk now: text, frontmatter and the fields
    /// read from it, and what it looked like. A file that isn't UTF-8 is read
    /// with the undecodable bytes replaced, and marked read-only so it is
    /// never written back — one odd file must not keep the book from opening.
    pub fn read_disk(&mut self) -> Result<()> {
        let stat = Stat::of(&self.path);
        let bytes =
            fs::read(&self.path).with_context(|| format!("reading {}", self.path.display()))?;
        self.take_bytes(bytes, stat);
        Ok(())
    }

    /// The file's `bytes`, just read, become the scene. `stat` is what it
    /// looked like just before; it is remembered only once it's old enough to
    /// be trusted ([`sync::settled`]).
    fn take_bytes(&mut self, bytes: Vec<u8>, stat: Option<Stat>) {
        let seen = Fingerprint::of_bytes(&bytes);
        let (raw, read_only) = match String::from_utf8(bytes) {
            Ok(text) => (text, false),
            Err(e) => (String::from_utf8_lossy(e.as_bytes()).into_owned(), true),
        };
        self.seen = Some(seen);
        self.stat = sync::settled(stat);
        self.read_only = read_only;
        self.disk = DiskState::default();
        self.adopt(&raw);
    }

    /// Unreadable since the book opened: no words in memory, nothing to show
    /// or count until it downloads.
    pub fn never_read(&self) -> bool {
        self.kind == Kind::Scene && self.seen.is_none() && self.disk.unavailable.is_some()
    }

    /// Replace this scene's text with `raw` (a whole file), as if just read.
    fn adopt(&mut self, raw: &str) {
        let (front, body) = split_frontmatter(raw);
        self.put_front(front);
        self.body = body;
        self.dirty = false;
    }

    /// Give this scene a whole frontmatter block, and read from it what's
    /// kept beside it: the title, who tells it, how far along it is, and
    /// whether it goes in exports.
    pub fn put_front(&mut self, front: Option<String>) {
        let get = |key| front.as_deref().and_then(|f| front_get(f, key));
        self.pov = get("pov");
        self.status = get("status");
        // A parked copy is there to be read and merged by hand, never
        // compiled into the book beside the scene it came from.
        self.compile = !self.parked
            && get("compile").is_none_or(|v| {
                // "false # not yet" is still no.
                let word = v.split_whitespace().next().unwrap_or("").to_lowercase();
                !matches!(word.as_str(), "false" | "no" | "off" | "0")
            });
        self.title = display_title(&self.path, front.as_deref());
        self.front = front;
    }

    /// After writing `text` ourselves: remember it as what the disk holds.
    /// The stat is kept only if the file still hashes to what was written, so
    /// a change landing in between is still noticed on the next look.
    fn wrote(&mut self, text: &str) {
        let fp = Fingerprint::of(text);
        self.seen = Some(fp);
        self.stat = if Fingerprint::read(&self.path) == Some(fp) {
            sync::settled(Stat::of(&self.path))
        } else {
            None
        };
        self.disk = DiskState::default();
        self.dirty = false;
    }

    /// Words in the prose — not counting `%% notes %%` or TKs, which never
    /// reach the book.
    pub fn words(&self) -> usize {
        crate::notes::count_words(&self.body)
    }

    /// A value from the scene's frontmatter, if it has one.
    pub fn meta(&self, key: &str) -> Option<String> {
        self.front.as_deref().and_then(|f| front_get(f, key))
    }

    /// Set a list in the frontmatter (`aliases`), Obsidian's way.
    pub fn set_meta_list(&mut self, key: &str, items: &[String]) {
        self.front = Some(set_front_list(self.front.as_deref(), key, items))
            .filter(|f| !f.trim().is_empty());
    }

    /// Change one frontmatter value, leaving every other line of the block
    /// exactly as it was, and keep the fields read from it in step.
    pub fn set_meta(&mut self, key: &str, value: &str) {
        self.front =
            Some(set_front(self.front.as_deref(), key, value)).filter(|f| !f.trim().is_empty());
        let v = one_line(value);
        let v = (!v.is_empty()).then_some(v);
        match key {
            "pov" => self.pov = v,
            "status" => self.status = v,
            _ => {}
        }
    }

    /// The scene as it belongs on disk: its frontmatter block, untouched, then
    /// the prose.
    /// A file that came with CRLF line endings goes back with them.
    pub fn file_text(&self) -> String {
        let eol = match &self.front {
            Some(f) if f.contains('\n') => eol_of(f),
            _ => eol_of(&self.body),
        };
        let mut out = String::new();
        if let Some(f) = &self.front {
            out.push_str("---");
            out.push_str(eol);
            out.push_str(f);
            if !f.ends_with('\n') {
                out.push_str(eol);
            }
            out.push_str("---");
            out.push_str(eol);
            out.push_str(eol);
        } else if front::split(&self.body).0.is_some() {
            // First words between two rules would be read back as front
            // matter, off the page and out of the book. Not under a blank line.
            out.push_str(eol);
        }
        out.push_str(&self.body);
        if !out.ends_with('\n') {
            out.push_str(eol);
        }
        out
    }
}

/// What a save managed: the scenes written, and the ones that couldn't be
/// with the reason. Every dirty scene is attempted even if one fails.
#[derive(Debug, Default)]
pub struct SaveReport {
    pub saved: Vec<usize>,
    pub failed: Vec<(usize, String)>,
    /// Changed on disk by something else since it was read. The disk version
    /// is now the scene (in memory too); this session's words are parked at
    /// the path beside it.
    pub parked: Vec<(usize, PathBuf)>,
    /// Gone from disk (deleted or moved elsewhere). Its unsaved words are in
    /// the trash at the path given; the row is stale until the tree reloads.
    pub gone: Vec<(usize, PathBuf)>,
    /// Not written yet, and not failed: the file can't be read right now, or
    /// went missing for a moment. The words are still unsaved in memory; keep
    /// them in recovery and try again later.
    pub waiting: Vec<usize>,
}

/// What [`Project::check_disk`] found for one scene.
#[derive(Debug, Clone, PartialEq)]
pub enum DiskChange {
    Same,
    /// Changed elsewhere, nothing unsaved here: the new version is in memory.
    Adopted,
    /// Changed elsewhere while this session had unsaved words: the new
    /// version is in memory, and those words were parked at this path.
    Parked(PathBuf),
    /// Deleted or moved elsewhere, nothing unsaved here.
    Gone,
    /// Deleted or moved elsewhere with unsaved words, now in the trash here.
    GoneParked(PathBuf),
    /// The file can't be read right now (why): what's in memory stays, and
    /// nothing is written until it can be.
    Unavailable(Unavailable),
    /// Readable again — or for the first time, a scene that opened
    /// unreadable — and its words are in memory now.
    Available,
}

pub struct Project {
    pub root: PathBuf,
    pub meta: ProjectMeta,
    pub nodes: Vec<Node>,
    pub roots: Vec<usize>,
    /// `novel.toml` couldn't be read or understood, so the book opened with
    /// the defaults (it is never rewritten from them): why, for the status bar.
    pub meta_unreadable: Option<String>,
    pub(crate) recovery_identity: crate::recovery::away::Identity,
}

impl Project {
    pub fn load(root: &Path) -> Result<Project> {
        let recovery_identity = crate::recovery::away::Identity::read(root);
        // A project.toml (or novel.toml) that can't be read (not downloaded yet) or parsed (a
        // sync caught halfway) opens the book on the defaults rather than not
        // at all. Nothing rewrites it from them: everything that
        // writes it reads it first.
        let meta_path = project_files::path(root, FileKind::Settings);
        let meta_name = meta_path.file_name().unwrap_or_default().to_string_lossy();
        let (meta, meta_unreadable) = match fs::read_to_string(&meta_path) {
            Ok(s) => match ProjectMeta::from_settings(&s) {
                Ok(m) => (m, None),
                Err(e) => (
                    ProjectMeta::default(),
                    Some(format!(
                        "{meta_name} didn't read as settings ({})",
                        e.message()
                    )),
                ),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (
                ProjectMeta {
                    title: root
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "Untitled".into()),
                    ..ProjectMeta::default()
                },
                None,
            ),
            Err(e) => (
                ProjectMeta::default(),
                Some(format!(
                    "{meta_name} {}",
                    Unavailable::from_io(&e).why.trim_start_matches("it ")
                )),
            ),
        };

        let mut p = Project {
            root: root.to_path_buf(),
            meta,
            nodes: Vec::new(),
            roots: Vec::new(),
            meta_unreadable,
            recovery_identity,
        };

        // Every section, in order, as a row that folds. The front matter sits
        // beside the draft, not inside it, which is why it compiles without
        // inflating the wordcount. The trash is last,
        // and folded: what's been deleted is still on screen, so nothing ever
        // simply disappears, but it counts for nothing and compiles into nothing.
        for area in Area::ordered(&p.meta) {
            let path = area.path(root);
            if area == Area::Trash && checked_trash(root).is_err() {
                continue;
            }
            if area == Area::Format {
                let page = path.is_file().then(|| (path.clone(), None));
                let copies = format_copies(&path).into_iter();
                for (path, copy) in page.into_iter().chain(copies.map(|(p, of)| (p, Some(of)))) {
                    let idx = p.load_file(&path, 0, area, copy);
                    p.roots.push(idx);
                }
                continue;
            }
            let stat_err = match fs::symlink_metadata(&path) {
                Ok(meta) if meta.file_type().is_symlink() => continue,
                Ok(meta) if meta.is_dir() => None,
                Ok(_) => continue,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => Some(Unavailable::from_io(&e)),
            };
            let idx = p.push(Node {
                kind: Kind::Category,
                area,
                title: area.title().into(),
                path: path.clone(),
                depth: 0,
                expanded: area != Area::Trash,
                children: Vec::new(),
                in_manuscript: area == Area::Manuscript,
                compile: true,
                front_matter: area == Area::FrontMatter,
                front: None,
                body: String::new(),
                dirty: false,
                pov: None,
                status: None,
                seen: None,
                stat: None,
                read_only: false,
                parked: false,
                clash: false,
                copy_of: None,
                disk: DiskState {
                    unavailable: stat_err,
                    ..DiskState::default()
                },
            });
            if p.nodes[idx].disk.unavailable.is_none() {
                let kids = p.scan(idx, &path, 1, area)?;
                p.nodes[idx].children = kids;
            }
            p.roots.push(idx);
        }
        p.mark_clashes();

        Ok(p)
    }

    /// Flag items whose names differ from a sibling's only by capitals or
    /// accents (see [`Node::clash`]).
    fn mark_clashes(&mut self) {
        let mut groups: Vec<Vec<usize>> = vec![self.roots.clone()];
        groups.extend(self.nodes.iter().map(|n| n.children.clone()));
        for siblings in groups {
            let folded: Vec<String> = siblings
                .iter()
                .map(|&i| {
                    let name = self.nodes[i].path.file_name().unwrap_or_default();
                    crate::names::fold(&name.to_string_lossy())
                })
                .collect();
            for (a, &i) in siblings.iter().enumerate() {
                if folded
                    .iter()
                    .enumerate()
                    .any(|(b, f)| b != a && *f == folded[a])
                {
                    self.nodes[i].clash = true;
                }
            }
        }
    }

    /// Is this row already in the trash? Then deleting it means for good.
    pub fn in_trash(&self, idx: usize) -> bool {
        self.nodes[idx].path.starts_with(trash_dir(&self.root))
    }

    /// The manuscript's top level — its pages, or its chapters in a book
    /// without pages — in order.
    pub fn manuscript(&self) -> Vec<usize> {
        self.roots
            .iter()
            .find(|&&r| {
                self.nodes[r].kind == Kind::Category && self.nodes[r].area == Area::Manuscript
            })
            .map(|&r| self.nodes[r].children.clone())
            .unwrap_or_default()
    }

    fn push(&mut self, n: Node) -> usize {
        self.nodes.push(n);
        self.nodes.len() - 1
    }

    /// The folder `dir` (node `at`) and everything under it. A folder or file
    /// that can't be read becomes a row that says so rather than stopping the
    /// book opening: an online-only file with no connection is a normal thing
    /// to have in a synced book.
    fn scan(&mut self, at: usize, dir: &Path, depth: usize, area: Area) -> Result<Vec<usize>> {
        let rd = match fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(e) => {
                self.nodes[at].disk.unavailable = Some(Unavailable::from_io(&e));
                return Ok(Vec::new());
            }
        };
        // Sorted by the name each entry stands for: an iCloud stub
        // `.01-Scene.md.icloud` takes the place of `01-Scene.md`.
        let mut entries: Vec<(std::ffi::OsString, PathBuf, bool)> = Vec::new();
        for entry in rd {
            let e = match entry {
                Ok(e) => e,
                Err(e) => {
                    self.nodes[at].disk.unavailable = Some(Unavailable::from_io(&e));
                    continue;
                }
            };
            let name = e.file_name();
            let path = e.path();
            if let Some(real) = icloud_stub_for(&path) {
                if !real.exists() {
                    let key = real.file_name().unwrap_or_default().to_os_string();
                    entries.push((key, real, true));
                }
                continue;
            }
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            if e.file_type().is_ok_and(|t| t.is_symlink())
                && !allowed_symlink_md(&path, &self.root)
                && !trashed_md_alias(area, &path, &self.root)
            {
                continue;
            }
            entries.push((name, path, false));
        }
        entries.sort_by(|a, b| order_names(&a.0.to_string_lossy(), &b.0.to_string_lossy()));
        // Conflict copies are told from the files beside them: "Part (1)" is
        // a copy only where "Part" is there too.
        let stems: std::collections::HashSet<String> = entries
            .iter()
            .map(|(_, p, _)| p)
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("md"))
            .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().to_string()))
            .collect();
        let hint = sync::provider_of(dir);

        let mut out = Vec::new();
        for (_, path, stub) in entries {
            if stub {
                out.push(self.placeholder(&path, depth, area, Unavailable::icloud(), None));
                continue;
            }
            let meta = match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(e) => {
                    if e.kind() != std::io::ErrorKind::NotFound {
                        self.nodes[at]
                            .disk
                            .unavailable
                            .get_or_insert_with(|| Unavailable::from_io(&e));
                        if path.extension().and_then(|s| s.to_str()) == Some("md") {
                            out.push(self.placeholder(
                                &path,
                                depth,
                                area,
                                Unavailable::from_io(&e),
                                None,
                            ));
                        }
                    }
                    continue;
                }
            };
            if meta.is_dir() {
                let idx = self.push(Node {
                    kind: Kind::Container,
                    area,
                    title: crate::titles::of_folder(&path),
                    path: path.clone(),
                    depth,
                    // A novel tree is small. Start it open; collapsing is a
                    // deliberate act, not something to make the user undo. The
                    // front matter's per-format folders are the exception: they
                    // matter at the end, not while writing.
                    expanded: !(matches!(area, Area::FrontMatter | Area::BackMatter) && depth == 1),
                    children: Vec::new(),
                    in_manuscript: area == Area::Manuscript,
                    compile: true,
                    front_matter: area == Area::FrontMatter,
                    front: None,
                    body: String::new(),
                    dirty: false,
                    pov: None,
                    status: None,
                    seen: None,
                    stat: None,
                    read_only: false,
                    parked: false,
                    clash: false,
                    copy_of: None,
                    disk: DiskState::default(),
                });
                let kids = self.scan(idx, &path, depth + 1, area)?;
                self.nodes[idx].children = kids;
                out.push(idx);
            } else if path.extension().and_then(|s| s.to_str()) == Some("md")
                && meta.file_type().is_symlink()
                && !allowed_symlink_md(&path, &self.root)
                && trashed_md_alias(area, &path, &self.root)
            {
                out.push(self.placeholder(
                    &path,
                    depth,
                    area,
                    Unavailable {
                        tag: "alias",
                        why: "This linked Markdown alias can't be read while it is in the Trash; restore it to reopen it.".into(),
                    },
                    None,
                ));
            } else if path.extension().and_then(|s| s.to_str()) == Some("md")
                && (meta.is_file()
                    || (meta.file_type().is_symlink() && allowed_symlink_md(&path, &self.root)))
            {
                let copy = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .and_then(|stem| sync::copy_of(dir, &stem, &stems, hint));
                out.push(self.load_file(&path, depth, area, copy));
            }
        }
        Ok(self.copies_after_originals(out))
    }

    /// Each conflict copy right after the scene it's a copy of, however its
    /// name happens to sort ("Scene (1)" sorts before "Scene.md"), so the two
    /// versions are always read side by side.
    fn copies_after_originals(&self, out: Vec<usize>) -> Vec<usize> {
        let mut stem_calls = 0usize;
        self.copies_after_originals_counted(out, &mut stem_calls)
    }

    fn copies_after_originals_counted(
        &self,
        out: Vec<usize>,
        stem_calls: &mut usize,
    ) -> Vec<usize> {
        use std::collections::{HashMap, HashSet};

        let mut stems: Vec<String> = Vec::with_capacity(out.len());
        for &i in &out {
            *stem_calls += 1;
            let s = self.nodes[i]
                .path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            stems.push(s);
        }
        let originals: HashSet<&str> = out
            .iter()
            .enumerate()
            .filter(|(_, i)| {
                self.nodes[**i].kind == Kind::Scene && self.nodes[**i].copy_of.is_none()
            })
            .map(|(pos, _)| stems[pos].as_str())
            .collect();
        let mut copies_by_orig: HashMap<&str, Vec<usize>> = HashMap::new();
        for &i in &out {
            if let Some(orig) = self.nodes[i]
                .copy_of
                .as_ref()
                .map(|c| c.original.as_str())
                .filter(|o| originals.contains(o))
            {
                copies_by_orig.entry(orig).or_default().push(i);
            }
        }
        let mut ordered = Vec::with_capacity(out.len());
        for (pos, &i) in out.iter().enumerate() {
            if self.nodes[i]
                .copy_of
                .as_ref()
                .is_some_and(|c| originals.contains(c.original.as_str()))
            {
                continue;
            }
            ordered.push(i);
            if self.nodes[i].kind == Kind::Scene
                && self.nodes[i].copy_of.is_none()
                && let Some(copies) = copies_by_orig.remove(stems[pos].as_str())
            {
                ordered.extend(copies);
            }
        }
        ordered
    }

    /// A scene read from disk — or, when it can't be read, a row that stands
    /// in for it: titled from its filename, read-only, never written, never
    /// counted, and read properly once it can be.
    fn load_file(
        &mut self,
        path: &Path,
        depth: usize,
        area: Area,
        copy_of: Option<sync::CopyOf>,
    ) -> usize {
        let mut node = Node {
            kind: Kind::Scene,
            area,
            title: String::new(),
            path: path.to_path_buf(),
            depth,
            expanded: false,
            children: Vec::new(),
            in_manuscript: area == Area::Manuscript,
            compile: true,
            front_matter: area == Area::FrontMatter,
            front: None,
            body: String::new(),
            dirty: false,
            pov: None,
            status: None,
            seen: None,
            stat: None,
            read_only: false,
            parked: copy_of.is_some(),
            copy_of,
            clash: false,
            disk: DiskState::default(),
        };
        let stat = Stat::of(path);
        match sync::probe(path) {
            sync::Probe::Bytes(bytes) => {
                node.take_bytes(bytes, stat);
                self.push(node)
            }
            sync::Probe::Unreadable(e) => {
                self.placeholder(path, depth, area, Unavailable::from_io(&e), node.copy_of)
            }
            // Gone between listing and reading: a sync client's delete. The
            // next look at the tree takes it out.
            sync::Probe::Missing => {
                let gone = std::io::Error::from(std::io::ErrorKind::NotFound);
                self.placeholder(path, depth, area, Unavailable::from_io(&gone), node.copy_of)
            }
        }
    }

    fn placeholder(
        &mut self,
        path: &Path,
        depth: usize,
        area: Area,
        why: Unavailable,
        copy_of: Option<sync::CopyOf>,
    ) -> usize {
        self.push(Node {
            kind: Kind::Scene,
            area,
            title: display_title(path, None),
            path: path.to_path_buf(),
            depth,
            expanded: false,
            children: Vec::new(),
            in_manuscript: area == Area::Manuscript,
            compile: true,
            front_matter: area == Area::FrontMatter,
            front: None,
            body: String::new(),
            dirty: false,
            pov: None,
            status: None,
            seen: None,
            stat: None,
            read_only: true,
            parked: copy_of.is_some(),
            copy_of,
            clash: false,
            disk: DiskState {
                unavailable: Some(why),
                ..DiskState::default()
            },
        })
    }

    /// Each node's parent, for walking up the tree.
    pub fn parents(&self) -> Vec<Option<usize>> {
        let mut out = vec![None; self.nodes.len()];
        for (i, n) in self.nodes.iter().enumerate() {
            for &c in &n.children {
                out[c] = Some(i);
            }
        }
        out
    }

    /// Words in this node, summing descendants for containers.
    pub fn subtree_words(&self, i: usize) -> usize {
        let n = &self.nodes[i];
        match n.kind {
            Kind::Scene if n.parked => 0,
            Kind::Scene => n.words(),
            _ => n.children.iter().map(|&c| self.subtree_words(c)).sum(),
        }
    }

    pub fn total_words(&self) -> usize {
        self.nodes
            .iter()
            .filter(|n| n.kind == Kind::Scene && n.in_manuscript && !n.parked)
            .map(|n| n.words())
            .sum()
    }

    /// Flattened list of visible rows, honouring collapse state.
    pub fn visible(&self) -> Vec<usize> {
        let mut out = Vec::new();
        for &r in &self.roots {
            self.walk(r, &mut out);
        }
        out
    }

    fn walk(&self, i: usize, out: &mut Vec<usize>) {
        out.push(i);
        let n = &self.nodes[i];
        if n.expanded {
            for &c in &n.children {
                self.walk(c, out);
            }
        }
    }

    /// Write every changed scene, each through a temporary file so a crash
    /// mid-save can never leave half a scene behind — and only over the
    /// version this session last read. A scene changed on disk since then
    /// keeps the disk's version and this session's words are parked beside
    /// it; one that vanished has them parked in the trash. A scene whose file
    /// can't be read right now, or is missing for just a moment, waits: its
    /// words stay unsaved (and the caller keeps them in recovery) rather than
    /// be written over something that can't be checked. Nothing written
    /// elsewhere is ever overwritten, and nothing typed here is ever dropped.
    pub fn save_dirty(&mut self) -> SaveReport {
        let mut report = SaveReport::default();
        #[cfg(target_os = "linux")]
        let _saving = match fs::File::open(&self.root) {
            Ok(file) => {
                if matches!(file.try_lock_shared(), Err(fs::TryLockError::WouldBlock)) {
                    report.waiting = self
                        .nodes
                        .iter()
                        .enumerate()
                        .filter(|(_, n)| n.dirty && n.kind == Kind::Scene && !n.read_only)
                        .map(|(i, _)| i)
                        .collect();
                    return report;
                }
                Some(file)
            }
            Err(_) => None,
        };
        if !is_here(&self.root) {
            let waits = |n: &Node| n.dirty && n.kind == Kind::Scene && !n.read_only;
            report.waiting = (0..self.nodes.len())
                .filter(|&i| waits(&self.nodes[i]))
                .collect();
            return report;
        }
        for i in 0..self.nodes.len() {
            if !(self.nodes[i].dirty && self.nodes[i].kind == Kind::Scene) {
                continue;
            }
            if self.nodes[i].read_only {
                // Never written; the app refuses edits to it in the first place.
                self.nodes[i].dirty = false;
                continue;
            }
            if self.nodes[i].disk.unavailable.is_some() {
                report.waiting.push(i);
                continue;
            }
            let text = self.nodes[i].file_text();
            let path = self.nodes[i].path.clone();
            // Missing only since the last look: a sync client replacing it, or
            // a folder blinking out. The disk check decides, on a second look.
            if self.nodes[i].seen.is_some() && Stat::of(&path).is_none() {
                if icloud_stub(&path).exists() {
                    self.nodes[i].disk.unavailable = Some(Unavailable::icloud());
                    report.waiting.push(i);
                    continue;
                }
                if self.nodes[i].disk.missing < 2 {
                    report.waiting.push(i);
                    continue;
                }
            }
            if let sync::Probe::Unreadable(e) = sync::probe(&path) {
                self.nodes[i].disk.unavailable = Some(Unavailable::from_io(&e));
                report.waiting.push(i);
                continue;
            }
            match sync::save_guarded(&path, &text, self.nodes[i].seen) {
                Ok(SaveOutcome::Written) => {
                    self.nodes[i].wrote(&text);
                    report.saved.push(i);
                }
                Ok(SaveOutcome::Conflict { .. }) => match self.park_unsaved(i, &text) {
                    Ok(DiskChange::GoneParked(copy)) => report.gone.push((i, copy)),
                    Ok(DiskChange::Parked(copy)) => report.parked.push((i, copy)),
                    Ok(_) => report.saved.push(i),
                    Err(e) => report.failed.push((i, short_reason(&e))),
                },
                // The reason, not the path: "Permission denied", "No space left".
                Err(e) => report.failed.push((i, short_reason(&e))),
            }
        }
        report
    }

    /// Scene `i` has unsaved `text` and the disk has moved on: keep both.
    /// Once the copy is written the words are safe, so the scene is no longer
    /// unsaved even if the new version can't be read yet — otherwise every
    /// later look would park the same words again.
    fn park_unsaved(&mut self, i: usize, text: &str) -> Result<DiskChange> {
        let path = self.nodes[i].path.clone();
        if Stat::of(&path).is_none() {
            let copy = sync::park_in_trash(&self.root, &path, text)?;
            self.nodes[i].dirty = false;
            return Ok(DiskChange::GoneParked(copy));
        }
        let copy = sync::write_conflict_copy(&path, text)?;
        // The words are safe in the copy now: whatever reading the disk's
        // version finds, this scene has nothing unsaved left — or the next
        // check (every two seconds) would park the same words again.
        let stat = Stat::of(&path);
        match sync::probe(&path) {
            sync::Probe::Bytes(bytes) => self.nodes[i].take_bytes(bytes, stat),
            sync::Probe::Unreadable(e) => {
                let n = &mut self.nodes[i];
                n.dirty = false;
                n.stat = None;
                n.disk.unavailable = Some(Unavailable::from_io(&e));
            }
            sync::Probe::Missing => {
                let n = &mut self.nodes[i];
                n.dirty = false;
                n.stat = None;
            }
        }
        Ok(DiskChange::Parked(copy))
    }

    /// Has scene `i` changed on disk since it was read or saved here? The
    /// size and time are checked first; the bytes are hashed only when those
    /// moved, or when the time was too recent to trust ([`sync::settled`]), or
    /// always with `force` (opening a scene). A change is taken in only once a
    /// second look finds it settled — a sync client may still be writing it —
    /// and if this session had unsaved words in the scene, those are parked
    /// beside it first. A file missing once is given a second look before
    /// it's taken as deleted, a file that can't be read is left as it was
    /// (see [`Unavailable`]), and an empty file where there were words is an
    /// online-only placeholder, not a scene cut to nothing. Words that another
    /// program took out go into the scene's history. Call with the editor's
    /// text already flushed into the node.
    pub fn check_disk(&mut self, i: usize, force: bool) -> Result<DiskChange> {
        if self.nodes[i].kind != Kind::Scene {
            return Ok(DiskChange::Same);
        }
        let path = self.nodes[i].path.clone();
        let Some(stat) = Stat::of(&path) else {
            return self.missing_on_disk(i);
        };
        self.nodes[i].disk.missing = 0;
        let n = &self.nodes[i];
        if !force && n.disk.unavailable.is_none() && n.stat == Some(stat) {
            return Ok(DiskChange::Same);
        }
        let bytes = match sync::probe(&path) {
            sync::Probe::Bytes(b) => b,
            sync::Probe::Missing => return self.missing_on_disk(i),
            sync::Probe::Unreadable(e) => {
                return Ok(self.mark_unavailable(i, Unavailable::from_io(&e)));
            }
        };
        let fp = Fingerprint::of_bytes(&bytes);
        if self.nodes[i].seen == Some(fp) {
            let n = &mut self.nodes[i];
            let back = n.disk.unavailable.take().is_some();
            n.disk.pending = None;
            n.stat = sync::settled(Some(stat));
            return Ok(if back {
                DiskChange::Available
            } else {
                DiskChange::Same
            });
        }
        let n = &self.nodes[i];
        let had_words = n.seen.is_some_and(|s| s.len > 0) || !n.body.trim().is_empty();
        if hollow(&bytes) && had_words {
            let change = self.mark_unavailable(i, Unavailable::empty());
            // At every look: the disk may have been full at the first one.
            // What the history has already isn't kept twice.
            self.keep_replaced(i, 0);
            return Ok(change);
        }
        // Changed elsewhere. Wait for it to settle unless asked not to.
        if !force && self.nodes[i].disk.pending != Some(stat) {
            self.nodes[i].disk.pending = Some(stat);
            return Ok(DiskChange::Same);
        }
        let n = &self.nodes[i];
        let first_read = n.seen.is_none();
        let was_unavailable = n.disk.unavailable.is_some();
        if n.dirty && !n.read_only {
            let text = n.file_text();
            let copy = sync::write_conflict_copy(&path, &text)?;
            self.nodes[i].take_bytes(bytes, Some(stat));
            return Ok(DiskChange::Parked(copy));
        }
        if !self.keep_replaced(i, words_in(&bytes)) {
            return Ok(self.mark_unavailable(i, Unavailable::no_room()));
        }
        self.nodes[i].take_bytes(bytes, Some(stat));
        Ok(if first_read || was_unavailable {
            DiskChange::Available
        } else {
            DiskChange::Adopted
        })
    }

    /// Another program put something else where scene `i`'s words were, so
    /// what's here is in no file any more: it goes into the scene's history.
    /// Always when there are fewer words `now`; now and then ([`history::GAP`])
    /// while it only grows, as it does when it's written in another editor.
    /// False when words went and there's no room for them on the disk.
    fn keep_replaced(&self, i: usize, now: usize) -> bool {
        let n = &self.nodes[i];
        if n.read_only || n.body.trim().is_empty() {
            return true;
        }
        let gap = (now >= n.words()).then_some(history::GAP);
        let kept = history::snapshot(&self.root, &n.path, &n.file_text(), gap);
        let full = |e: &anyhow::Error| {
            use std::io::ErrorKind::{QuotaExceeded, StorageFull};
            (e.chain())
                .filter_map(|e| e.downcast_ref::<std::io::Error>())
                .any(|e| matches!(e.kind(), StorageFull | QuotaExceeded))
        };
        gap.is_some() || !kept.is_err_and(|e| full(&e))
    }

    /// `next` is this book, read again. Where another program took the words
    /// out of a file and this session hasn't taken that in yet, they are only
    /// here. An emptied scene keeps them, and what another one said goes into
    /// its history.
    pub fn hand_over(&self, next: &mut Project) {
        let places: HashMap<PathBuf, usize> = (next.nodes.iter().enumerate())
            .map(|(k, n)| (n.path.clone(), k))
            .collect();
        for (i, old) in self.nodes.iter().enumerate() {
            let Some(k) = places.get(&old.path) else {
                continue;
            };
            let new = &mut next.nodes[*k];
            if old.dirty || old.kind != Kind::Scene || new.seen == old.seen {
                continue;
            }
            let stay = |new: &mut Node, why: Unavailable| {
                new.put_front(old.front.clone());
                new.body = old.body.clone();
                new.seen = old.seen;
                new.read_only = old.read_only;
                new.stat = None;
                new.disk.unavailable = Some(why);
            };
            let known = old.disk.unavailable == Some(Unavailable::empty());
            let emptied = known || new.disk.unavailable.is_none() && !old.body.trim().is_empty();
            if emptied && new.front.is_none() && hollow(new.body.trim_matches('\n').as_bytes()) {
                self.keep_replaced(i, 0);
                stay(new, Unavailable::empty());
                continue;
            }
            let now = if new.read_only { 0 } else { new.words() };
            // Grimoire's own hand only changes the names behind links.
            let other = but_for_links(&old.body) != but_for_links(&new.body);
            if (old.disk.pending.is_some() || other) && !self.keep_replaced(i, now) {
                stay(new, Unavailable::no_room());
            }
        }
    }

    /// Scene `i`'s file wasn't there just now. iCloud's stub standing in for
    /// it means not downloaded, not deleted; otherwise a first miss is given
    /// the benefit of the doubt (a client replacing the file, a folder
    /// renamed away and back), and only a second, confirmed by a fresh look,
    /// makes it gone — with any unsaved words parked in the trash. A book
    /// that's away altogether has lost nothing: its scenes wait for it.
    fn missing_on_disk(&mut self, i: usize) -> Result<DiskChange> {
        let path = self.nodes[i].path.clone();
        if icloud_stub(&path).exists() {
            return Ok(self.mark_unavailable(i, Unavailable::icloud()));
        }
        if !is_here(&self.root) {
            return Ok(DiskChange::Same);
        }
        // Not allowed to look, or a drive that gives no answer: that's a file
        // that can't be read, not one that was deleted.
        if let Err(e) = fs::metadata(&path)
            && !matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            )
        {
            return Ok(self.mark_unavailable(i, Unavailable::from_io(&e)));
        }
        let n = &mut self.nodes[i];
        n.disk.missing = n.disk.missing.saturating_add(1);
        if n.disk.missing < 2 {
            return Ok(DiskChange::Same);
        }
        if Stat::of(&path).is_some() {
            self.nodes[i].disk.missing = 0;
            return Ok(DiskChange::Same);
        }
        let n = &self.nodes[i];
        if n.dirty && !n.read_only {
            let text = n.file_text();
            let copy = sync::park_in_trash(&self.root, &path, &text)?;
            self.nodes[i].dirty = false;
            return Ok(DiskChange::GoneParked(copy));
        }
        Ok(DiskChange::Gone)
    }

    /// Scene `i` can't be read: keep what's in memory, never write it, and
    /// say so once (not on every look).
    fn mark_unavailable(&mut self, i: usize, why: Unavailable) -> DiskChange {
        let d = &mut self.nodes[i].disk;
        d.pending = None;
        if d.unavailable.as_ref() == Some(&why) {
            return DiskChange::Same;
        }
        d.unavailable = Some(why.clone());
        DiskChange::Unavailable(why)
    }

    /// Check a complete manuscript before compiling it.
    pub fn ensure_whole(&self) -> Result<()> {
        crate::export::ensure_available(self, None, &[crate::export::Edition::Manuscript])
    }

    /// Manuscript entries that cannot supply complete prose.
    pub fn missing_from_manuscript(&self) -> Vec<String> {
        self.nodes
            .iter()
            .enumerate()
            .filter(|(i, n)| {
                n.in_manuscript
                    && !n.parked
                    && !self.in_trash(*i)
                    && (n.never_read()
                        || (n.read_only && n.compile)
                        || (matches!(n.kind, Kind::Category | Kind::Container)
                            && n.disk.unavailable.is_some()))
            })
            .map(|(_, n)| n.title.clone())
            .collect()
    }

    /// Has another directory or project taken this one's path?
    pub fn root_was_replaced(&self) -> bool {
        self.recovery_identity.is_at(&self.root) == Some(false)
    }

    /// After its folder was away: is it this project that's there, and not
    /// another one at the same place? One scene as it was last seen settles it.
    pub fn is_still_there(&self) -> bool {
        let same = self.recovery_identity.is_at(&self.root);
        if same == Some(false) {
            return false;
        }
        let mut written = self
            .nodes
            .iter()
            .filter(|n| n.in_manuscript && n.seen.is_some_and(|seen| seen.len > 0))
            .peekable();
        if written.peek().is_none() {
            return same == Some(true);
        }
        written.any(|n| Fingerprint::read(&n.path) == n.seen)
    }

    /// Has something else added or removed files or folders since the tree
    /// was read? Only names are compared — no file is opened.
    pub fn tree_is_stale(&self) -> bool {
        if !is_here(&self.root) {
            return false;
        }
        let mut on_disk = std::collections::BTreeSet::new();
        for area in Area::ordered(&self.meta) {
            if area == Area::Trash && checked_trash(&self.root).is_err() {
                continue;
            }
            let path = area.path(&self.root);
            if area == Area::Format {
                on_disk.extend(format_copies(&path).into_iter().map(|(copy, _)| copy));
                if path.is_file() {
                    on_disk.insert(path);
                }
                continue;
            }
            match fs::symlink_metadata(&path) {
                Ok(m) if m.is_dir() => {
                    on_disk.insert(path.clone());
                    list_tree(&path, &self.root, &mut on_disk);
                }
                // `load` keeps a section it can't look at as an unavailable
                // row, so count it here too. Once it can be read again, the
                // check below asks for a fresh read.
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    on_disk.insert(path.clone());
                }
                _ => {}
            }
        }
        let in_tree: std::collections::BTreeSet<PathBuf> =
            self.nodes.iter().map(|n| n.path.clone()).collect();
        if on_disk != in_tree {
            return true;
        }
        // Retry a scan if a previously unreadable folder can be read completely again.
        self.nodes.iter().any(|n| {
            matches!(n.kind, Kind::Category | Kind::Container)
                && n.disk.unavailable.is_some()
                && dir_scan_readable(&n.path)
        })
    }

    pub fn dirty_count(&self) -> usize {
        self.nodes.iter().filter(|n| n.dirty).count()
    }
}

/// The conflict copies of the format page, which has no folder of its own.
fn format_copies(page: &Path) -> Vec<(PathBuf, sync::CopyOf)> {
    let (Some(dir), Some(name)) = (page.parent(), page.file_stem()) else {
        return Vec::new();
    };
    let name = name.to_string_lossy();
    let stems = sync::md_stems(dir);
    let hint = sync::provider_of(page);
    let mut all: Vec<_> = (stems.iter())
        .filter(|stem| stem.starts_with(&*name))
        .filter_map(|stem| {
            let of = sync::copy_of(dir, stem, &stems, hint)?;
            Some((dir.join(format!("{stem}.md")), of))
        })
        .filter(|(path, of)| {
            of.original == name && fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
        })
        .collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}

fn dir_scan_readable(path: &Path) -> bool {
    let Ok(rd) = fs::read_dir(path) else {
        return false;
    };
    for entry in rd {
        let Ok(entry) = entry else {
            return false;
        };
        // A 0444 directory can enumerate names while refusing metadata lookups;
        // require metadata access before treating the folder as recovered.
        if fs::symlink_metadata(entry.path()).is_err() {
            return false;
        }
    }
    true
}

/// Every folder and `.md` file under `dir`, as [`Project::load`] would read
/// them (hidden names skipped).
fn trashed_md_alias(area: Area, path: &Path, root: &Path) -> bool {
    area == Area::Trash
        && path.extension().and_then(|s| s.to_str()) == Some("md")
        && trashed_from(root, path).is_some()
}

/// True if `path` is a symlink resolving to a regular file inside `root`.
/// Linked folders and unresolvable or out-of-project targets return false.
pub(crate) fn allowed_symlink_md(path: &Path, root: &Path) -> bool {
    if path.extension().and_then(|s| s.to_str()) != Some("md") {
        return false;
    }
    let (Ok(canon_root), Ok(canon_target)) = (fs::canonicalize(root), fs::canonicalize(path))
    else {
        return false;
    };
    canon_target.starts_with(&canon_root) && fs::metadata(&canon_target).is_ok_and(|m| m.is_file())
}

fn list_tree(dir: &Path, root: &Path, out: &mut std::collections::BTreeSet<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if let Some(real) = icloud_stub_for(&e.path()) {
            if !real.exists() {
                out.insert(real);
            }
            continue;
        }
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let path = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            out.insert(path.clone());
            list_tree(&path, root, out);
        } else if (ft.is_file() && path.extension().and_then(|s| s.to_str()) == Some("md"))
            || (ft.is_symlink()
                && (allowed_symlink_md(&path, root)
                    || (path.starts_with(trash_dir(root))
                        && trashed_md_alias(Area::Trash, &path, root))))
        {
            out.insert(path);
        }
    }
}

/// "Permission denied" rather than "writing /long/path: Permission denied (os error 13)".
pub fn short_reason(e: &anyhow::Error) -> String {
    let root = e.root_cause().to_string();
    match root.find(" (os error") {
        Some(i) => root[..i].to_string(),
        None => root,
    }
}

/// Write a whole file so that it is either the old version or the new one,
/// never a torn mix — see [`crate::atomic`].
pub fn write_atomic(path: &Path, text: &str) -> Result<()> {
    crate::atomic::write_text(path, text)
}

/// Split a `---` fenced YAML frontmatter block off the front of a file. The
/// fences may end in CRLF (a Windows checkout); the block keeps its own line
/// endings, so writing it back changes nothing.
pub fn split_frontmatter(raw: &str) -> (Option<String>, String) {
    let (front, body) = front::split(raw);
    let body = if front.is_some() {
        trim_blank_lines(body)
    } else {
        body
    };
    (front.map(str::to_owned), body.to_owned())
}

/// `s` without the empty lines at its start, LF or CRLF.
fn trim_blank_lines(mut s: &str) -> &str {
    loop {
        if let Some(r) = s.strip_prefix('\n') {
            s = r;
        } else if let Some(r) = s.strip_prefix("\r\n") {
            s = r;
        } else {
            return s;
        }
    }
}

/// `01-the-archive.md` -> `The Archive`, unless frontmatter names it.
pub fn display_title(path: &Path, front: Option<&str>) -> String {
    if let Some(f) = front
        && let Some(t) = front_get(f, "title")
    {
        return t;
    }
    crate::titles::of_file(path)
}

/// `word` with its first letter as a capital.
pub(crate) fn capital(word: &str) -> String {
    let mut c = word.chars();
    match c.next() {
        Some(first) => first.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// A dash is a word separator on disk, so "Chapter Twenty-Seven" comes back as
/// three words. Only one pairing is ever meant as a hyphen — a tens word
/// followed by a units word — so put that one back and leave everything else
/// alone. "The Archive" stays two words; "Chapter Twenty-Seven" stays hyphenated.
pub(crate) fn rejoin_numbers(words: &[String]) -> String {
    const TENS: [&str; 8] = [
        "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    const UNITS: [&str; 9] = [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
    ];
    let mut out: Vec<String> = Vec::with_capacity(words.len());
    let mut i = 0;
    while i < words.len() {
        let w = words[i].to_lowercase();
        let next = words.get(i + 1).map(|n| n.to_lowercase());
        match next {
            Some(n) if TENS.contains(&w.as_str()) && UNITS.contains(&n.as_str()) => {
                out.push(format!("{}-{}", words[i], words[i + 1]));
                i += 2;
            }
            _ => {
                out.push(words[i].clone());
                i += 1;
            }
        }
    }
    out.join(" ")
}

/// Three parts, nine chapters each, three scenes in every chapter.
pub const PARTS: usize = 3;
pub const CHAPTERS_PER_PART: usize = 9;
pub const SCENES_PER_CHAPTER: usize = 3;

/// The front matter keeps one folder per edition, because a paperback, an
/// ebook and a submission each open differently.
pub const FRONT_MATTER_FORMATS: [&str; 3] = ["Manuscript Format", "Paperback", "Ebook"];

/// Back matter goes only into the reader editions: a submission ends at END.
pub const BACK_MATTER_FORMATS: [&str; 2] = ["Paperback", "Ebook"];

/// Where deleted things go. Inside `.grimoire/`, which is gitignored, but the
/// tree shows it so nothing ever just vanishes.
pub fn trash_dir(root: &Path) -> PathBuf {
    root.join(".grimoire/trash")
}

/// A Trash that WrOS can inspect or change without following a linked folder.
pub fn checked_trash(root: &Path) -> Result<PathBuf> {
    let trash = trash_dir(root);
    reject_linked_ancestors(root, &trash, "trash")?;
    Ok(trash)
}

/// What a book may call its largest division. A new one says the first
/// unless its writer picks another.
pub const PART_WORDS: [&str; 3] = ["Part", "Act", "Book"];

/// What goes in a new book's manuscript. A part with no title isn't a
/// folder: its chapters sit straight in `manuscript/`, a book with no parts.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub parts: Vec<ShapePart>,
    /// What the book calls its largest division, one of [`PART_WORDS`] as a
    /// rule. It names the parts added later too.
    pub part_label: String,
    /// The book's goal and a day's, written into novel.toml.
    pub target_words: usize,
    pub daily_target: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShapePart {
    pub title: Option<String>,
    pub chapters: Vec<ShapeChapter>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShapeChapter {
    pub title: String,
    pub scenes: Vec<ShapeScene>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShapeScene {
    pub title: String,
    /// `outline` for an empty one waiting to be written, `draft` for words
    /// brought in from elsewhere.
    pub status: &'static str,
    pub target: Option<usize>,
    pub body: String,
}

/// The shapes a new book can start in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Template {
    Novel,
    ShortStory,
    Poetry,
    Memoir,
    NonFiction,
    Article,
    Essay,
    Blank,
}

impl Template {
    pub const ALL: [Template; 8] = [
        Template::Novel,
        Template::ShortStory,
        Template::Poetry,
        Template::Memoir,
        Template::NonFiction,
        Template::Article,
        Template::Essay,
        Template::Blank,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Template::Novel => "Novel",
            Template::ShortStory => "Short story",
            Template::Poetry => "Poetry",
            Template::Memoir => "Memoir",
            Template::NonFiction => "Non-fiction",
            Template::Article => "Article",
            Template::Essay => "Essay",
            Template::Blank => "Blank",
        }
    }

    /// What it's for and what it starts with, in two short lines at most.
    pub fn about(self) -> &'static str {
        match self {
            Template::Novel => "Three parts of nine chapters, with three scenes in each.",
            Template::ShortStory => "A beginning, a middle and an end, three scenes in each.",
            Template::Poetry => "Three parts of ten poems. Each poem starts a page of its own.",
            Template::Memoir => "Your life, or a piece of it, in three parts of eight chapters.",
            Template::NonFiction => {
                "An introduction, three parts of three chapters, and an afterword."
            }
            Template::Article => "One piece in three sections: an opening, a body and an ending.",
            Template::Essay => "A paper for a class, in MLA 9: introduction, body, conclusion.",
            Template::Blank => "An empty manuscript. Build the rest your way.",
        }
    }

    /// What the manuscript starts with. A chapter with no title is no
    /// folder: its scenes sit straight in the manuscript, the way an essay's
    /// sections do.
    pub fn shape(self) -> Shape {
        match self {
            Template::Novel => Shape::novel(),
            Template::ShortStory => Shape::short_story(),
            Template::Poetry => Shape::poetry(),
            Template::Memoir => Shape::memoir(),
            Template::NonFiction => Shape::non_fiction(),
            Template::Article => Shape::in_sections(&ARTICLE, 1_500),
            Template::Essay => Shape::in_sections(&ESSAY, 3_000),
            Template::Blank => Shape::blank(),
        }
    }

    pub fn scaffold(self, root: &Path, title: Option<&str>) -> Result<()> {
        self.scaffold_split(root, title, PART_WORDS[0])
    }

    /// Start a project of this shape at `root`, its largest divisions called
    /// `word`.
    pub fn scaffold_split(self, root: &Path, title: Option<&str>, word: &str) -> Result<()> {
        let shape = self.shape().calling_parts(word);
        match self {
            Template::Novel | Template::ShortStory | Template::Blank => {
                scaffold_with(root, title, &shape)
            }
            Template::Poetry => scaffold_kind(
                root,
                title,
                &shape,
                "poetry",
                // A poem is headed by its own name, not by a number.
                "\n[manuscript]\nchapter_heading = \"title\"\nfirst_paragraph = \"flush\"\n",
            ),
            Template::Memoir => scaffold_kind(root, title, &shape, "memoir", ""),
            Template::NonFiction => scaffold_kind(root, title, &shape, "non-fiction", ""),
            Template::Article => scaffold_sections(root, title, &shape, false),
            Template::Essay => scaffold_sections(root, title, &shape, true),
        }
    }

    /// Template names as written on the command line.
    pub fn parse(s: &str) -> Option<Template> {
        match s.trim_start_matches('-').to_lowercase().as_str() {
            "novel" => Some(Template::Novel),
            "short-story" | "short" | "story" => Some(Template::ShortStory),
            "poetry" | "poems" => Some(Template::Poetry),
            "memoir" => Some(Template::Memoir),
            "non-fiction" | "nonfiction" => Some(Template::NonFiction),
            "article" => Some(Template::Article),
            "essay" => Some(Template::Essay),
            "blank" | "empty" => Some(Template::Blank),
            _ => None,
        }
    }
}

const ARTICLE: [&str; 3] = ["Opening", "Body", "Ending"];
const ESSAY: [&str; 3] = ["Introduction", "Body", "Conclusion"];

fn empty_scenes(n: usize, target: Option<usize>) -> Vec<ShapeScene> {
    empty_pieces("Scene", n, target)
}

fn empty_pieces(word: &str, n: usize, target: Option<usize>) -> Vec<ShapeScene> {
    (1..=n)
        .map(|s| ShapeScene {
            title: crate::manuscript::numbered(word, s),
            status: "outline",
            target,
            body: String::new(),
        })
        .collect()
}

impl Shape {
    /// A short story: three chapters (the beginning, the middle and the end)
    /// of three scenes, with no parts.
    pub fn short_story() -> Shape {
        Shape {
            parts: vec![ShapePart {
                title: None,
                chapters: (1..=3)
                    .map(|c| ShapeChapter {
                        title: crate::manuscript::numbered("Chapter", c),
                        scenes: empty_scenes(3, Some(550)),
                    })
                    .collect(),
            }],
            part_label: PART_WORDS[0].into(),
            target_words: 5_000,
            daily_target: 500,
        }
    }

    /// Parts of `chapters` chapters each, called `word` and numbered straight
    /// through the book, with the same `inside` every one of them.
    fn in_parts(word: &str, chapters: usize, inside: &[ShapeScene]) -> Vec<ShapePart> {
        let mut n = 0;
        (1..=PARTS)
            .map(|part| ShapePart {
                title: Some(crate::manuscript::numbered(PART_WORDS[0], part)),
                chapters: (1..=chapters)
                    .map(|_| {
                        n += 1;
                        ShapeChapter {
                            title: crate::manuscript::numbered(word, n),
                            scenes: inside.to_vec(),
                        }
                    })
                    .collect(),
            })
            .collect()
    }

    /// A book of poems: each is a chapter of its own, so each starts a page
    /// and is headed by its name.
    pub fn poetry() -> Shape {
        Shape {
            parts: Shape::in_parts("Poem", 10, &empty_pieces("Page", 1, None)),
            part_label: PART_WORDS[0].into(),
            target_words: 6_000,
            daily_target: 200,
        }
    }

    pub fn memoir() -> Shape {
        Shape {
            parts: Shape::in_parts("Chapter", 8, &empty_scenes(3, Some(1_000))),
            part_label: PART_WORDS[0].into(),
            target_words: 70_000,
            daily_target: 1_000,
        }
    }

    /// An introduction and an afterword, which aren't numbered, around three
    /// parts.
    pub fn non_fiction() -> Shape {
        let sections = empty_pieces("Section", 3, Some(1_800));
        let alone = |title: &str| ShapePart {
            title: None,
            chapters: vec![ShapeChapter {
                title: title.into(),
                scenes: sections.clone(),
            }],
        };
        let mut parts = Shape::in_parts("Chapter", 3, &sections);
        parts.insert(0, alone("Introduction"));
        parts.push(alone("Afterword"));
        Shape {
            parts,
            part_label: PART_WORDS[0].into(),
            target_words: 60_000,
            daily_target: 1_000,
        }
    }

    /// A short piece in named sections, with no chapters around them.
    fn in_sections(names: &[&str], target_words: usize) -> Shape {
        Shape {
            parts: vec![ShapePart {
                title: None,
                chapters: vec![ShapeChapter {
                    title: String::new(),
                    scenes: names
                        .iter()
                        .map(|name| ShapeScene {
                            title: (*name).into(),
                            status: "outline",
                            target: None,
                            body: String::new(),
                        })
                        .collect(),
                }],
            }],
            part_label: PART_WORDS[0].into(),
            target_words,
            daily_target: 500,
        }
    }

    /// Only an empty manuscript folder, with no kit or metadata.
    pub fn blank() -> Shape {
        Shape {
            parts: Vec::new(),
            part_label: PART_WORDS[0].into(),
            target_words: 80_000,
            daily_target: 1_000,
        }
    }

    /// This shape in a book that calls its largest division `word`.
    pub fn calling_parts(mut self, word: &str) -> Shape {
        let mut n = 0;
        for title in self.parts.iter_mut().filter_map(|p| p.title.as_mut()) {
            n += 1;
            *title = crate::manuscript::numbered(word, n);
        }
        self.part_label = word.into();
        self
    }

    /// The three-part shape every new book starts with: every chapter named
    /// and three empty scenes in each.
    pub fn novel() -> Shape {
        let mut chapter = 0usize;
        Shape {
            part_label: PART_WORDS[0].into(),
            target_words: 80_000,
            daily_target: 1_000,
            parts: (1..=PARTS)
                .map(|part| ShapePart {
                    title: Some(crate::manuscript::numbered(PART_WORDS[0], part)),
                    chapters: (1..=CHAPTERS_PER_PART)
                        .map(|_| {
                            // Chapters are numbered straight through the book,
                            // the way the finished manuscript numbers them.
                            chapter += 1;
                            ShapeChapter {
                                title: crate::manuscript::numbered("Chapter", chapter),
                                scenes: empty_scenes(SCENES_PER_CHAPTER, Some(1500)),
                            }
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}

/// Create a new book: every section, the three-act shape with every chapter
/// named and three empty scenes in each, starter front matter for each
/// edition, and the template sheets.
pub fn scaffold(root: &Path) -> Result<()> {
    scaffold_with(root, None, &Shape::novel())
}

/// Without settings the title is the name of the folder. A copy of the project
/// in a folder with another name has to be told.
pub fn keep_title(of: &Project, copy: &Path) -> Result<()> {
    let settings = project_files::path(copy, FileKind::Settings);
    match settings.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
        Ok(_) => return Ok(()),
    }
    let title = std::collections::BTreeMap::from([("title", &of.meta.title)]);
    write_new(&settings, &toml::to_string(&title)?)
}

fn scaffold_title(root: &Path, title: Option<&str>) -> String {
    title
        .map(str::to_owned)
        .or_else(|| root.file_name().map(|s| display_title(Path::new(s), None)))
        .unwrap_or_else(|| "Untitled".into())
}

/// An essay or an article: its sections straight in the manuscript, room for
/// notes, research and sources, and none of a book's front matter. The two
/// differ in how they're set: only an essay starts as an `mla` paper.
fn scaffold_sections(root: &Path, title: Option<&str>, shape: &Shape, mla: bool) -> Result<()> {
    crate::projects_shelf::check_project_destination(root)?;
    let manuscript = Area::Manuscript.path(root);
    let settings = project_files::new_path(root, FileKind::Settings);
    let sources = root.join("sources.json");
    let guide = Area::Format.path(root);
    for path in [&manuscript, &settings, &sources, &guide] {
        match path.symlink_metadata() {
            Ok(_) => anyhow::bail!("{} already exists", path.display()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("checking {}", path.display())),
        }
    }
    // Serialize the title instead of interpolating it in quoted TOML.
    let title = toml::to_string(&std::collections::BTreeMap::from([(
        "title",
        scaffold_title(root, title),
    )]))?;
    for area in [Area::Notes, Area::Research] {
        let path = area.path(root);
        fs::create_dir_all(&path).with_context(|| format!("creating {}", path.display()))?;
    }
    write_new(
        &settings,
        &format!(
            "{title}author = \"\"\ndraft = \"1\"\ntemplate = \"essay\"\n{}\
             target_words = {}\ndaily_target = {}\n",
            if mla {
                "export_profile = \"mla-9\"\n"
            } else {
                ""
            },
            shape.target_words,
            shape.daily_target
        ),
    )?;
    write_new(&sources, "[]\n")?;
    write_new(
        &guide,
        &format!(
            "# {}\n\nWrite in the three sections under Manuscript. Rename, reorder or add sections as needed.\n\
             Keep claims and quotes in Notes or Research. Project sources are saved in sources.json.\n",
            if mla { "Essay" } else { "Article" }
        ),
    )?;
    write_new(&root.join(".gitignore"), DEFAULT_GITIGNORE)?;
    crate::sessions::assign_id(root, false)?;

    fs::create_dir(&manuscript).with_context(|| format!("creating {}", manuscript.display()))?;
    let chapters = shape.parts.iter().flat_map(|part| &part.chapters);
    for section in chapters.flat_map(|chapter| &chapter.scenes) {
        create(&manuscript, &section.title, false)?;
    }
    Ok(())
}

/// Create a new book with `shape` in its manuscript, titled `title` (or
/// after its folder). An empty shape gets only a manuscript folder; other
/// shapes get the sections and starter pages.
pub fn scaffold_with(root: &Path, title: Option<&str>, shape: &Shape) -> Result<()> {
    scaffold_kind(root, title, shape, "", "")
}

/// [`scaffold_with`], saying in the settings what `kind` of project it is
/// (nothing for a story) and ending them with `more`.
fn scaffold_kind(
    root: &Path,
    title: Option<&str>,
    shape: &Shape,
    kind: &str,
    more: &str,
) -> Result<()> {
    crate::projects_shelf::check_project_destination(root)?;
    if root.join("manuscript").is_dir() {
        anyhow::bail!("{} already contains a manuscript/", root.display());
    }
    if shape.parts.is_empty() {
        let manuscript = root.join("manuscript");
        fs::create_dir_all(&manuscript)
            .with_context(|| format!("creating {}", manuscript.display()))?;
        return Ok(());
    }

    let title = scaffold_title(root, title);
    // A TOML string, escaped as TOML wants (a `\` in a title would otherwise
    // leave a project.toml that can't be read).
    let quoted = |words: &str| toml::Value::String(words.to_string()).to_string();

    fs::create_dir_all(root).with_context(|| format!("creating {}", root.display()))?;
    write_new(
        &project_files::new_path(root, FileKind::Settings),
        &format!(
            "title = {}\nauthor = \"\"\ndraft = \"1\"\n{}target_words = {}\ndaily_target = {}\n\n\
             # What this project calls its largest division: Part, Act, Book…\n\
             part_label = {}\n{more}",
            quoted(&title),
            if kind.is_empty() {
                String::new()
            } else {
                format!("template = {}\n", quoted(kind))
            },
            shape.target_words,
            shape.daily_target,
            quoted(&shape.part_label)
        ),
    )?;

    let manuscript = root.join("manuscript");
    fs::create_dir_all(&manuscript)
        .with_context(|| format!("creating {}", manuscript.display()))?;
    let folder = |dir: &Path, n: usize, name: &str, ext: &str| {
        dir.join(crate::names::fit(
            dir,
            &format!("{n:02}-"),
            &crate::names::stem(name),
            ext,
        ))
    };
    let mut place = 0usize;
    for part in &shape.parts {
        let part_dir = match &part.title {
            Some(t) => {
                place += 1;
                let dir = folder(&manuscript, place, t, "");
                fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
                crate::titles::put_folder_title(&dir, Some(t))?;
                dir
            }
            None => manuscript.clone(),
        };
        for (c, chapter) in part.chapters.iter().enumerate() {
            let n = if part.title.is_some() {
                c + 1
            } else {
                place += 1;
                place
            };
            let ch_dir = folder(&part_dir, n, &chapter.title, "");
            fs::create_dir_all(&ch_dir)
                .with_context(|| format!("creating {}", ch_dir.display()))?;
            crate::titles::put_folder_title(&ch_dir, Some(&chapter.title))?;
            for (i, scene) in chapter.scenes.iter().enumerate() {
                let path = folder(&ch_dir, i + 1, &scene.title, ".md");
                let target = scene
                    .target
                    .map(|t| format!("target: {t}\n"))
                    .unwrap_or_default();
                let body = scene.body.trim_end();
                write_new(
                    &path,
                    &format!(
                        "---\ntitle: {}\npov:\nstatus: {}\nsynopsis:\n{target}---\n\n{body}{}",
                        front::quoted(&scene.title),
                        scene.status,
                        if body.is_empty() { "" } else { "\n" }
                    ),
                )?;
            }
        }
    }

    add_sections(root, true)?;
    write_new(&root.join(".gitignore"), DEFAULT_GITIGNORE)?;
    Ok(())
}

/// Make whichever sections are missing, with their starter documents. A new
/// book (`fresh`) also gets starter front matter; an existing one only gets
/// the empty per-edition folders, so nothing new turns up in its exports.
fn add_sections(root: &Path, fresh: bool) -> Result<Vec<String>> {
    let mut added = Vec::new();
    for area in Area::ALL {
        let path = area.path(root);
        if area == Area::Trash && checked_trash(root).is_err() {
            continue;
        }
        if area == Area::Format {
            if !path.exists() {
                write_new(&path, starter::NOVEL_FORMAT)?;
                added.push(area.title().to_string());
            }
            continue;
        }
        if !path.is_dir() {
            fs::create_dir_all(&path).with_context(|| format!("creating {}", path.display()))?;
            if area != Area::Trash {
                added.push(area.title().to_string());
            }
            if area == Area::Templates {
                write_new(
                    &path.join("01-Character-Sketch.md"),
                    starter::CHARACTER_SKETCH,
                )?;
                write_new(&path.join("02-Setting-Sketch.md"), starter::SETTING_SKETCH)?;
            }
        }
    }

    let fm = Area::FrontMatter.path(root);
    for (i, edition) in FRONT_MATTER_FORMATS.iter().enumerate() {
        if has_folder(&fm, edition) {
            continue;
        }
        let dir = fm.join(numbered_dir(i + 1, edition));
        fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        if fresh {
            if *edition == "Manuscript Format" {
                write_new(&dir.join("01-Title-Page.md"), starter::SUBMISSION_TITLE)?;
            } else {
                write_new(&dir.join("01-Title-Page.md"), starter::TITLE_PAGE)?;
                write_new(&dir.join("02-Copyright.md"), starter::COPYRIGHT)?;
                write_new(&dir.join("03-Dedication.md"), starter::DEDICATION)?;
            }
        }
    }

    let bm = Area::BackMatter.path(root);
    for (i, edition) in BACK_MATTER_FORMATS.iter().enumerate() {
        if has_folder(&bm, edition) {
            continue;
        }
        let dir = bm.join(numbered_dir(i + 1, edition));
        fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        if fresh {
            write_new(
                &dir.join("01-Acknowledgements.md"),
                starter::ACKNOWLEDGEMENTS,
            )?;
            write_new(
                &dir.join("02-About-the-Author.md"),
                starter::ABOUT_THE_AUTHOR,
            )?;
            write_new(&dir.join("03-Also-By.md"), starter::ALSO_BY)?;
        }
    }

    let research = Area::Research.path(root);
    if !has_folder(&research, "Sample Output") {
        let dir = research.join(numbered_dir(next_number(&research)?, "Sample Output"));
        fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    Ok(added)
}

/// Is there a folder in `dir` that reads as `name`, numbered or not?
fn has_folder(dir: &Path, name: &str) -> bool {
    fs::read_dir(dir).is_ok_and(|rd| {
        rd.flatten()
            .map(|e| e.path())
            .any(|p| p.is_dir() && crate::titles::of_folder(&p).eq_ignore_ascii_case(name))
    })
}

/// Bring a book made before sections into their shape, once, when it opens.
/// Nothing is deleted and nothing is overwritten: the notebook's Characters,
/// Places and Research folders move up to be sections of their own, a Notes
/// folder inside the notes empties into them, missing sections are made, and
/// `[[links]]` follow every move. A book's parts keep their names.
/// Returns what it did, for the status line; empty when the book was already
/// in shape.
pub fn upgrade(root: &Path) -> Result<Vec<String>> {
    if !is_here(root) {
        bail!(AWAY);
    }
    if !root.join("manuscript").is_dir() {
        return Ok(Vec::new());
    }
    let settings = project_files::path(root, FileKind::Settings);
    if fs::read_to_string(settings)
        .ok()
        .and_then(|text| ProjectMeta::from_settings(&text).ok())
        .is_some_and(|meta| meta.is_essay())
    {
        return Ok(Vec::new());
    }
    let mut done = Vec::new();
    let mut renames: Vec<(PathBuf, PathBuf)> = Vec::new();

    // Out of the notebook, into sections.
    let notes = Area::Notes.path(root);
    for dir in tree_entries(&notes).into_iter().filter(|p| p.is_dir()) {
        let area = match crate::titles::of_folder(&dir).to_lowercase().as_str() {
            "characters" => Area::Characters,
            "places" => Area::Places,
            "research" => Area::Research,
            "notes" => Area::Notes,
            _ => continue,
        };
        let target = area.path(root);
        let empty = |p: &Path| fs::read_dir(p).is_ok_and(|mut rd| rd.next().is_none());
        if area != Area::Notes && (!target.exists() || empty(&target)) {
            if target.exists() {
                fs::remove_dir(&target)
                    .with_context(|| format!("replacing {}", target.display()))?;
            }
            move_up(&dir, &target).with_context(|| format!("moving {}", dir.display()))?;
            renames.push((dir.clone(), target));
        } else {
            // Merge what doesn't collide; anything that would is left where it is.
            for item in tree_entries(&dir) {
                let to = target.join(item.file_name().unwrap_or_default());
                if !to.exists() {
                    move_up(&item, &to).with_context(|| format!("moving {}", item.display()))?;
                    renames.push((item, to));
                }
            }
            if empty(&dir) {
                let _ = fs::remove_dir(&dir);
            }
        }
        done.push(format!("{} is its own section", area.title()));
    }

    // 0.3.0–0.3.6 renamed a label-less book's parts to pages without writing
    // the word down. Parts are the default again, so such a book says "Page"
    // in novel.toml to go on naming new ones the way its folders already read.
    // Nothing is renamed.
    if let Some(noted) = keep_page_label(root)? {
        done.push(noted);
    }

    // Complete an existing kit or a migrated notebook. A book without either
    // stays bare, even if the writer later adds novel.toml or a notes folder.
    if Area::Format.path(root).exists() || !renames.is_empty() {
        let added = add_sections(root, false)?;
        if !added.is_empty() {
            done.push(format!("added {}", added.join(", ")));
        }
    }
    if !renames.is_empty() {
        rewrite_links(root, &renames);
        if let Ok(mut pins) = crate::pins::Store::load(root) {
            let _ = pins.update(|state| Ok(state.follow(root, &renames)));
        }
    }
    Ok(done)
}

/// Move one thing out of the notebook, and all that's kept for it. Nothing is
/// at `to`.
fn move_up(from: &Path, to: &Path) -> Result<()> {
    let renames = [(from.to_path_buf(), to.to_path_buf())];
    crate::recovery::while_moving(&renames, || {
        crate::review_notes::MoveGuard::moving(&renames, || Ok(atomic::move_new(from, to)?))
    })
    .map(|guard| _ = crate::review_notes::MoveGuard::warning(guard))
}

/// For a book with no `part_label` whose manuscript is divided into pages
/// (`01-Page-One`, as 0.3.0–0.3.6 renamed them), write `part_label = "Page"`
/// so new ones match. `Some(what it did)`, for the status line.
fn keep_page_label(root: &Path) -> Result<Option<String>> {
    let toml_path = project_files::path(root, FileKind::Settings);
    // One that can't be read (an online-only file not downloaded yet) or has a mistake in it is
    // left alone, not taken for an empty one: writing "part_label" into that would replace the
    // project's title and targets with a single line.
    let table = match fs::read_to_string(&toml_path) {
        Ok(text) => match toml::from_str::<toml::Table>(&text) {
            Ok(table) => table,
            Err(_) => return Ok(None),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => toml::Table::new(),
        Err(_) => return Ok(None),
    };
    if table.contains_key("part_label") {
        return Ok(None);
    }
    let in_pages = tree_entries(&Area::Manuscript.path(root))
        .into_iter()
        .any(|p| p.is_dir() && is_page_folder(&p));
    if !in_pages {
        return Ok(None);
    }
    crate::submission::save_part_label(root, "Page")?;
    Ok(Some(
        "this project counts in pages, as its folders do".into(),
    ))
}

/// `02-Page-Two`, `01-page-one`, `PAGE III` — a folder named as a page.
fn is_page_folder(dir: &Path) -> bool {
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    let rest =
        name.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '-' | '_' | ' '));
    rest.get(..4)
        .is_some_and(|w| w.eq_ignore_ascii_case("page"))
        && !rest[4..]
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric())
}

/// What a new book starts with in its documents.
mod starter {
    // Written to be read in Grimoire's editor, which shows Markdown as typed:
    // plain prose, no emphasis marks or code quotes.
    pub const NOVEL_FORMAT: &str = "---\ntitle: \"Project Format\"\n---\n\n\
How this project is laid out. Every section of the tree folds: Enter or Space \
opens and closes one. Esc opens the menu, from anywhere.\n\n\
MANUSCRIPT is the writing itself: parts hold chapters, chapters hold scenes. In \
the tree, p makes a part, c a chapter and n a scene. Only what's in here counts \
toward your word count and goes into an export. If you call parts Act or Book \
instead, change part_label in project.toml.\n\n\
CHARACTERS and PLACES are your notebook. Their names teach the spellchecker, \
and Ctrl-O on a name in a scene opens its note beside the scene.\n\n\
FRONT MATTER holds the pages before chapter one, one folder per edition: \
Manuscript Format for a Word submission, Ebook for the EPUB, Paperback for print. \
The starter pages stay out of exports until you want them: each begins with \
the line compile: false, and changing it to compile: true puts it in.\n\n\
NOTES and RESEARCH are for everything else you gather. Sample Output, in \
Research, is a place to keep exports you want to compare.\n\n\
TEMPLATE SHEETS are blank forms. In the tree, f on one makes a copy in Characters or Places to fill in.\n\n\
TRASH keeps whatever you delete until you delete it from there too.\n";

    pub const CHARACTER_SKETCH: &str = "---\ntitle: \"Character Sketch\"\n---\n\n\
Name:\nAlso called:\nRole in the story:\nAge:\nAppearance:\n\n\
## Wants\n\n## Needs\n\n## Fears\n\n## Voice\nHow they talk, and what they never say.\n\n\
## Arc\nWho they are on the first page, and on the last.\n\n## Relationships\n";

    pub const SETTING_SKETCH: &str = "---\ntitle: \"Setting Sketch\"\n---\n\n\
Name:\nWhere it is:\nWhen:\n\n## First impression\nWhat someone notices walking in.\n\n\
## Senses\nSights, sounds, smells, weather, light.\n\n## History\n\n## Who lives or works here\n\n\
## What happens here\nScenes that use it, and why the story needs it.\n";

    pub const SUBMISSION_TITLE: &str = "---\ntitle: \"Title Page\"\ncompile: false\n---\n\n\
While this says compile: false, the Word export makes a standard title page \
from project.toml: your name, the title and a rounded word count. Change it to \
compile: true and write your own here to use it instead.\n";

    pub const TITLE_PAGE: &str =
        "---\ntitle: \"Title Page\"\ncompile: false\n---\n\n# Title\n\nAuthor Name\n";

    pub const COPYRIGHT: &str = "---\ntitle: \"Copyright\"\ncompile: false\n---\n\n\
Copyright © Year Author Name\n\nAll rights reserved. No part of this book may be reproduced \
without permission, except for brief quotations in reviews.\n\n\
This is a work of fiction. Names, characters, places and incidents are products of the \
author's imagination.\n";

    pub const DEDICATION: &str = "---\ntitle: \"Dedication\"\ncompile: false\n---\n\nFor\n";

    pub const ACKNOWLEDGEMENTS: &str = "---\ntitle: \"Acknowledgements\"\ncompile: false\n---\n\n\
# Acknowledgements\n\nThank you to\n";

    pub const ABOUT_THE_AUTHOR: &str = "---\ntitle: \"About the Author\"\ncompile: false\n---\n\n\
# About the Author\n\nAuthor Name lives in\n";

    pub const ALSO_BY: &str = "---\ntitle: \"Also By\"\ncompile: false\n---\n\n\
# Also by Author Name\n\nTitle One\n";
}

/// `7` and "Chapter Seven" make `07-Chapter-Seven`.
fn numbered_dir(n: usize, name: &str) -> String {
    format!("{:02}-{}", n, crate::names::stem(name))
}

fn write_new(path: &Path, body: &str) -> Result<()> {
    if path.exists() {
        return Ok(());
    }
    // One that came just now stays too.
    sync::save_guarded(path, body, None).map(|_| ())
}

/// Make a new scene (`.md`) or folder at the end of `dir`, numbered after
/// whatever is already there. Nothing existing is renamed, so links from
/// Obsidian or anywhere else keep working. Returns the new path.
pub fn create(dir: &Path, name: &str, folder: bool) -> Result<PathBuf> {
    create_with(dir, name, folder, &|_| Ok(()))
}

/// [`create`], with `before` told the new path just before anything is there: the time to let go
/// of what an older thing at that path left behind. If that fails, nothing is made.
pub fn create_with(
    dir: &Path,
    name: &str,
    folder: bool,
    before: &dyn Fn(&Path) -> Result<()>,
) -> Result<PathBuf> {
    let name = one_line(name);
    let name = if name.is_empty() { "Untitled" } else { &name };
    // The folder can be missing from a project that's there. A missing project
    // isn't made again around it.
    if !dir.exists() && book_root(dir).is_none() {
        bail!(AWAY);
    }
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let prefix = format!("{:02}-", next_number(dir)?);
    let ext = if folder { "" } else { ".md" };
    let file = crate::names::fit(dir, &prefix, &crate::names::stem(name), ext);
    if let Some(other) = crate::names::clash(dir, &file, None) {
        anyhow::bail!("{}", clash_message(&file, &other));
    }
    let path = dir.join(&file);
    // From making way for it until it is there: words another window sets aside meanwhile, for a
    // scene that was here before, would become this one's.
    let _turn = match book_root(dir) {
        Some(root) => Some(crate::recovery::take_turn(&root)?),
        None => None,
    };
    if folder {
        if !path.exists() {
            before(&path)?;
        }
        fs::create_dir(&path).with_context(|| format!("creating {}", path.display()))?;
        if crate::titles::is_manuscript_folder(&path)
            && let Err(error) = crate::titles::put_folder_title(&path, Some(name))
        {
            let _ = fs::remove_dir(&path);
            return Err(error);
        }
        return Ok(path);
    }
    let taken = || anyhow::anyhow!("{} already exists", path.display());
    if path.exists() {
        return Err(taken());
    }
    before(&path)?;
    // The title is kept exactly as typed; only the filename is tidied.
    let title = front::quoted(name);
    let text = format!("---\ntitle: {title}\npov:\nstatus: draft\nsynopsis:\n---\n\n");
    match sync::save_guarded(&path, &text, None)? {
        SaveOutcome::Written => Ok(path),
        SaveOutcome::Conflict { .. } => Err(taken()),
    }
}

pub use crate::rename::{Renamed, rename_back, rename_with_dictionary};

/// Rename a scene or folder where it stands.
pub fn rename(path: &Path, name: &str) -> Result<PathBuf> {
    rename_with_links(path, name).map(|(path, _)| path)
}

pub fn rename_with_links(path: &Path, name: &str) -> Result<(PathBuf, Vec<PathBuf>)> {
    rename_with_dictionary(path, name, &|_| false).map(|done| (done.to, done.pending))
}

/// The book `dir` is in: the nearest folder above it (or it) with a
/// settings file or a manuscript folder.
pub(crate) fn book_root(dir: &Path) -> Option<PathBuf> {
    // A chapter can be called "manuscript" too, so what only a project has decides, if there is any.
    dir.ancestors()
        .find(|a| {
            project_files::path(a, FileKind::Settings).is_file() || a.join(".grimoire").is_dir()
        })
        .or_else(|| dir.ancestors().find(|a| a.join("manuscript").is_dir()))
        .map(Path::to_path_buf)
}

/// Why a name can't be used: `file` would be the same file as `other` to a
/// client that ignores capitals and accents.
pub(crate) fn clash_message(file: &str, other: &Path) -> String {
    let theirs = other.file_name().unwrap_or_default().to_string_lossy();
    format!(
        "“{file}” would clash with “{theirs}”: Dropbox, Box, Macs and Windows treat names \
         that differ only in capitals or accents as one file"
    )
}

/// Why nothing is written while [`is_here`] says no.
pub const AWAY: &str = "the project's folder isn't there just now";

/// Is the book there? It isn't when its drive was pulled out, when a network
/// drive dropped, or when its folder was moved while it was open. What's left
/// then is nothing, or the empty folder the drive was attached to. None of its
/// scenes were deleted, and nothing may be made where they were: it would be
/// hidden as soon as the drive is back, and the words in it with it.
pub fn is_here(root: &Path) -> bool {
    fs::read_dir(root).is_ok_and(|mut entries| {
        entries.any(|e| e.is_ok_and(|e| !e.file_name().as_encoded_bytes().starts_with(b".")))
    })
}

/// The folder for one of WrOS's own files in the project, made if it's needed. Nothing is made for a
/// project whose folder has gone: an empty skeleton would stand where it was.
pub(crate) fn room_for(root: &Path, file: &Path) -> Result<()> {
    if !is_here(root) && !root.join(".grimoire").is_dir() {
        bail!(AWAY);
    }
    let dir = file.parent().context("the file has no folder")?;
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))
}

/// A folder of Grimoire's own in the book, made if it's needed:
/// `.grimoire/<name>`, or `.grimoire` itself for "". Never made for a book
/// that isn't there.
pub(crate) fn own_dir(root: &Path, name: &str) -> Result<PathBuf> {
    if !is_here(root) {
        bail!(AWAY);
    }
    let dir = if name == "trash" {
        checked_trash(root)?
    } else {
        root.join(".grimoire").join(name)
    };
    fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    Ok(dir)
}

/// Move something out of the tree rather than destroying it. `.grimoire/` is
/// gitignored, so the trash never reaches a commit — and with no undo in the
/// editor yet, a delete key must not be the last word. Returns where it went.
pub fn trash(root: &Path, path: &Path) -> Result<PathBuf> {
    trash_checked(root, path, path, || Ok(()))
}

/// Use the held source for the move and the original path for notes and Restore.
pub fn trash_pinned(root: &Path, path: &Path, source: &Path) -> Result<PathBuf> {
    trash_checked(root, path, source, || Ok(()))
}

fn trash_checked(
    root: &Path,
    path: &Path,
    source: &Path,
    check: impl FnOnce() -> Result<()>,
) -> Result<PathBuf> {
    let dir = own_dir(root, "trash")?;
    let name = path
        .file_name()
        .context("there is nothing there to delete")?
        .to_string_lossy();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Every chapter's first scene has the same file name, so two deletes in
    // one second would share a name — and a rename onto a file replaces it.
    // The first name that's free: its revision notes have to know it before anything moves.
    let mut n = 1;
    let target = loop {
        let before = match n {
            1 => format!("{stamp}-"),
            n if n >= 10 => format!("{stamp}-#{n}-"),
            n => format!("{stamp}-{n}-"),
        };
        let free = names::squeezed(&before, &name, |name| {
            let target = dir.join(name);
            match target.symlink_metadata() {
                Ok(_) => Err(std::io::ErrorKind::AlreadyExists.into()),
                Err(e) if e.kind() == std::io::ErrorKind::InvalidFilename => Err(e),
                Err(_) => Ok(target),
            }
        });
        match free {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            free => {
                break free.with_context(|| format!("moving {} to the trash", path.display()))?;
            }
        }
    };
    // Words another window is setting aside for it right now have to go along.
    let _turn = crate::recovery::take_turn(root)?;
    let waiting = crate::recovery::set_aside_folders(root)?;
    let renames = [(path.into(), target.clone())];
    let guard = crate::review_notes::MoveGuard::moving(&renames, || {
        check()?;
        // Never over something that took the name meanwhile.
        Ok(atomic::move_new(source, &target)?)
    })
    .with_context(|| format!("moving {} to the trash", path.display()))?;
    crate::recovery::follow_from(root, &renames, &waiting);
    // Where it came from, so Restore can put it back there. A hidden file,
    // so the Trash section never shows it.
    note_trash_origin(root, &target, path);
    crate::review_notes::MoveGuard::finish(guard).map_err(|e| {
        e.context(TrashedTo {
            target: target.clone(),
        })
    })?;
    Ok(target)
}

/// The error `trash` returns when the item did reach the Trash but a later
/// step failed: `target` is where it went.
#[derive(Debug)]
pub struct TrashedTo {
    pub target: PathBuf,
}

/// A late revision-note failure changes the message, but the path did move.
pub fn trash_with_note(root: &Path, path: &Path) -> Result<(PathBuf, Option<String>)> {
    trash_checked_with_note(root, path, || Ok(()))
}

fn trash_checked_with_note(
    root: &Path,
    path: &Path,
    check: impl FnOnce() -> Result<()>,
) -> Result<(PathBuf, Option<String>)> {
    match trash_checked(root, path, path, check) {
        Ok(to) => Ok((to, None)),
        Err(e) => match e.downcast_ref::<TrashedTo>() {
            Some(moved) => Ok((
                moved.target.clone(),
                Some("Reconnect the revision notes.".into()),
            )),
            None => Err(e),
        },
    }
}

impl std::fmt::Display for TrashedTo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "moved to {} but not fully recorded",
            self.target.display()
        )
    }
}

/// Held while the Trash's origin record is changed: a restore from backup adds to the same record
/// from its own process.
enum TrashLock {
    Held(#[allow(dead_code)] HeldTrash),
    /// This folder can't be locked, here or by the restore.
    Unsupported,
    /// Still held after two seconds, by a restore on a slow drive. The writer is waiting, so this
    /// goes no further, and the record itself is left alone.
    Busy,
}

struct HeldTrash(fs::File);

thread_local! {
    static TRASH_IS_OURS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl Drop for HeldTrash {
    fn drop(&mut self) {
        // A program WrOS starts has every open file for an instant, so closing it isn't enough.
        let _ = self.0.unlock();
        TRASH_IS_OURS.set(false);
    }
}

impl TrashLock {
    fn take(trash: &Path) -> Self {
        // A restore that sends older words to the Trash has it already. Waiting for itself would
        // only take time, and their line can join the record later.
        if TRASH_IS_OURS.get() {
            return TrashLock::Busy;
        }
        let Ok(folder) = fs::File::open(trash) else {
            return TrashLock::Unsupported;
        };
        for _ in 0..40 {
            match folder.try_lock() {
                Ok(()) => {
                    TRASH_IS_OURS.set(true);
                    return TrashLock::Held(HeldTrash(folder));
                }
                Err(fs::TryLockError::WouldBlock) => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(fs::TryLockError::Error(_)) => return TrashLock::Unsupported,
            }
        }
        TrashLock::Busy
    }

    fn may_rewrite(&self) -> bool {
        !matches!(self, TrashLock::Busy)
    }
}

/// Remember that `went` (at the top of the Trash) came from `from`, so
/// Restore can put it back there.
pub(crate) fn note_trash_origin(root: &Path, went: &Path, from: &Path) {
    note_origin(root, went, from, &|file| fs::remove_file(file));
}

/// Keep the home of a trashed item with its folder when the outline moves.
pub(crate) fn follow_trash_origins(root: &Path, renames: &[(PathBuf, PathBuf)]) -> Option<String> {
    follow_origins(root, renames, None)
}

/// A folder that came back from the Trash: where it was, where it is now, and
/// what had gone from it to the Trash before it went itself.
struct CameBack {
    was: PathBuf,
    now: PathBuf,
    names: std::collections::HashSet<String>,
}

fn follow_origins(
    root: &Path,
    renames: &[(PathBuf, PathBuf)],
    back: Option<&CameBack>,
) -> Option<String> {
    let trash = trash_dir(root);
    let folders: Vec<_> = renames
        .iter()
        .filter(|(from, to)| {
            !from.starts_with(&trash) && to.symlink_metadata().is_ok_and(|meta| meta.is_dir())
        })
        // One that goes back into the Trash belongs where it came from.
        .filter_map(|(from, to)| {
            let home = match to.starts_with(&trash) {
                true => trashed_from(root, to)?,
                false => to.clone(),
            };
            Some((from, home))
        })
        .collect();
    let back = back.filter(|b| !b.names.is_empty() && b.now.is_dir());
    if (folders.is_empty() && back.is_none())
        || !trash.symlink_metadata().is_ok_and(|meta| meta.is_dir())
    {
        return None;
    }
    let warning = "Couldn't update the original folders in the Trash.";
    let lock = TrashLock::take(&trash);
    let origins = read_origins(&trash);
    if !lock.may_rewrite() || !origins.whole || !origins.complete {
        return Some(warning.into());
    }
    let mut seen = std::collections::HashSet::new();
    let mut changed = std::collections::HashMap::new();
    let mut changes = String::new();
    // What went to the Trash later comes first here. If one of these folders is
    // newer than one that went from its place, what went before isn't from it.
    let mut newer = vec![false; folders.len()];
    for (name, was) in origins
        .text
        .lines()
        .rev()
        .filter_map(|line| line.split_once('\t'))
    {
        if !seen.insert(name) || !is_safe_rel_path(Path::new(was)) {
            continue;
        }
        let was = root.join(was);
        let inside = |from: &Path, to: &Path| {
            let rest = was.strip_prefix(from).ok()?;
            (!rest.as_os_str().is_empty()).then(|| to.join(rest))
        };
        let now = if let Some(back) = back.filter(|b| b.names.contains(name)) {
            inside(&back.was, &back.now)
        } else {
            let mut all = folders.iter().zip(&newer).filter(|(_, newer)| !**newer);
            all.find_map(|((from, to), _)| inside(from, to))
        };
        for ((from, _), newer) in folders.iter().zip(&mut newer) {
            *newer |= from.starts_with(&was) && trash.join(name).symlink_metadata().is_ok();
        }
        if let Some(now) = now.filter(|now| *now != was)
            && let Ok(now) = now.strip_prefix(root)
        {
            use std::fmt::Write;
            let _ = writeln!(changes, "{name}\t{}", now.display());
            changed.insert(name, format!("{name}\t{}", now.display()));
        }
    }
    if changes.is_empty() {
        return None;
    }
    if queue_origins(&trash, origins.last, &changes).is_ok() {
        #[cfg(test)]
        if let Some(other) = BEFORE_SETTLED.take() {
            other(&trash);
        }
        let settled = read_origins(&trash);
        // What something else added meanwhile goes into the record as it is. If it changed the
        // record itself, the lines that wait are enough.
        let added = (settled.text)
            .strip_prefix(&origins.text)
            .and_then(|rest| rest.split_once(&changes));
        if let Some((before, after)) = added.filter(|_| settled.whole && settled.complete) {
            // Keep the last entry in its original slot, including across undo.
            let mut kept = std::collections::HashSet::new();
            let mut lines: Vec<_> = origins
                .text
                .lines()
                .rev()
                .filter_map(|line| {
                    if let Some((name, _)) = line.split_once('\t')
                        && let Some(update) = changed.get(name)
                    {
                        return kept.insert(name).then_some(update.as_str());
                    }
                    Some(line)
                })
                .collect();
            lines.reverse();
            let text = format!("{}\n{before}{after}", lines.join("\n"));
            write_origins(&trash, &text, &settled.waiting, &|file| {
                fs::remove_file(file)
            });
        }
        None
    } else {
        Some(warning.into())
    }
}

#[cfg(test)]
thread_local! {
    /// Something else deletes a scene while the record is brought up to date.
    static BEFORE_SETTLED: std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
}

/// `clear` removes a line that has joined the record; tests use it to be a power cut.
fn note_origin(
    root: &Path,
    went: &Path,
    from: &Path,
    clear: &dyn Fn(&Path) -> std::io::Result<()>,
) {
    let (Ok(rel), Some(went)) = (from.strip_prefix(root), went.file_name()) else {
        return;
    };
    let line = format!(
        "{}	{}
",
        went.to_string_lossy(),
        rel.to_string_lossy()
    );
    let trash = trash_dir(root);
    let lock = TrashLock::take(&trash);
    // It waits in a file of its own first, behind any others, and counts from then on. The last line
    // about a name is the one that holds. If the power goes while they join the record, those still
    // waiting are read again after it, and this one is still the last.
    let _ = queue_origins(&trash, read_origins(&trash).last, &line);
    // If something else has the lock, the writer goes on. The next change that has it takes the
    // line into the record.
    let origins = read_origins(&trash);
    if lock.may_rewrite() && origins.whole && origins.complete {
        write_origins(&trash, &origins.text, &origins.waiting, clear);
    }
}

fn queue_origins(trash: &Path, last: u128, lines: &str) -> Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let place = now.as_nanos().max(last.saturating_add(1));
    let own = trash.join(format!(
        "{ORIGINS}-{place:020}-{}-{:06}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    crate::atomic::write_text(&own, lines)
}

#[derive(Default)]
struct Origins {
    /// The record, with the lines still waiting to join it at the end.
    text: String,
    /// The files those lines are in.
    waiting: Vec<PathBuf>,
    /// The highest number any such file has, even one that can't be read.
    last: u128,
    /// Whether the record itself could be read. One that couldn't must not be replaced.
    whole: bool,
    /// Whether the waiting lines could be looked for and read. If not, one may be missing from
    /// `text`, and the others wait with it: read on its own later, it would seem to be the newest.
    complete: bool,
}

fn read_origins(trash: &Path) -> Origins {
    // Without the lock, a waiting line can join the record between reading the two. Then it is
    // gone from where it was listed, and the record has to be read again.
    for _ in 0..4 {
        if let Some(read) = read_origins_once(trash, &|| {}) {
            return read;
        }
    }
    read_origins_once(trash, &|| {}).unwrap_or_default()
}

/// `None` if a waiting line went away meanwhile. `listed` runs once they are listed and the record
/// is read; tests use it to be the other program.
fn read_origins_once(trash: &Path, listed: &dyn Fn()) -> Option<Origins> {
    let listing = fs::read_dir(trash);
    let mut complete = !matches!(&listing, Err(e) if e.kind() != std::io::ErrorKind::NotFound);
    let mut waiting = Vec::new();
    for entry in listing.into_iter().flatten() {
        // One that can't be looked at could have been a waiting line.
        let Ok(entry) = entry else {
            complete = false;
            continue;
        };
        let name = entry.file_name();
        if !name.to_str().is_some_and(|n| n.starts_with(".origins-")) {
            continue;
        }
        match entry.file_type() {
            Ok(kind) if kind.is_file() => waiting.push(entry.path()),
            Ok(_) => {}
            Err(_) => complete = false,
        }
    }
    waiting.sort();
    let number = |file: &PathBuf| {
        let name = file.file_name()?.to_str()?.strip_prefix(".origins-")?;
        name.split('-').next()?.parse::<u128>().ok()
    };
    let last = waiting.iter().filter_map(number).max().unwrap_or(0);
    let mut text = String::new();
    let mut add = |lines: &str| {
        text.push_str(lines);
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
    };
    let whole = match fs::read_to_string(trash.join(ORIGINS)) {
        Ok(lines) => {
            add(&lines);
            true
        }
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    listed();
    // One that can't be read stays, and may be readable next time.
    let mut gone = false;
    waiting.retain(|file| match fs::read_to_string(file) {
        Ok(lines) => {
            add(&lines);
            true
        }
        Err(e) => {
            gone |= e.kind() == std::io::ErrorKind::NotFound;
            complete = false; // what it says isn't known
            false
        }
    });
    (!gone).then_some(Origins {
        text,
        waiting,
        last,
        whole,
        complete,
    })
}

/// Replace the record with `text`, which has the lines of `waiting` in it. The caller holds the
/// lock. They go oldest first, and if one can't, those after it stay too: read again on its own, it
/// would seem to be the newest.
fn write_origins(
    trash: &Path,
    text: &str,
    waiting: &[PathBuf],
    clear: &dyn Fn(&Path) -> std::io::Result<()>,
) {
    if crate::atomic::write_text(&trash.join(ORIGINS), text).is_ok() {
        for file in waiting {
            match clear(file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => break,
                _ => {}
            }
        }
    }
}

/// The Trash's record of where each thing in it came from.
const ORIGINS: &str = ".origins";

/// Where something in the Trash was before it was deleted, if the Trash
/// remembers (things deleted before 0.7.3 have no record).
fn is_safe_rel_path(path: &Path) -> bool {
    let mut has_part = false;
    for c in path.components() {
        match c {
            std::path::Component::Normal(_) => has_part = true,
            _ => return false,
        }
    }
    has_part
}

pub(crate) fn reject_linked_ancestors(root: &Path, dir: &Path, label: &str) -> Result<()> {
    check_ancestors(root, dir, label, false)
}

fn check_ancestors(root: &Path, dir: &Path, label: &str, allow_non_dir: bool) -> Result<()> {
    let rel = dir
        .strip_prefix(root)
        .with_context(|| format!("that {label} path isn't inside the project"))?;
    if !rel.as_os_str().is_empty() && !is_safe_rel_path(rel) {
        anyhow::bail!("that {label} path isn't inside the project");
    }
    let mut cur = root.to_path_buf();
    for part in rel.components() {
        cur.push(part);
        match fs::symlink_metadata(&cur) {
            Ok(meta) if meta.file_type().is_symlink() => {
                anyhow::bail!("won't restore through linked folder {}", cur.display());
            }
            Ok(meta) if !meta.is_dir() => {
                if allow_non_dir {
                    break;
                }
                anyhow::bail!("{} is not a folder", cur.display());
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(e).with_context(|| format!("checking {}", cur.display())),
        }
    }
    Ok(())
}

fn trashed_from_checked(root: &Path, trashed: &Path) -> Result<Option<PathBuf>> {
    let Ok(inside) = trashed.strip_prefix(trash_dir(root)) else {
        return Ok(None);
    };
    let mut parts = inside.components();
    let Some(first) = parts.next() else {
        return Ok(None);
    };
    let name = first.as_os_str().to_string_lossy().to_string();
    let rest = parts.as_path();
    if !rest.as_os_str().is_empty() && !is_safe_rel_path(rest) {
        anyhow::bail!("that trash path isn't inside the project");
    }
    let origins = read_origins(&trash_dir(root));
    let Some((_, from)) = origins
        .text
        .lines()
        .rev()
        .find_map(|l| l.split_once('\t').filter(|(went, _)| *went == name))
    else {
        anyhow::ensure!(
            origins.complete && origins.whole,
            "the Trash can't be read just now, so where {name} came from isn't known"
        );
        return Ok(None);
    };
    let from_path = Path::new(from);
    if !is_safe_rel_path(from_path) {
        anyhow::bail!("the trash record for {name} points outside the project");
    }
    let was = root.join(from_path);
    // (Joining an empty path would add a trailing slash.)
    Ok(Some(if rest.as_os_str().is_empty() {
        was
    } else {
        was.join(rest)
    }))
}

pub fn trashed_from(root: &Path, trashed: &Path) -> Option<PathBuf> {
    trashed_from_checked(root, trashed).ok().flatten()
}

/// Take something out of the Trash and put it back where it was: in its old
/// folder (made again if it's gone), under its old name, or numbered if that
/// name has been taken since. With no record of where it was, it goes to the
/// end of the manuscript. Returns where it went.
pub fn restore(root: &Path, trashed: &Path) -> Result<PathBuf> {
    restore_with_note(root, trashed).map(|(to, _)| to)
}

fn notebook_section(rel: &Path) -> Option<Area> {
    Area::ALL
        .into_iter()
        .filter(|area| area.is_notebook())
        .find(|area| rel.starts_with(area.path(Path::new(""))))
}

/// [`restore`], plus a word for the writer when it couldn't go exactly where
/// it was: a scene taken out of a deleted chapter whose folder is gone goes to
/// the top of the manuscript (or notes) instead, and the note says so.
pub fn restore_with_note(root: &Path, trashed: &Path) -> Result<(PathBuf, Option<String>)> {
    restore_with_moves(root, trashed).map(|done| (done.path, done.note))
}

/// Restore with the complete batch, if neighbours had to move to make room.
pub struct Restored {
    pub path: PathBuf,
    pub moves: Vec<(PathBuf, PathBuf)>,
    pub note: Option<String>,
}

pub fn restore_with_moves(root: &Path, trashed: &Path) -> Result<Restored> {
    // The Trash can be all that's left of a project, and then it's there.
    let in_trash = trashed.starts_with(trash_dir(root)) && trashed.symlink_metadata().is_ok();
    if !in_trash && !is_here(root) {
        bail!(AWAY);
    }
    let top = trashed.parent() == Some(trash_dir(root).as_path());
    let name = trashed
        .file_name()
        .context("there is nothing there to restore")?
        .to_string_lossy()
        .to_string();
    // "1727380000-01-Scene-One.md" and "1727380000-2-01-Scene-One.md" were
    // both "01-Scene-One.md": a time stamp, then a count if two went in the
    // same second.
    // Only things at the top of the Trash wear a stamp; what's inside a
    // deleted folder keeps its own name.
    let original_name = if top {
        crate::titles::without_stamp(&name)
    } else {
        name.as_str()
    };
    if let Some(source_parent) = trashed.parent() {
        reject_linked_ancestors(root, source_parent, "trash")?;
    }
    // From here to the end: a restore from backup can put the same item back meanwhile, and its
    // record must not go with this one's. Two at once could also choose the same free name.
    let turn = outline_lock(root)?;
    let lock = TrashLock::take(&trash_dir(root));
    anyhow::ensure!(
        lock.may_rewrite(),
        "something else is using the Trash · try again in a moment"
    );
    let was = trashed_from_checked(root, trashed)?;
    let before = was.as_deref().map(|was| gone_before(root, trashed, was));
    let mut wanted = was
        .clone()
        .unwrap_or_else(|| root.join("manuscript").join(original_name));
    let wanted_parent = wanted.parent().context("nowhere to put it back")?;
    check_ancestors(root, wanted_parent, "restore", !top)?;
    let mut note = None;
    // From inside a deleted folder whose old home is gone: rather than
    // building a folder nobody asked for, the top of its section, in view.
    if !top && wanted.parent().is_some_and(|p| !p.is_dir()) {
        let section = wanted
            .strip_prefix(root)
            .ok()
            .and_then(|rel| {
                if let Some(area) = notebook_section(rel) {
                    return Some(area.path(root));
                }
                let name = rel.components().next()?.as_os_str();
                let dir = root.join(name);
                (dir.is_dir() && !name.as_encoded_bytes().starts_with(b".")).then_some(dir)
            })
            .unwrap_or_else(|| Area::Manuscript.path(root));
        wanted = section.join(original_name);
        let section = section.file_name().unwrap_or_default().to_string_lossy();
        note = Some(format!(
            "its old folder is gone, so it's at the top of {section} now"
        ));
    }
    let dir = wanted
        .parent()
        .context("nowhere to put it back")?
        .to_path_buf();
    reject_linked_ancestors(root, &dir, "restore")?;
    fs::create_dir_all(&dir).with_context(|| format!("making {} again", dir.display()))?;
    let mut target = wanted.clone();
    let mut n = 2;
    let taken = |target: &Path| {
        let name = target.file_name().unwrap_or_default().to_string_lossy();
        target.symlink_metadata().is_ok() || crate::names::clash(&dir, &name, None).is_some()
    };
    while taken(&target) {
        let stem = wanted
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let ext = wanted
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        target = dir.join(format!("{stem}-{n}{ext}"));
        n += 1;
    }
    // From before the move: once the name is free, another window can trash something under it, and
    // that has a line of its own.
    let ours: Vec<String> = read_origins(&trash_dir(root))
        .text
        .lines()
        .filter(|l| l.split_once('\t').is_some_and(|(went, _)| went == name))
        .map(str::to_string)
        .collect();
    let renames = match crate::moving::restore_number(&dir, trashed, &wanted, &target)? {
        Some(renames) => renames,
        None => vec![(trashed.to_path_buf(), target)],
    };
    let target = renames[0].1.clone();
    let warning = if renames.len() == 1 {
        crate::review_notes::tracked_rename(trashed, &target)
    } else {
        apply_moves_checked(root, &renames, &turn)
    }
    .with_context(|| format!("moving {} out of the trash", trashed.display()))?;
    rewrite_links(root, &renames[1..]);
    if let Some(warning) = warning {
        note = Some(note.map_or_else(|| warning.clone(), |note| format!("{note}. {warning}")));
    }
    // The record belongs to what was deleted; a scene out of a deleted
    // chapter leaves the chapter's record for the rest of it.
    if top {
        // A record left behind is for a name that is gone, and does no harm.
        let trash = trash_dir(root);
        let Origins {
            text,
            waiting,
            whole,
            complete,
            ..
        } = read_origins(&trash);
        if lock.may_rewrite() && whole && complete && !text.is_empty() {
            write_origins(&trash, &without_lines(&text, ours), &waiting, &|file| {
                fs::remove_file(file)
            });
        }
    }
    drop(lock);
    let back = was.zip(before).map(|(was, names)| CameBack {
        was,
        now: target.clone(),
        names,
    });
    let origins = follow_origins(root, &renames[1..], back.as_ref());
    let note = match (note, origins) {
        (Some(a), Some(b)) => Some(format!("{a} {b}")),
        (a, b) => a.or(b),
    };
    Ok(Restored {
        path: target,
        moves: renames,
        note,
    })
}

/// The names in the Trash of what went out of the folder at `was` before it
/// went itself, as `trashed` or inside of it. What went out of an older folder
/// there isn't this one's.
fn gone_before(root: &Path, trashed: &Path, was: &Path) -> std::collections::HashSet<String> {
    let trash = trash_dir(root);
    let went = trashed.strip_prefix(&trash).ok();
    let went = went.and_then(|inside| inside.components().next());
    let went = went.map(|name| name.as_os_str().to_string_lossy());
    let Some(went) = went.filter(|_| trashed.is_dir()) else {
        return Default::default();
    };
    // The last line about a name is the one that holds.
    let mut seen = std::collections::HashSet::new();
    let text = read_origins(&trash).text;
    let lines = text.lines().rev().filter_map(|line| line.split_once('\t'));
    lines
        .filter(|(name, _)| seen.insert(name.to_string()))
        .skip_while(|(name, _)| *name != went)
        .skip(1)
        .take_while(|(name, from)| {
            !was.starts_with(root.join(from)) || trash.join(name).symlink_metadata().is_err()
        })
        .filter(|(_, from)| is_safe_rel_path(Path::new(from)) && root.join(from).starts_with(was))
        .map(|(name, _)| name.to_string())
        .collect()
}

/// `text` without `gone`, each of which goes once.
fn without_lines(text: &str, mut gone: Vec<String>) -> String {
    text.lines()
        .filter(|line| {
            let at = gone.iter().position(|g| g == line);
            at.map(|at| gone.swap_remove(at)).is_none()
        })
        .map(|line| format!("{line}\n"))
        .collect()
}

/// Remove the restore record only when the Trash contains nothing else.
pub fn finish_emptying_trash(trash: &Path) -> Result<bool> {
    let lock = TrashLock::take(trash);
    if !lock.may_rewrite() {
        return Ok(false); // a restore is putting scenes in it right now
    }
    // Nothing is left for any of these lines to be about, readable or not.
    let mut waiting = Vec::new();
    for entry in fs::read_dir(trash)? {
        let entry = entry?;
        let name = entry.file_name();
        if name.to_string_lossy().starts_with(".origins-") && entry.file_type()?.is_file() {
            waiting.push(entry.path());
        } else if name != ORIGINS {
            return Ok(false);
        }
    }
    for file in waiting {
        fs::remove_file(file)?;
    }
    match fs::remove_file(trash.join(ORIGINS)) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    Ok(true)
}

/// What tells a file or folder, with everything in it, from what is at the same path later. `None`
/// if it's gone, or if all of it can't be seen.
pub fn identity(path: &Path) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    let mut paths = vec![path.to_path_buf()];
    while let Some(path) = paths.pop() {
        (&path, own_identity(&path)?).hash(&mut hasher);
        if path.symlink_metadata().ok()?.is_dir() {
            let mut inside = fs::read_dir(&path)
                .ok()?
                .map(|e| e.map(|e| e.path()))
                .collect::<std::io::Result<Vec<_>>>()
                .ok()?;
            inside.sort();
            paths.append(&mut inside);
        }
    }
    Some(hasher.finish())
}

fn own_identity(path: &Path) -> Option<[i64; 4]> {
    let info = fs::symlink_metadata(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let id = |n: u64| i64::from_ne_bytes(n.to_ne_bytes());
        Some([
            id(info.dev()),
            id(info.ino()),
            info.ctime(),
            info.ctime_nsec(),
        ])
    }
    #[cfg(not(unix))]
    {
        let made = info.created().ok()?;
        let since = made.duration_since(std::time::UNIX_EPOCH).ok()?;
        let part = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
        let changed = info.modified().ok()?;
        let changed = changed.duration_since(std::time::UNIX_EPOCH).ok()?;
        Some([
            part(info.len()),
            part(u64::try_from(changed.as_nanos()).unwrap_or(u64::MAX)),
            part(since.as_secs()),
            since.subsec_nanos().into(),
        ])
    }
}

/// Put a scene or note that isn't in the project any more back into it, as a
/// new file that says `text`: in its old folder, or the nearest one above it
/// that's still there (remaking the section for a note if needed). It keeps
/// its old name, numbered if that name has been
/// taken since. Never over a file. `rel` is where it was, from the project's
/// folder. Returns where it went.
pub fn bring_back(root: &Path, rel: &Path, text: &str) -> Result<PathBuf> {
    if !is_here(root) {
        bail!(AWAY);
    }
    anyhow::ensure!(is_safe_rel_path(rel), "it wasn't inside the project");
    // Never through a link: the folder it leads to isn't the project's.
    let dir = rel
        .ancestors()
        .skip(1)
        .filter(|d| !d.as_os_str().is_empty())
        .map(|d| root.join(d))
        .find(|d| d.is_dir() && reject_linked_ancestors(root, d, "restore").is_ok())
        .unwrap_or_else(|| notebook_section(rel).unwrap_or(Area::Manuscript).path(root));
    reject_linked_ancestors(root, &dir, "restore")?;
    fs::create_dir_all(&dir).with_context(|| format!("making {} again", dir.display()))?;
    let stem = rel
        .file_stem()
        .context("it has no name to go by")?
        .to_string_lossy();
    for n in 1..1000 {
        let file = match n {
            1 => format!("{stem}.md"),
            n => {
                let tail = format!("-{n}.md");
                let short = crate::names::cut(&stem, 255 - tail.len());
                crate::names::fit(&dir, "", &short, &tail)
            }
        };
        let path = dir.join(&file);
        if path.symlink_metadata().is_ok() || crate::names::clash(&dir, &file, None).is_some() {
            continue;
        }
        // Somebody else's file may turn up under the name at this very
        // moment; then it's the next name's turn.
        if matches!(sync::save_guarded(&path, text, None)?, SaveOutcome::Written) {
            return Ok(path);
        }
    }
    bail!("there are too many files called {stem} already")
}

/// Remove something for good. Only ever reached for what is already in the
/// trash — everywhere else, deleting moves things there instead.
pub fn destroy(path: &Path) -> Result<()> {
    if path.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
    .with_context(|| format!("deleting {}", path.display()))
}

/// A scene that moves or is renamed takes its conflict copies with it,
/// renamed to follow ("01-Scene-One (Ada's conflicted copy).md" becomes
/// "02-Scene-One (Ada's conflicted copy).md"), so a copy is never left
/// behind under a number that now belongs to something else.
pub(crate) fn with_copies(renames: &[(PathBuf, PathBuf)]) -> Vec<(PathBuf, PathBuf)> {
    let mut copies: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (from, to) in renames {
        if !from.is_file() {
            continue;
        }
        let (Some(dir), Some(stem)) = (to.parent(), to.file_stem()) else {
            continue;
        };
        let stem = stem.to_string_lossy();
        for (copy, c) in sync::copies_of(from) {
            if !renames.iter().chain(&copies).any(|(f, _)| *f == copy) {
                let to = dir.join(c.name_beside(&copy, &stem));
                copies.push((copy, to));
            }
        }
    }
    // Never onto something that's there and stays: a copy left where it was is
    // still a copy, but a rename onto a file replaces it. Looked at once all of
    // them are known, as two scenes that swap places swap their copies too.
    let stays = |at: &Path, copies: &[(PathBuf, PathBuf)]| {
        at.exists() && !renames.iter().chain(copies).any(|(f, _)| f == at)
    };
    while let Some(i) = copies.iter().position(|(_, to)| stays(to, &copies)) {
        copies.remove(i);
    }
    let mut out = renames.to_vec();
    out.append(&mut copies);
    out
}

/// Track TOML multiline string delimiters (`"""` or `'''`) across lines,
/// ignoring comment text and respecting escapes inside basic strings.
fn next_multiline_delim(line: &str, current: Option<&'static str>) -> Option<&'static str> {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut delim = current;
    let mut in_basic = false;
    let mut in_literal = false;
    while i < bytes.len() {
        if let Some(d) = delim {
            if d == "\"\"\"" && bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i..].starts_with(d.as_bytes()) {
                delim = None;
                i += 3;
                continue;
            }
            i += 1;
            continue;
        }
        if in_basic {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                in_basic = false;
            }
            i += 1;
            continue;
        }
        if in_literal {
            if bytes[i] == b'\'' {
                in_literal = false;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'#' {
            break;
        }
        if bytes[i..].starts_with(b"\"\"\"") {
            delim = Some("\"\"\"");
            i += 3;
        } else if bytes[i..].starts_with(b"'''") {
            delim = Some("'''");
            i += 3;
        } else if bytes[i] == b'"' {
            in_basic = true;
            i += 1;
        } else if bytes[i] == b'\'' {
            in_literal = true;
            i += 1;
        } else {
            i += 1;
        }
    }
    delim
}

/// Scan a TOML RHS starting at `rhs` across `lines[start..]` to find the
/// inclusive end line index of a single-line or multiline `[...]` array.
/// Returns `None` for unsupported layouts (triple-quoted strings, unbalanced
/// brackets, or non-comment tokens after the closing `]`).
fn sections_assignment_end(lines: &[&str], start: usize, rhs: &str) -> Option<usize> {
    let trimmed = rhs.trim_start();
    if !trimmed.starts_with('[') {
        // Not an array literal — refuse rewriting unexpected layouts.
        return None;
    }
    let mut depth: usize = 0;
    let mut in_basic = false;
    let mut in_literal = false;
    let mut escape = false;
    for (offset, line) in lines[start..].iter().enumerate() {
        let slice = if offset == 0 { trimmed } else { *line };
        let mut closed = false;
        let bytes = slice.as_bytes();
        for (idx, ch) in slice.char_indices() {
            if closed {
                if ch == '#' {
                    break;
                }
                if !ch.is_whitespace() {
                    return None;
                }
                continue;
            }
            if in_basic {
                if escape {
                    escape = false;
                } else if ch == '\\' {
                    escape = true;
                } else if ch == '"' {
                    in_basic = false;
                }
                continue;
            }
            if in_literal {
                if ch == '\'' {
                    in_literal = false;
                }
                continue;
            }
            match ch {
                '#' => break,
                '"' => {
                    if bytes.get(idx..idx + 3) == Some(b"\"\"\"") {
                        return None;
                    }
                    in_basic = true;
                }
                '\'' => {
                    if bytes.get(idx..idx + 3) == Some(b"'''") {
                        return None;
                    }
                    in_literal = true;
                }
                '[' => depth += 1,
                ']' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        closed = true;
                    }
                }
                _ => {}
            }
        }
        if in_basic || in_literal {
            return None;
        }
        if closed {
            return Some(start + offset);
        }
    }
    None
}

/// Save the order of the tree's sections in novel.toml, as one
/// `sections = [...]` line; every other line of the file stays as it was.
pub fn save_section_order(root: &Path, order: &[Area]) -> Result<()> {
    let path = project_files::path(root, FileKind::Settings);
    let fname = path.file_name().unwrap_or_default().to_string_lossy();
    // Only a file that isn't there at all starts empty. One that can't be read
    // (online-only and offline, say) is refused: rewriting it from nothing
    // would leave the book with one line where its title and targets were.
    let old = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => {
            return Err(anyhow::Error::new(e).context(format!(
                "{fname} can't be read right now, so the section order wasn't saved"
            )));
        }
    };
    let old_table: toml::Table = if old.trim().is_empty() {
        toml::Table::new()
    } else {
        toml::from_str(&old).with_context(|| {
            format!("{fname} couldn't be understood, so the section order wasn't saved")
        })?
    };
    let wanted_keys: Vec<String> = order
        .iter()
        .filter(|&&a| a != Area::Trash)
        .map(|a| a.key().to_string())
        .collect();
    let line = format!(
        "sections = [{}]",
        wanted_keys
            .iter()
            .map(|k| format!("\"{k}\""))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let lines: Vec<&str> = old.lines().collect();
    let mut out = String::new();
    let mut done = false;
    let mut in_table = false;
    let mut multiline_delim: Option<&'static str> = None;
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        let trimmed = l.trim_start();
        let started_in_multiline = multiline_delim.is_some();
        if !started_in_multiline && !in_table && trimmed.starts_with('[') {
            if !done {
                out.push_str(&line);
                out.push_str("\n\n");
                done = true;
            }
            in_table = true;
        }
        if !started_in_multiline
            && !in_table
            && let Some((key, rhs)) = l.split_once('=')
            && key.trim() == "sections"
        {
            if done {
                anyhow::bail!(
                    "{fname} has more than one sections entry, so the section order wasn't saved"
                );
            }
            let Some(end) = sections_assignment_end(&lines, i, rhs) else {
                anyhow::bail!("{fname} uses a sections layout WrOS won't rewrite automatically");
            };
            out.push_str(&line);
            out.push('\n');
            done = true;
            i = end + 1;
            continue;
        }
        multiline_delim = next_multiline_delim(l, multiline_delim);
        out.push_str(l);
        out.push('\n');
        i += 1;
    }
    if !done {
        if !out.is_empty() && !out.ends_with("\n\n") {
            out.push('\n');
        }
        out.push_str(&line);
        out.push('\n');
    }
    let mut new_table: toml::Table = toml::from_str(&out).with_context(|| {
        format!("updated {fname} would not be valid TOML, so the section order wasn't saved")
    })?;
    let expected_val =
        toml::Value::Array(wanted_keys.into_iter().map(toml::Value::String).collect());
    if new_table.get("sections") != Some(&expected_val) {
        anyhow::bail!("updated {fname} did not match the intended section order");
    }
    let mut old_without = old_table;
    old_without.remove("sections");
    new_table.remove("sections");
    if !toml_tables_equal_with_nan(&old_without, &new_table) {
        anyhow::bail!("updating section order would alter unrelated settings in {fname}");
    }
    crate::novel_toml::save_read_settings(&path, &old, &out)
}

pub(crate) fn toml_tables_equal_with_nan(a: &toml::Table, b: &toml::Table) -> bool {
    a.len() == b.len()
        && a.iter()
            .all(|(k, v)| b.get(k).is_some_and(|ov| toml_values_equal_with_nan(v, ov)))
}

fn toml_values_equal_with_nan(a: &toml::Value, b: &toml::Value) -> bool {
    match (a, b) {
        (toml::Value::Float(x), toml::Value::Float(y)) => (x.is_nan() && y.is_nan()) || x == y,
        (toml::Value::Array(xs), toml::Value::Array(ys)) => {
            xs.len() == ys.len()
                && xs
                    .iter()
                    .zip(ys)
                    .all(|(x, y)| toml_values_equal_with_nan(x, y))
        }
        (toml::Value::Table(ta), toml::Value::Table(tb)) => toml_tables_equal_with_nan(ta, tb),
        _ => a == b,
    }
}

// ── settling a conflict copy ────────────────────────────────────────

/// What to do with a conflict copy once both versions have been read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settle {
    /// The copy's version becomes the scene; the scene's words go to its
    /// history first, and the copy to the trash.
    TakeCopy,
    /// The scene stays as it is; the copy goes to the trash.
    KeepOriginal,
    /// Both stay: the copy becomes a scene of its own, right after the
    /// original, titled as the copy it was.
    KeepBoth,
}

/// What settling did on disk, in the order it did it, so it can be taken
/// back: files moved (the trash counts), and files whose text changed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settled {
    pub warning: Option<String>,
    pub moves: Vec<(PathBuf, PathBuf)>,
    /// (file, text before, text after) — at the file's path after the moves.
    pub texts: Vec<(PathBuf, String, String)>,
    /// Whether `[[links]]` followed the moves.
    pub links: bool,
    /// Where the copy is now, if it's still in the book (`KeepBoth`).
    pub kept: Option<PathBuf>,
}

/// Settle the conflict copy at `copy`. `seen` is what the original looked
/// like when the writer read it; taking the copy only goes ahead while the
/// original still looks that way, so a third version arriving meanwhile is
/// never overwritten. Nothing is ever deleted: what's let go goes to the
/// trash, and the original's text to its history.
pub fn settle(root: &Path, copy: &Path, how: Settle, seen: Option<Fingerprint>) -> Result<Settled> {
    // Callers without a comparison can take the scene as it is now.
    // In settle_compared, None means the writer saw no scene.
    let seen = seen.or_else(|| {
        sync::copy_of_path(copy)
            .and_then(|of| Fingerprint::read(&copy.with_file_name(format!("{}.md", of.original))))
    });
    settle_compared(root, copy, how, seen, Fingerprint::read(copy))
}

fn check_compared(path: &Path, seen: Option<Fingerprint>) -> Result<()> {
    let now = match atomic::read_ordinary(path) {
        Ok(bytes) => Some(Fingerprint::of_bytes(&bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e).with_context(|| format!("checking {}", path.display())),
    };
    anyhow::ensure!(
        now == seen,
        "{} changed. Compare them again",
        path.display()
    );
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// Another program writes right after the two were found unchanged.
    static AFTER_COMPARED: std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
}

pub fn settle_compared(
    root: &Path,
    copy: &Path,
    how: Settle,
    seen: Option<Fingerprint>,
    copy_seen: Option<Fingerprint>,
) -> Result<Settled> {
    let turn = (how == Settle::KeepBoth)
        .then(|| outline_lock(root))
        .transpose()?;
    let of = sync::copy_of_path(copy)
        .context("it's a scene of its own now, not a version of another one")?;
    let dir = copy.parent().context("it has no folder")?;
    let original = dir.join(format!("{}.md", of.original));
    anyhow::ensure!(
        how != Settle::KeepBoth || original != Area::Format.path(root),
        "a project has one format page. Keep one of the two, and the other goes to the Trash or its history"
    );
    let check_both = || {
        check_compared(&original, seen)?;
        check_compared(copy, copy_seen)
    };
    check_both()?;
    #[cfg(test)]
    if let Some(other) = AFTER_COMPARED.take() {
        other(copy);
    }
    let mut out = Settled::default();
    match how {
        Settle::KeepOriginal => {
            let (to, warning) = trash_checked_with_note(root, copy, check_both)?;
            out.moves.push((copy.to_path_buf(), to));
            out.warning = warning;
        }
        // The scene is gone: the copy takes its place, and its name.
        Settle::TakeCopy if seen.is_none() => {
            let _turn = crate::recovery::take_turn(root)?;
            // Waiting for the turn took time.
            check_both()?;
            let renames = [(copy.to_path_buf(), original.clone())];
            let moved = crate::history::while_moving(&renames, || {
                Ok(crate::atomic::publish_new(copy, &original)?)
            });
            moved.with_context(|| {
                if original.symlink_metadata().is_ok() {
                    "The scene is back. Compare the two again.".to_string()
                } else {
                    format!("putting it in the place of {}", original.display())
                }
            })?;
            out.moves.push((copy.to_path_buf(), original.clone()));
        }
        Settle::TakeCopy => {
            let theirs =
                fs::read_to_string(copy).with_context(|| format!("reading {}", copy.display()))?;
            anyhow::ensure!(
                Some(Fingerprint::of(&theirs)) == copy_seen,
                "the copy changed. Compare it again"
            );
            let ours = fs::read_to_string(&original)
                .with_context(|| format!("reading {}", original.display()))?;
            anyhow::ensure!(
                Some(Fingerprint::of(&ours)) == seen,
                "the scene changed. Compare it again"
            );
            crate::history::snapshot(root, &original, &ours, None)?;
            match sync::save_guarded(&original, &theirs, seen)? {
                SaveOutcome::Written => {}
                SaveOutcome::Conflict { .. } => anyhow::bail!(
                    "{} changed on disk just now. Compare them again",
                    display_title(&original, None)
                ),
            }
            out.texts.push((original.clone(), ours, theirs));
            match trash_checked_with_note(root, copy, || check_compared(copy, copy_seen)) {
                Ok((to, warning)) => {
                    out.moves.push((copy.to_path_buf(), to));
                    if let Some(warning) = warning {
                        out.warning = Some(format!("The copy is in the Trash. {warning}"));
                    }
                }
                Err(e) => {
                    out.warning = Some(format!(
                        "Scene replaced. Its earlier text is in history. The conflict copy remains beside it. Undo restores the scene. Trash: {e}"
                    ))
                }
            }
        }
        Settle::KeepBoth => {
            let turn = turn.as_ref().context("the outline is not ready")?;
            let label = format!("{} copy", of.source.name());
            let stem = crate::names::stem(&label);
            // A very long name has to leave room for what's added.
            let short = |name: &str| crate::names::cut(name, 200);
            // Only our own link rewrite may advance the compared version.
            let mut copy_seen = copy_seen;
            let mut follow = |to: &Path, moves: &[(PathBuf, PathBuf)]| {
                let updates = follow_links(root, moves, &LinkNames::new(), &[], &mut Vec::new());
                for update in &updates {
                    if update.file == to
                        && update.before.as_deref().map(Fingerprint::of) == copy_seen
                        && update.before.is_some()
                    {
                        copy_seen = Some(update.after);
                    }
                }
                updates.iter().filter(|u| u.before.is_some()).count()
            };
            let (renames, to) = match split_number(&original) {
                // Right after the original. Whatever has that number already
                // moves along.
                Some((_, _, rest)) => {
                    let rest = rest.strip_suffix(".md").unwrap_or(&rest);
                    let name = format!("{}-{stem}.md", short(rest));
                    let moved = moving::place_after(root, copy, &original, name, turn, follow)?;
                    if !moved.warnings.is_empty() {
                        out.warning = Some(moved.warnings.join(" "));
                    }
                    (moved.renames, moved.target)
                }
                None => {
                    let to = dir.join(format!("{}-{stem}.md", short(&of.original)));
                    let renames = with_copies(&[(copy.to_path_buf(), to.clone())]);
                    out.warning = apply_moves_in_turn(root, &renames, false, turn)?;
                    follow(&to, &renames);
                    (renames, to)
                }
            };
            out.links = true;
            out.moves = renames;
            // Titled as what it is, so the tree tells the two apart.
            if let Ok(before) = fs::read_to_string(&to) {
                let title = front_title(&before).unwrap_or_else(|| display_title(&original, None));
                if let Some(after) = front::retitled(&before, &format!("{title} — {label}"))
                    && copy_seen == Some(Fingerprint::of(&before))
                {
                    match sync::save_guarded(&to, &after, copy_seen) {
                        Ok(SaveOutcome::Written) => out.texts.push((to.clone(), before, after)),
                        _ => {
                            let warning = out.warning.get_or_insert_default();
                            if !warning.is_empty() {
                                warning.push(' ');
                            }
                            warning.push_str("The copy was moved. Its title was left alone.");
                        }
                    }
                }
            }
            out.kept = Some(to);
        }
    }
    Ok(out)
}

/// The `title:` in a file's frontmatter, if it has one.
pub(crate) fn front_title(raw: &str) -> Option<String> {
    let (front, _) = split_frontmatter(raw);
    front.as_deref().and_then(|f| front_get(f, "title"))
}

/// Carry out moves that were done once before, or take them back (pass them
/// reversed). Refuses before touching anything if a source has gone or a
/// destination is taken. `links` rewrites `[[links]]` to follow, as a move or
/// rename did the first time; a trip to or from the trash leaves them alone.
pub fn apply_moves(
    root: &Path,
    renames: &[(PathBuf, PathBuf)],
    links: bool,
) -> Result<Option<String>> {
    if renames.is_empty() {
        return Ok(None);
    }
    let turn = outline_lock(root)?;
    apply_moves_in_turn(root, renames, links, &turn)
}

pub(crate) fn apply_moves_in_turn(
    root: &Path,
    renames: &[(PathBuf, PathBuf)],
    links: bool,
    turn: &OutlineTurn,
) -> Result<Option<String>> {
    let warning = apply_moves_checked(root, renames, turn)?;
    let trash = trash_dir(root);
    for (from, to) in renames {
        if !from.starts_with(&trash) && to.parent() == Some(trash.as_path()) {
            note_trash_origin(root, to, from);
        }
    }
    let origins = follow_trash_origins(root, renames);
    if links {
        let visible: Vec<_> = renames
            .iter()
            .filter(|(from, to)| !from.starts_with(&trash) && !to.starts_with(&trash))
            .cloned()
            .collect();
        rewrite_links(root, &visible);
    }
    Ok(match (warning, origins) {
        (Some(a), Some(b)) => Some(format!("{a} {b}")),
        (a, b) => a.or(b),
    })
}

fn apply_moves_checked(
    root: &Path,
    renames: &[(PathBuf, PathBuf)],
    turn: &OutlineTurn,
) -> Result<Option<String>> {
    for (from, to) in renames {
        for path in [from, to] {
            let parent = path.parent().context("the outline item has no folder")?;
            reject_linked_ancestors(root, parent, "outline")?;
        }
        if !from.exists() {
            anyhow::bail!(
                "{} isn't there any more",
                from.file_name().unwrap_or_default().to_string_lossy()
            );
        }
        #[cfg(unix)]
        if from.parent() != to.parent()
            && from.symlink_metadata()?.is_symlink()
            && let link = fs::read_link(from)?
            && link.is_relative()
        {
            let target = from.canonicalize()?;
            let parent = to.parent().context("the outline item has no folder")?;
            if parent.join(link).canonicalize().ok().as_ref() != Some(&target) {
                bail!(
                    "Moving this link would change where it points. The scene is still in its old folder."
                );
            }
        }
        let moves = |(f, _): &(PathBuf, PathBuf)| f == to || crate::names::same_file(f, to);
        if to.exists() && !renames.iter().any(moves) {
            anyhow::bail!(
                "{} is already taken",
                to.file_name().unwrap_or_default().to_string_lossy()
            );
        }
        // A neighbour that differs only in capitals or accents, and isn't
        // itself moving out of the way, is the same file to most clients.
        if let (Some(dir), Some(name)) = (to.parent(), to.file_name())
            && let Some(other) = crate::names::clash(dir, &name.to_string_lossy(), Some(from))
            && !renames
                .iter()
                .any(|(f, _)| *f == other || crate::names::same_file(f, &other))
        {
            anyhow::bail!("{}", clash_message(&name.to_string_lossy(), &other));
        }
    }
    rename_in_turn(renames, turn)
}

/// What a thing is called while a move is under way. The original name rides
/// along, so a move cut short (a crash, a power cut) can be put back by
/// [`restore_stranded`] under the name it had.
pub(crate) const MOVING: &str = ".grimoire-moving-";

/// Hold the book's outline: one window changes it at a time. `None` on a drive
/// that has no locks, as some network drives don't; the change goes ahead.
pub(crate) struct OutlineTurn(Option<fs::File>);

pub(crate) fn outline_lock(root: &Path) -> Result<OutlineTurn> {
    // A project whose only scene is in the trash has nothing but hidden folders in it, and the
    // scene can still come back.
    let own = root.join(".grimoire");
    reject_linked_ancestors(root, &own, "outline")?;
    let own = if own.is_dir() {
        own
    } else {
        own_dir(root, "")?
    };
    let path = own.join("outline.lock");
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        // In a shared folder it can be someone else's. Reading is enough.
        .or_else(|_| fs::File::open(&path))?;
    // A move takes a moment. It's worth waiting for one.
    for _ in 0..10 {
        let held = file.try_lock();
        #[cfg(test)]
        let held = if atomic::drive::cant().lock {
            Err(fs::TryLockError::Error(atomic::drive::no()))
        } else {
            held
        };
        match held {
            Ok(()) => return Ok(OutlineTurn(Some(file))),
            Err(fs::TryLockError::Error(_)) => return Ok(OutlineTurn(None)),
            Err(fs::TryLockError::WouldBlock) => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
    bail!("another window is rearranging this project right now")
}

/// Rename in two passes through temporary names, so a swap (or a shift along)
/// never collides with itself. All or nothing: if any rename fails, the ones
/// already made are undone, so nothing is left hidden under a temporary name.
#[cfg(test)]
fn rename_all(renames: &[(PathBuf, PathBuf)]) -> Result<()> {
    let Some(parent) = renames.first().and_then(|(from, _)| from.parent()) else {
        return Ok(());
    };
    let turn = outline_lock(&book_root(parent).unwrap_or_else(|| parent.to_owned()))?;
    rename_in_turn(renames, &turn).map(|_| ())
}

pub(crate) fn rename_in_turn(
    renames: &[(PathBuf, PathBuf)],
    _turn: &OutlineTurn,
) -> Result<Option<String>> {
    let renames = &with_copies(renames);
    let mut seen_from = std::collections::HashSet::new();
    let mut seen_to = std::collections::HashSet::new();
    for (from, to) in renames {
        if !seen_from.insert(from.as_path()) {
            anyhow::bail!("{} is being moved more than once", from.display());
        }
        if !seen_to.insert(to.as_path()) {
            anyhow::bail!("two items would move to {}", to.display());
        }
    }
    let note_move = crate::recovery::while_moving(renames, || {
        crate::review_notes::MoveGuard::moving(renames, || rename_files(renames))
    })?;
    Ok(crate::review_notes::MoveGuard::warning(note_move))
}

/// The two passes of [`rename_in_turn`]. Nothing lands on a file that's in the way.
fn rename_files(renames: &[(PathBuf, PathBuf)]) -> Result<()> {
    let pid = std::process::id();
    // (where it was, where it waits, where it's going)
    let mut staged: Vec<(PathBuf, PathBuf, PathBuf)> = Vec::new();
    let rollback = |staged: &[(PathBuf, PathBuf, PathBuf)], landed: usize, err: anyhow::Error| {
        let mut failures = Vec::new();
        let mut back = |was: &Path, to: &Path| {
            if let Err(e) = atomic::move_new(was, to) {
                failures.push(format!(
                    "Could not move {} back to {}: {e}",
                    was.display(),
                    to.display()
                ));
                return false;
            }
            true
        };
        let restored: Vec<_> = staged[..landed]
            .iter()
            .rev()
            .map(|(_, tmp, to)| back(to, tmp))
            .collect();
        for (i, (from, tmp, _)) in staged.iter().enumerate().rev() {
            if i >= landed || restored[landed - 1 - i] {
                back(tmp, from);
            }
        }
        if failures.is_empty() {
            err
        } else {
            err.context(failures.join("\n"))
        }
    };
    let host = moving_host();
    for (i, (from, to)) in renames.iter().enumerate() {
        let name = from.file_name().unwrap_or_default().to_string_lossy();
        let waiting = names::squeezed(&format!("{MOVING}{i}-{pid}~{host}-"), &name, |name| {
            let tmp = from.with_file_name(name);
            atomic::move_new(from, &tmp).map(|()| tmp)
        });
        match waiting {
            Ok(tmp) => staged.push((from.clone(), tmp, to.clone())),
            Err(e) => {
                let err = anyhow::Error::from(e).context(format!("moving {}", from.display()));
                return Err(rollback(&staged, 0, err));
            }
        }
    }
    let mut made: Vec<PathBuf> = Vec::new();
    for (k, (_, tmp, to)) in staged.iter().enumerate() {
        let landed = (|| -> Result<()> {
            if let Some(d) = to.parent() {
                // Note each folder this creates, so a rollback can take it away.
                let mut missing: Vec<PathBuf> = d
                    .ancestors()
                    .take_while(|a| !a.exists())
                    .map(Path::to_path_buf)
                    .collect();
                fs::create_dir_all(d).with_context(|| format!("creating {}", d.display()))?;
                made.append(&mut missing);
            }
            atomic::move_new(tmp, to).map_err(|e| match e.kind() {
                std::io::ErrorKind::AlreadyExists => {
                    let name = to.file_name().unwrap_or_default().to_string_lossy();
                    anyhow!("there's already something called {name} there")
                }
                _ => anyhow::Error::from(e).context(format!("moving to {}", to.display())),
            })
        })();
        if let Err(e) = landed {
            let error = rollback(&staged, k, e);
            made.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
            for d in &made {
                let _ = fs::remove_dir(d);
            }
            return Err(error);
        }
    }
    Ok(())
}

/// Bring back anything a move left under its temporary name — a crash or a
/// power cut between the two passes of [`rename_all`] — so a scene can never
/// silently vanish from the tree. Each goes back beside where it was waiting,
/// under its old name (or that name with "recovered" if the old one has since
/// been taken). Words that a save left hidden are
/// [`crate::recovery::adopt_interrupted_saves`]'s. Returns where they went.
pub fn restore_stranded(root: &Path) -> Vec<PathBuf> {
    let back = restore_stranded_at(root, std::time::SystemTime::now());
    crate::history::finish_moves(root);
    back
}

pub(crate) fn restore_stranded_at(root: &Path, now: std::time::SystemTime) -> Vec<PathBuf> {
    if find_stranded(root).is_empty() {
        return Vec::new();
    }
    let Ok(lock) = outline_lock(root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let waiting = find_stranded(root);
    let is_moving = |p: &Path| {
        p.file_name()
            .is_some_and(|n| n.as_encoded_bytes().starts_with(MOVING.as_bytes()))
    };
    // Finish a verified short copy before moves or save recovery take its source.
    for log in waiting.iter().filter(|p| atomic::is_pending_pour(p)) {
        if let Some(path) = atomic::resume_pour(log, root)
            && !is_moving(&path)
        {
            out.push(path);
        }
    }
    // Return both visible and staged names before processing the moves.
    let mut moves = Vec::new();
    for tmp in waiting {
        if atomic::is_displacement(&tmp) {
            if let Some(path) = atomic::restore_displacement(&tmp, Some(root)) {
                if is_moving(&path) {
                    moves.push(path);
                } else {
                    out.push(path);
                }
            }
        } else if is_moving(&tmp) {
            moves.push(tmp);
        }
    }
    for tmp in moves {
        let raw = tmp
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let rest = &raw[MOVING.len()..];
        // "<i>-<pid>~<host>-<name>"; before the machine rode along it was
        // "<i>-<pid>-<name>", and before that only "<i>-<pid>".
        let mut parts = rest.splitn(3, '-');
        let (_, who, name) = (parts.next(), parts.next(), parts.next());
        let (pid, host) = match who.and_then(|w| w.split_once('~')) {
            Some((pid, host)) => (Some(pid), Some(host)),
            None => (who, None),
        };
        // Another machine's move, arrived through a sync app: that machine
        // puts it back itself if it was cut short. Restoring it here would
        // make a second copy of the scene the moment the move finishes there.
        let elsewhere = host.is_some_and(|h| h != moving_host());
        // Whoever is in the middle of a move here holds the lock. Only on a
        // drive without locks is there anything left to ask.
        let under_way = lock.0.is_none()
            && pid
                .and_then(|p| p.parse::<u32>().ok())
                .is_some_and(|p| p != std::process::id() && process_alive(p));
        // No move takes a day. A machine can have been given a new name since,
        // and the number of a program goes to the next one.
        let a_day = std::time::Duration::from_secs(24 * 3600);
        let long_ago = atomic::here_since(&tmp)
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age > a_day);
        if (elsewhere || under_way) && !long_ago {
            continue;
        }
        let name = match name {
            Some(n) if !n.is_empty() => n.to_string(),
            _ if tmp.is_dir() => format!("Recovered-{rest}"),
            _ => format!("Recovered-{rest}.md"),
        };
        let mut to = tmp.with_file_name(&name);
        let (stem, ext) = match name.rsplit_once('.') {
            Some((s, e)) if !tmp.is_dir() => (s.to_string(), format!(".{e}")),
            _ => (name.clone(), String::new()),
        };
        let mut n = 1;
        while to.symlink_metadata().is_ok() {
            let tag = if n == 1 {
                "recovered".to_string()
            } else {
                format!("recovered-{n}")
            };
            to = tmp.with_file_name(format!("{stem}-{tag}{ext}"));
            n += 1;
        }
        if atomic::move_new(&tmp, &to).is_ok() {
            out.push(to);
        }
    }
    out
}

/// This machine, as it's written into a moving name: letters and digits only,
/// so the name still splits on its dashes.
fn moving_host() -> String {
    let host: String = crate::resume::machine_name()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if host.is_empty() { "here".into() } else { host }
}

/// The words without the names behind links. What a link shows is a word, and
/// without words of its own it shows the name.
fn but_for_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let mut rest = line;
        while let Some((before, link)) = rest.split_once("[[")
            && let Some((_, after)) = link.split_once("]]")
        {
            out.push_str(before);
            out.push_str("[[");
            let inside = &link[..link.len() - after.len() - 2];
            out.push_str(inside.split_once('|').map_or(inside, |(_, shown)| shown));
            out.push_str("]]");
            rest = after;
        }
        out.push_str(rest);
    }
    out
}

/// What moves that didn't finish left in a project under hidden names. Linked folders aren't
/// looked into.
fn find_stranded(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut to_do = vec![root.to_path_buf()];
    if let Ok(dir) = checked_trash(root) {
        to_do.push(dir);
    }
    while let Some(dir) = to_do.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with(MOVING)
                || atomic::is_displacement(&e.path())
                || atomic::is_pending_pour(&e.path())
            {
                out.push(e.path());
            } else if name != ".git"
                && name != ".grimoire"
                && e.file_type().is_ok_and(|t| t.is_dir())
            {
                to_do.push(e.path());
            }
        }
    }
    out
}

/// Is that process still running? Only answerable cheaply on Linux; elsewhere
/// assume not, since a move takes milliseconds.
fn process_alive(pid: u32) -> bool {
    cfg!(target_os = "linux") && Path::new(&format!("/proc/{pid}")).exists()
}

/// Point `[[links]]` at the new names. Both Obsidian forms are handled: a bare
/// file name (`[[02-Low-Tide]]`) and a path from the book's root
/// (`[[manuscript/01-Act-One/02-Low-Tide|Low Tide]]`), including paths through
/// a renamed folder. A file name that two chapters have could mean either, so
/// that link stays. Returns how many files changed.
pub fn rewrite_links(root: &Path, renames: &[(PathBuf, PathBuf)]) -> usize {
    let seen = follow_links(root, renames, &LinkNames::new(), &[], &mut Vec::new());
    seen.iter().filter(|f| f.before.is_some()).count()
}

/// Links by name that follow a rename. `None`: the name is another note's as
/// well, so the link stays as it is and somebody has to look at it.
pub(crate) type LinkNames = std::collections::HashMap<String, Option<Follow>>;

/// What becomes of a link by name.
pub(crate) struct Follow {
    /// The target of a link that has its own words for the page
    /// (`[[Wren|her]]`).
    pub place: String,
    /// The target of a link without: the page says what it says.
    pub bare: String,
    /// The words for the page, when `bare` isn't them.
    pub label: Option<String>,
}

/// A file with links in it, after a rename.
#[derive(Debug, Clone)]
pub(crate) struct Followed {
    pub file: PathBuf,
    /// Its words before the links followed. None: they stayed as they were.
    pub before: Option<String>,
    pub after: Fingerprint,
}

/// Rewrite the links in every note and scene but `done`, for `renames` (made by
/// now) and for `names`.
pub(crate) fn follow_links(
    root: &Path,
    renames: &[(PathBuf, PathBuf)],
    names: &LinkNames,
    done: &[PathBuf],
    pending: &mut Vec<PathBuf>,
) -> Vec<Followed> {
    let rel = |p: &Path| -> String {
        let r = p
            .strip_prefix(root)
            .unwrap_or(p)
            .to_string_lossy()
            .replace('\\', "/");
        r.strip_suffix(".md").map(str::to_string).unwrap_or(r)
    };
    let stem = |p: &Path| -> String {
        let n = p
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        n.strip_suffix(".md").map(str::to_string).unwrap_or(n)
    };
    let mut files = Vec::new();
    collect_md(root, &mut files);
    // How many files had each name before, and have it now.
    let mut had = std::collections::HashMap::<String, usize>::new();
    let mut has = had.clone();
    for now in &files {
        let was = renames.iter().find(|(_, to)| to == now);
        let was = was.map_or(now, |(from, _)| from);
        *had.entry(stem(was)).or_default() += 1;
        *has.entry(stem(now)).or_default() += 1;
    }
    let more_than_one = |of: &std::collections::HashMap<String, usize>, name: &str| {
        of.get(name).is_some_and(|&n| n > 1)
    };
    let moves: Vec<LinkMove> = renames
        .iter()
        .map(|(from, to)| LinkMove {
            from: rel(from),
            to: rel(to),
            file: (!to.is_dir()).then(|| {
                let name = stem(to);
                let taken = more_than_one(&has, &name);
                (stem(from), if taken { rel(to) } else { name })
            }),
            shared: more_than_one(&had, &stem(from)),
        })
        .collect();
    let mut followed = Vec::new();
    for file in files {
        if done.contains(&file) {
            continue;
        }
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        if !text.contains("[[") {
            continue;
        }
        let (new, ambiguous) = relink(&text, &moves, names);
        if ambiguous {
            pending.push(file.clone());
        }
        let read = Fingerprint::of(&text);
        if new == text {
            followed.push(Followed {
                file,
                before: None,
                after: read,
            });
            continue;
        }
        match sync::save_guarded(&file, &new, Some(read)) {
            Ok(SaveOutcome::Written) => followed.push(Followed {
                file,
                before: Some(text),
                after: Fingerprint::of(&new),
            }),
            _ => pending.push(file),
        }
    }
    followed
}

fn collect_md(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            collect_md(&p, out);
        } else if kind.is_file() && name.ends_with(".md") {
            out.push(p);
        }
    }
}

/// One rename as the links see it: paths from the book's root without `.md`.
struct LinkMove {
    from: String,
    to: String,
    /// The old file name, and what a link by it says now: the new one, or the
    /// path when another file has that too. None for a folder: no link means
    /// one.
    file: Option<(String, String)>,
    /// Another file had the old name too.
    shared: bool,
}

/// Rewrite the targets of every `[[…]]` in `text`. The target is the part
/// before `|` or `#`. Also says whether a link could mean two files.
fn relink(text: &str, moves: &[LinkMove], names: &LinkNames) -> (String, bool) {
    let mut ambiguous = false;
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("[[") {
        out.push_str(&rest[..open + 2]);
        rest = &rest[open + 2..];
        let Some(close) = rest.find("]]") else { break };
        let inner = &rest[..close];
        let cut = inner.find(['|', '#']).unwrap_or(inner.len());
        // A blank beside the brackets isn't part of the name, and it stays.
        let start = cut - inner[..cut].trim_start().len();
        let end = start + inner[..cut].trim().len();
        out.push_str(&inner[..start]);
        let (target, tail) = (&inner[start..end], &inner[end..]);
        let ext = if target.ends_with(".md") { ".md" } else { "" };
        let target = target.strip_suffix(".md").unwrap_or(target);
        let mut new_target = target.to_string();
        let mut label = None;
        if let Some(resolved) = names.get(target) {
            match resolved {
                Some(new) if tail.contains('|') => new_target.clone_from(&new.place),
                Some(new) => {
                    new_target.clone_from(&new.bare);
                    label = new.label.as_deref();
                }
                None => ambiguous = true,
            }
        } else {
            for m in moves {
                let name = m.file.as_ref().filter(|(old, _)| *old == new_target);
                if new_target == m.from {
                    new_target.clone_from(&m.to);
                    break;
                } else if let Some((_, new)) = name {
                    if m.shared {
                        ambiguous = true;
                    } else {
                        new_target.clone_from(new);
                    }
                    break;
                } else if let Some(below) = new_target
                    .strip_prefix(m.from.as_str())
                    .and_then(|r| r.strip_prefix('/'))
                {
                    new_target = format!("{}/{below}", m.to);
                    break;
                }
            }
        }
        out.push_str(&new_target);
        out.push_str(ext);
        out.push_str(tail);
        if let Some(label) = label {
            out.push('|');
            out.push_str(label);
        }
        rest = &rest[close..];
    }
    out.push_str(rest);
    (out, ambiguous)
}

/// One more than the highest leading number among the entries in `dir`.
fn next_number(dir: &Path) -> Result<usize> {
    let mut top = 0;
    for e in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = e?.path();
        // A scene iCloud hasn't downloaded still has its number.
        let path = icloud_stub_for(&path).unwrap_or(path);
        if let Some(n) = leading_number(&path) {
            top = top.max(n);
        }
    }
    increment_number(top)
}

/// iCloud (before macOS 14) replaces a file it hasn't downloaded with a
/// hidden stub: `01-Scene.md` becomes `.01-Scene.md.icloud`. The file a stub
/// stands for, if `path` is one.
pub fn icloud_stub_for(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    let real = name.strip_prefix('.')?.strip_suffix(".icloud")?;
    real.ends_with(".md").then(|| path.with_file_name(real))
}

/// Where iCloud's stub for `path` would be.
pub fn icloud_stub(path: &Path) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".{name}.icloud"))
}

/// The `1` in `01-the-archive.md`, which is what orders the tree.
pub fn leading_number(path: &Path) -> Option<usize> {
    let name = path.file_name()?.to_string_lossy();
    crate::titles::order_number(&name).map(|(number, ..)| number)
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn r5_restoring_stranded_moves_skips_linked_trash() {
        for link_at in [".grimoire", ".grimoire/trash", ""] {
            let d = tempfile::tempdir().unwrap();
            let outside = tempfile::tempdir().unwrap();
            let root = d.path();
            let trash = trash_dir(root);
            let folder = match link_at {
                ".grimoire" => {
                    std::os::unix::fs::symlink(outside.path(), root.join(link_at)).unwrap();
                    outside.path().join("trash")
                }
                ".grimoire/trash" => {
                    fs::create_dir(root.join(".grimoire")).unwrap();
                    std::os::unix::fs::symlink(outside.path(), root.join(link_at)).unwrap();
                    outside.path().to_owned()
                }
                _ => trash.clone(),
            };
            fs::create_dir_all(&folder).unwrap();
            let stranded = folder.join(format!("{MOVING}0-{}-01-Stone.md", std::process::id()));
            fs::write(&stranded, "Original words").unwrap();
            let recovered = restore_stranded(root);
            if link_at.is_empty() {
                assert_eq!(recovered, [trash.join("01-Stone.md")]);
                assert_eq!(fs::read_to_string(&recovered[0]).unwrap(), "Original words");
            } else {
                assert!(recovered.is_empty(), "{link_at}");
                assert_eq!(fs::read_to_string(&stranded).unwrap(), "Original words");
            }
        }
    }
    #[test]
    fn r3_number_recovery() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("manuscript");
        std::fs::create_dir(&dir).unwrap();
        let name = format!("{}.md", "a".repeat(252));
        std::fs::write(dir.join(&name), "first").unwrap();
        let rel = std::path::Path::new("manuscript").join(name);
        for word in ["second", "third"] {
            let at = super::bring_back(d.path(), &rel, word).unwrap();
            assert_eq!(std::fs::read_to_string(at).unwrap(), word);
        }
        assert_eq!(
            std::fs::read_to_string(dir.join(rel.file_name().unwrap())).unwrap(),
            "first"
        );
    }

    #[test]
    fn a_restore_leaves_the_record_of_what_took_its_name_in_the_trash() {
        let ours = "1-Dust.md\tmanuscript/Dust.md";
        let text = format!("0-Old.md\tnotes/Old.md\n{ours}\n1-Dust.md\tnotes/Dust.md\n{ours}\n");
        assert_eq!(
            without_lines(&text, vec![ours.into()]),
            format!("0-Old.md\tnotes/Old.md\n1-Dust.md\tnotes/Dust.md\n{ours}\n")
        );
    }

    #[test]
    fn the_newest_line_about_a_name_in_the_trash_holds_after_a_power_cut() {
        let root =
            std::env::temp_dir().join(format!("grimoire-trash-power-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let trash = trash_dir(&root);
        fs::create_dir_all(&trash).unwrap();
        let (dust, older, newer) = (
            trash.join("1-Dust.md"),
            root.join("notes/Dust.md"),
            root.join("research/Dust.md"),
        );
        let lines = || fs::read_dir(&trash).unwrap().count();
        // An older line still waits, even one from before the clock was set back.
        let waiting = trash.join(format!(".origins-{:020}-1-0", u64::MAX));
        fs::write(
            &waiting,
            "1-Dust.md	notes/Dust.md
",
        )
        .unwrap();
        assert_eq!(trashed_from(&root, &dust), Some(older));
        // The power goes once both are in the record, before either file is gone, and then again
        // once the older one is.
        for left in [0, 1] {
            let cleared = std::cell::Cell::new(0);
            note_origin(&root, &dust, &newer, &|file| {
                if cleared.replace(cleared.get() + 1) == left {
                    return Err(std::io::Error::other("no power"));
                }
                fs::remove_file(file)
            });
            assert!(lines() > 1);
            assert_eq!(trashed_from(&root, &dust), Some(newer.clone()));
        }
        // Nor can one that can't be read now come after it later, whatever number it has.
        let unread = trash.join(format!(".origins-{:020}-1-0", u128::from(u64::MAX) * 2));
        fs::write(&unread, b"\xff").unwrap();
        note_trash_origin(&root, &dust, &newer);
        fs::write(
            &unread,
            "1-Dust.md	notes/Dust.md
",
        )
        .unwrap();
        assert_eq!(trashed_from(&root, &dust), Some(newer.clone()));
        // The next change tidies up, and nothing about it is different.
        note_trash_origin(&root, &trash.join("2-Ash.md"), &root.join("notes/Ash.md"));
        assert_eq!(lines(), 1);
        assert_eq!(trashed_from(&root, &dust), Some(newer));
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn the_trash_record_waits_for_a_restore_that_is_adding_to_it() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("grimoire-trash-lock-{}", std::process::id()));
        let trash = trash_dir(&root);
        fs::create_dir_all(&trash).unwrap();
        let held = fs::File::open(&trash).unwrap();
        held.lock().unwrap();
        let (deleted, from) = (trash.join("gone.md"), root.join("manuscript/gone.md"));
        let folder = root.clone();
        let noting = std::thread::spawn(move || note_trash_origin(&folder, &deleted, &from));
        std::thread::sleep(std::time::Duration::from_millis(100));
        fs::write(trash.join(ORIGINS), "restored.md\tmanuscript/restored.md\n").unwrap();
        drop(held);
        noting.join().unwrap();
        assert_eq!(
            fs::read_to_string(trash.join(ORIGINS)).unwrap(),
            "restored.md\tmanuscript/restored.md\ngone.md\tmanuscript/gone.md\n"
        );

        // Held for longer than a writer should wait, the record is left alone, and the Trash isn't
        // taken for empty. The note counts at once, whatever the restore writes meanwhile, and
        // even if WrOS closes here.
        let held = fs::File::open(&trash).unwrap();
        held.lock().unwrap();
        let (late, home) = (trash.join("late.md"), root.join("notes/late.md"));
        note_trash_origin(&root, &late, &home);
        assert!(!finish_emptying_trash(&trash).unwrap());
        fs::write(
            trash.join(ORIGINS),
            "rewritten.md\tmanuscript/rewritten.md\n",
        )
        .unwrap();
        assert_eq!(trashed_from(&root, &late), Some(home.clone()));
        drop(held);
        // The next change with the lock takes it into the record.
        note_trash_origin(&root, &trash.join("last.md"), &root.join("notes/last.md"));
        assert_eq!(
            fs::read_to_string(trash.join(ORIGINS)).unwrap(),
            "rewritten.md\tmanuscript/rewritten.md\nlate.md\tnotes/late.md\nlast.md\tnotes/last.md\n"
        );
        assert_eq!(fs::read_dir(&trash).unwrap().count(), 1);
        assert_eq!(trashed_from(&root, &late), Some(home));
        // One that joins the record while it is being read is still found.
        fs::write(trash.join(".origins-1"), "joining.md\tnotes/joining.md\n").unwrap();
        let merged = read_origins_once(&trash, &|| {
            let origins = read_origins(&trash);
            write_origins(&trash, &origins.text, &origins.waiting, &|file| {
                fs::remove_file(file)
            });
        });
        assert!(merged.is_none());
        assert!(
            read_origins(&trash)
                .text
                .contains("joining.md\tnotes/joining.md\n")
        );
        // Where the waiting lines can't be looked for, not finding one proves nothing.
        let unlisted = fs::Permissions::from_mode(0o311);
        let mode = fs::metadata(&trash).unwrap().permissions();
        fs::set_permissions(&trash, unlisted).unwrap();
        let known = trashed_from_checked(&root, &trash.join("joining.md"));
        let unknown = trashed_from_checked(&root, &trash.join("other.md"));
        fs::set_permissions(&trash, mode).unwrap();
        assert_eq!(known.unwrap(), Some(root.join("notes/joining.md")));
        assert!(unknown.is_err());
        // A record or a waiting line that can't be read is never replaced or cleared.
        let damaged = b"damaged \xff.md\tnotes/damaged.md\n";
        for name in [ORIGINS, ".origins-0"] {
            let readable = fs::read(trash.join(ORIGINS)).unwrap();
            fs::write(trash.join(name), damaged).unwrap();
            note_trash_origin(&root, &trash.join("after.md"), &root.join("notes/after.md"));
            assert_eq!(fs::read(trash.join(name)).unwrap(), damaged);
            assert_eq!(
                trashed_from(&root, &trash.join("after.md")),
                Some(root.join("notes/after.md"))
            );
            // Once it can be read, it still comes before what was noted after it.
            if name != ORIGINS {
                fs::write(trash.join(name), "after.md\tresearch/after.md\n").unwrap();
                assert_eq!(
                    trashed_from(&root, &trash.join("after.md")),
                    Some(root.join("notes/after.md"))
                );
            }
            fs::write(trash.join(ORIGINS), readable).unwrap();
        }
        let held = fs::File::open(&trash).unwrap();
        held.lock().unwrap();
        note_trash_origin(&root, &late, &root.join("notes/late.md"));
        drop(held);
        assert!(finish_emptying_trash(&trash).unwrap());
        assert_eq!(fs::read_dir(&trash).unwrap().count(), 0);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn review_note_rename_resolves_old_title_and_ambiguous_alias() {
        let root =
            std::env::temp_dir().join(format!("grimoire-old-note-index-{}", std::process::id()));
        fs::create_dir_all(root.join("characters")).unwrap();
        fs::create_dir_all(root.join("manuscript")).unwrap();
        let note = root.join("characters/01-Wren.md");
        fs::write(&note, "---\ntitle: Wren\naliases: [Bird]\n---\n").unwrap();
        fs::write(
            root.join("characters/02-Other.md"),
            "---\ntitle: Bird\n---\n",
        )
        .unwrap();
        let scene = root.join("manuscript/01-One.md");
        fs::write(&scene, "[[Wren|her]] [[Bird]]").unwrap();
        let (_, pending) = rename_with_links(&note, "Finch").unwrap();
        assert_eq!(pending, vec![scene.clone()]);
        assert_eq!(
            fs::read_to_string(scene).unwrap(),
            "[[characters/01-Finch|her]] [[Bird]]"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn review_title_quotes_survive_create_rename_and_scaffold() {
        let root =
            std::env::temp_dir().join(format!("grimoire-title-quotes-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let mut shape = Shape::novel();
        let title = r#"The "Witness" at C:\West"#;
        shape.parts[0].chapters[0].scenes[0].title = title.into();
        scaffold_with(&root, Some("Book"), &shape).unwrap();
        assert!(
            Project::load(&root)
                .unwrap()
                .nodes
                .iter()
                .any(|n| n.title == title)
        );
        let file = create(&root.join("manuscript"), title, false).unwrap();
        assert_eq!(
            front_title(&fs::read_to_string(&file).unwrap()).as_deref(),
            Some(title)
        );
        let name = r#""Two" witnesses"#;
        let file = rename(&file, name).unwrap();
        assert_eq!(
            front_title(&fs::read_to_string(file).unwrap()).as_deref(),
            Some(name)
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn review_number_exhaustion_leaves_files_in_place() {
        let root = std::env::temp_dir().join(format!("grimoire-exhausted-{}", std::process::id()));
        let chapter = root.join("manuscript/01-Old");
        let next = root.join("manuscript/02-Next");
        fs::create_dir_all(&chapter).unwrap();
        fs::create_dir_all(&next).unwrap();
        let last = chapter.join(format!("{}-Last.md", usize::MAX));
        fs::write(&last, "last").unwrap();
        let scene = next.join("01-Next.md");
        fs::write(&scene, "next").unwrap();
        assert!(
            create(&chapter, "Extra", false)
                .unwrap_err()
                .to_string()
                .contains("Renumber")
        );
        assert!(
            move_item(&root, &scene, true)
                .unwrap_err()
                .to_string()
                .contains("Renumber")
        );
        assert!(scene.exists() && last.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_date_or_a_year_in_a_name_is_not_its_place() {
        let d = temp_dir("dated");
        let notes = d.join("notes");
        fs::create_dir_all(d.join("manuscript")).unwrap();
        fs::create_dir_all(&notes).unwrap();
        for name in ["01-Wren.md", "1984 notes.md", "2024-12-24 Diary.md"] {
            fs::write(notes.join(name), "words\n").unwrap();
        }
        let listed = || -> Vec<(String, String)> {
            let p = Project::load(&d).unwrap();
            p.nodes
                .iter()
                .filter(|n| n.area == Area::Notes && n.kind == Kind::Scene)
                .map(|n| {
                    let name = n.path.file_name().unwrap().to_string_lossy().to_string();
                    (name, n.title.clone())
                })
                .collect()
        };
        let row = |name: &str, title: &str| (name.to_string(), title.to_string());
        assert_eq!(
            listed(),
            [
                row("01-Wren.md", "Wren"),
                row("1984 notes.md", "1984 Notes"),
                row("2024-12-24 Diary.md", "2024-12-24 Diary"),
            ]
        );
        // A new note goes after note 1, not after note 2024.
        let new = create(&notes, "Ash", false).unwrap();
        assert_eq!(new.file_name().unwrap(), "02-Ash.md");
        // A move numbers the folder, and every date is still there.
        move_item(&d, &notes.join("2024-12-24 Diary.md"), true).unwrap();
        assert_eq!(
            listed(),
            [
                row("01-Wren.md", "Wren"),
                row("02-Ash.md", "Ash"),
                row("03-2024-12-24 Diary.md", "2024-12-24 Diary"),
                row("04-1984 notes.md", "1984 Notes"),
            ]
        );
        // A new name takes the whole old one's place, date and all.
        fs::write(notes.join("2025-01-02.md"), "words\n").unwrap();
        let to = rename(&notes.join("2025-01-02.md"), "New Year").unwrap();
        assert_eq!(to.file_name().unwrap(), "New-Year.md");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_list_replaces_the_old_one_whole() {
        let front = "title: Kaelen\naliases:\n  - Kae\n  - The Wren\npov:\n";
        let out = set_front_list(Some(front), "aliases", &["Kae".into(), "K".into()]);
        assert_eq!(out, "title: Kaelen\naliases:\n  - Kae\n  - K\npov:\n");
        assert_eq!(crate::codex::aliases(&out), ["Kae", "K"]);
        let gone = set_front_list(Some(&out), "aliases", &[]);
        assert_eq!(gone, "title: Kaelen\npov:\n");
        let inline = set_front_list(Some("aliases: [A, B]\n"), "aliases", &["C".into()]);
        assert_eq!(inline, "aliases:\n  - C\n");
    }

    #[test]
    fn restore_puts_a_deleted_scene_back_where_it_was() {
        let root = std::env::temp_dir().join(format!("grimoire-restore-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let ch = root.join("manuscript/01-Part-One/01-Chapter-One");
        fs::create_dir_all(&ch).unwrap();
        let scene = ch.join("02-Scene-Two.md");
        fs::write(&scene, "words").unwrap();
        let went = trash(&root, &scene).unwrap();
        assert!(!scene.exists());
        assert_eq!(trashed_from(&root, &went), Some(scene.clone()));
        // Its name was taken meanwhile: it comes back numbered, not over it.
        fs::write(&scene, "newer").unwrap();
        let back = restore(&root, &went).unwrap();
        assert_eq!(back, ch.join("02-Scene-Two-2.md"));
        assert_eq!(fs::read_to_string(&back).unwrap(), "words");
        let neighbours = crate::moving::tree_entries(&ch);
        assert_eq!(neighbours.len(), 2);
        assert_eq!(&neighbours[0], &back);
        assert_eq!(fs::read_to_string(&neighbours[1]).unwrap(), "newer");
        assert!(
            trashed_from(&root, &went).is_none(),
            "the record goes with it"
        );
        // A folder that's gone is made again; with no record, the manuscript.
        let lone = trash_dir(&root).join("1727380000-2-05-Old-Scene.md");
        fs::write(&lone, "old").unwrap();
        assert_eq!(
            restore(&root, &lone).unwrap(),
            root.join("manuscript/05-Old-Scene.md")
        );
        let _ = fs::remove_dir_all(&root);
    }

    use super::*;
    use crate::atomic::drive;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("grimoire-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn brain_tag_is_read_as_outline_tag() {
        let root = temp_dir("outline-tag");
        let settings = root.join("project.toml");
        fs::write(&settings, "brain_tag = \"essay\"\n").unwrap();
        let project = Project::load(&root).unwrap();
        let tag = project.meta.outline_tag.as_deref();
        assert_eq!(tag, Some("essay"));

        crate::submission::save_outline_tag(&root, tag.unwrap()).unwrap();
        let saved = fs::read_to_string(&settings).unwrap();
        assert!(saved.contains("outline_tag = \"essay\""));

        fs::write(&settings, "outline_tag = \"essay\"\nbrain_tag = \"old\"\n").unwrap();
        let project = Project::load(&root).unwrap();
        assert_eq!(project.meta.outline_tag.as_deref(), Some("essay"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn review_multiline_sections_preserve_settings() {
        let d = temp_dir("review-sections");
        let file = d.join("novel.toml");
        fs::write(
            &file,
            "part_label = 'Act'\nsections = [\n 'notes',\n]\n[other]\nsections = ['mine']\n",
        )
        .unwrap();
        save_section_order(&d, &[Area::Manuscript, Area::Notes]).unwrap();
        let value: toml::Table = toml::from_str(&fs::read_to_string(file).unwrap()).unwrap();
        assert_eq!(value["part_label"].as_str(), Some("Act"));
        assert_eq!(value["other"]["sections"][0].as_str(), Some("mine"));
    }

    #[test]
    fn review_prose_between_rules_is_visible() {
        let raw = "---\nA loud opening paragraph.\n---\nSecond paragraph.";
        assert_eq!(split_frontmatter(raw), (None, raw.to_string()));
    }

    #[test]
    fn new_items_are_numbered_after_what_is_there() {
        let d = temp_dir("number");
        fs::write(d.join("01-opening.md"), "x").unwrap();
        fs::write(d.join("02-gravel.md"), "x").unwrap();
        fs::write(d.join(".DS_Store"), "").unwrap();
        let scene = create(&d, "The Lamp", false).unwrap();
        assert_eq!(scene.file_name().unwrap(), "03-The-Lamp.md");
        let folder = create(&d, "Part Two", true).unwrap();
        assert!(folder.is_dir());
        assert_eq!(folder.file_name().unwrap(), "04-Part-Two");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_new_scene_keeps_its_title_exactly_as_typed() {
        let d = temp_dir("title");
        let p = create(&d, "  Wren's \"last\" letter: part 2 ", false).unwrap();
        let raw = fs::read_to_string(&p).unwrap();
        let (front, body) = split_frontmatter(&raw);
        assert_eq!(
            display_title(&p, front.as_deref()),
            "Wren's \"last\" letter: part 2"
        );
        assert!(body.is_empty(), "a new scene starts blank");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_new_folder_reads_back_as_its_name() {
        let d = temp_dir("folder");
        let f = create(&d, "The Lamp's Light", true).unwrap();
        assert_eq!(display_title(&f, None), "The Lamp's Light");
        let blank = create(&d, "   ", true).unwrap();
        assert_eq!(blank.file_name().unwrap(), "02-Untitled");
        fs::remove_dir_all(&d).unwrap();
    }

    /// The shape a new book arrives in: three pages, twenty-seven chapters,
    /// three scenes in each, and no words written for you.
    #[test]
    fn the_template_is_three_pages_of_nine_chapters() {
        let d = temp_dir("template");
        scaffold(&d).unwrap();
        let p = Project::load(&d).unwrap();
        let containers = |depth: usize| {
            p.nodes
                .iter()
                .filter(|n| n.kind == Kind::Container && n.in_manuscript && n.depth == depth)
                .count()
        };
        assert_eq!(containers(1), PARTS, "parts");
        assert_eq!(containers(2), PARTS * CHAPTERS_PER_PART, "chapters");
        let scenes: Vec<&Node> = p
            .nodes
            .iter()
            .filter(|n| n.kind == Kind::Scene && n.in_manuscript)
            .collect();
        assert_eq!(scenes.len(), PARTS * CHAPTERS_PER_PART * SCENES_PER_CHAPTER);
        assert_eq!(p.total_words(), 0, "the scenes start empty");

        // Named straight through the book, and spelled the way they'd be read.
        let titles = |depth: usize| -> Vec<String> {
            p.nodes
                .iter()
                .filter(|n| n.kind == Kind::Container && n.in_manuscript && n.depth == depth)
                .map(|n| n.title.clone())
                .collect()
        };
        assert_eq!(titles(1), ["Part One", "Part Two", "Part Three"]);
        assert_eq!(titles(2)[0], "Chapter One");
        assert_eq!(titles(2)[9], "Chapter Ten");
        assert_eq!(titles(2)[26], "Chapter Twenty-Seven");
        assert_eq!(p.meta.part_word(), "Part", "a new project counts in parts");
        assert!(
            fs::read_to_string(d.join("project.toml"))
                .unwrap()
                .contains("part_label = \"Part\""),
            "and says so, where it can be changed"
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_blank_book_contains_only_an_empty_manuscript() {
        let d = temp_dir("blank");
        let root = d.join("Blank-book");
        Template::Blank.scaffold(&root, None).unwrap();
        for _ in 0..2 {
            assert!(upgrade(&root).unwrap().is_empty());
            let p = Project::load(&root).unwrap();
            assert_eq!(p.meta.title, "Blank-book");
            assert!(p.meta_unreadable.is_none());
            assert_eq!(p.nodes.len(), 1);
            assert_eq!(p.nodes[p.roots[0]].area, Area::Manuscript);
            assert!(p.manuscript().is_empty());
            assert!(!p.tree_is_stale());
            assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
            assert_eq!(fs::read_dir(root.join("manuscript")).unwrap().count(), 0);
        }
        assert!(scaffold_with(&root, None, &Shape::blank()).is_err());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_blank_book_stays_without_a_kit_after_writing_and_exporting() {
        let d = temp_dir("blank-export");
        // Also cover a book made by hand, without metadata or a template marker.
        fs::create_dir_all(d.join("manuscript")).unwrap();
        let opts = crate::export::ExportOptions {
            markdown: true,
            paperback: true,
            paperback_pdf: false,
            ..Default::default()
        };
        let p = Project::load(&d).unwrap();
        let err = crate::export::export(&p, &opts).unwrap_err();
        assert!(err.to_string().contains("nothing written to export yet"));
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);

        let scene = create(&d.join("manuscript"), "Opening", false).unwrap();
        fs::write(&scene, "The door stood open.\n").unwrap();
        assert!(upgrade(&d).unwrap().is_empty());
        let p = Project::load(&d).unwrap();
        let out = crate::export::export(&p, &opts).unwrap();
        assert_eq!(out.files.len(), 4, "Word, EPUB, Markdown and paperback");
        assert_eq!(out.words, 4);
        assert!(out.files.iter().all(|path| path.is_file()));
        assert!(!d.join("novel.toml").exists());

        // Choosing settings or adding a note later must not opt into the kit.
        fs::write(d.join("novel.toml"), "title = \"My Book\"\n").unwrap();
        fs::create_dir(d.join("notes")).unwrap();
        fs::write(d.join("notes/idea.md"), "A thought.\n").unwrap();
        assert!(upgrade(&d).unwrap().is_empty());
        let p = Project::load(&d).unwrap();
        assert_eq!(p.meta.title, "My Book");
        assert_eq!(p.total_words(), 4);
        assert_eq!(
            fs::read_to_string(&scene).unwrap(),
            "The door stood open.\n"
        );
        // The list of what was exported is in the hidden folder.
        let shown = fs::read_dir(&d)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name() != ".grimoire");
        assert_eq!(shown.count(), 4);
        for area in Area::ALL {
            if !matches!(area, Area::Manuscript | Area::Notes) {
                assert!(!area.path(&d).exists(), "unexpected {area:?}");
            }
        }
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn essay_scaffold_has_flat_sections_and_mla_defaults() {
        let d = temp_dir("essay-scaffold");
        Template::parse("--essay")
            .unwrap()
            .scaffold(&d, Some("Reading & attention"))
            .unwrap();
        let p = Project::load(&d).unwrap();
        assert!(p.meta.is_essay());
        assert_eq!(p.meta.title, "Reading & attention");
        assert_eq!(p.meta.target_words, 3_000);
        assert_eq!(p.meta.export_profile, "mla-9");
        let sections: Vec<_> = p.manuscript().into_iter().map(|i| &p.nodes[i]).collect();
        assert_eq!(
            sections
                .iter()
                .map(|n| n.title.as_str())
                .collect::<Vec<_>>(),
            ["Introduction", "Body", "Conclusion"]
        );
        assert!(
            sections
                .iter()
                .all(|n| n.kind == Kind::Scene && n.body.is_empty())
        );
        assert_eq!(fs::read_to_string(d.join("sources.json")).unwrap(), "[]\n");
        assert!(d.join(FileKind::Id.name()).is_file());
        assert!(upgrade(&d).unwrap().is_empty());
        assert!(d.join("notes").is_dir() && d.join("research").is_dir());
        for area in [
            Area::FrontMatter,
            Area::BackMatter,
            Area::Templates,
            Area::Characters,
            Area::Places,
        ] {
            assert!(!area.path(&d).exists(), "unexpected {area:?}");
        }
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn an_article_is_an_essay_without_the_paper() {
        let d = temp_dir("article-scaffold");
        Template::Article.scaffold(&d, Some("On \"Salt\"")).unwrap();
        let p = Project::load(&d).unwrap();
        assert!(p.meta.is_essay() && !p.meta.uses_mla());
        assert_eq!(p.meta.title, "On \"Salt\"");
        assert_eq!(p.meta.target_words, 1_500);
        let sections = p.manuscript().into_iter().map(|i| &p.nodes[i]);
        let names: Vec<_> = sections.map(|n| n.title.as_str()).collect();
        assert_eq!(names, ARTICLE);
        assert!(upgrade(&d).unwrap().is_empty());
        assert!(!Area::Characters.path(&d).exists());
        fs::remove_dir_all(&d).unwrap();
    }

    /// Every shape makes on disk what it says it does, with settings that
    /// read back and nothing for the next opening to mend.
    #[test]
    fn every_shape_is_made_the_way_its_drawn() {
        for template in Template::ALL {
            let d = temp_dir(&format!("shape-{}", template.name()));
            let root = d.join("Tides");
            template.scaffold_split(&root, None, "Act").unwrap();
            assert!(upgrade(&root).unwrap().is_empty(), "{template:?}");
            let p = Project::load(&root).unwrap();
            assert!(p.meta_unreadable.is_none(), "{template:?}");
            let mut drawn = Vec::new();
            let shape = template.shape().calling_parts("Act");
            for part in &shape.parts {
                drawn.extend(part.title.clone());
                for chapter in &part.chapters {
                    drawn.extend(Some(chapter.title.clone()).filter(|t| !t.is_empty()));
                    drawn.extend(chapter.scenes.iter().map(|s| s.title.clone()));
                }
            }
            let made: Vec<_> = p
                .nodes
                .iter()
                .filter(|n| n.in_manuscript && n.kind != Kind::Category)
                .map(|n| n.title.clone())
                .collect();
            assert_eq!(made, drawn, "{template:?}");
            assert_eq!(p.meta.target_words, shape.target_words, "{template:?}");
            let named = template.name().to_lowercase().replace(' ', "-");
            assert_eq!(Template::parse(&format!("--{named}")), Some(template));
            fs::remove_dir_all(&d).unwrap();
        }
    }

    #[test]
    fn a_poem_goes_out_on_its_own_page_under_its_own_name() {
        let d = temp_dir("poetry-out");
        Template::Poetry.scaffold(&d, Some("Tides")).unwrap();
        let p = Project::load(&d).unwrap();
        let page = |n: usize| {
            let mut poems = p.nodes.iter();
            let poem = |i: &&Node| i.in_manuscript && i.kind == Kind::Scene;
            poems.by_ref().filter(poem).nth(n).unwrap().path.clone()
        };
        let one = page(0).parent().unwrap().to_path_buf();
        for (n, words) in [(0, "> Salt on the sill\n"), (1, "> A second tide\n")] {
            let path = page(n);
            let head = fs::read_to_string(&path).unwrap();
            fs::write(&path, format!("{head}{words}")).unwrap();
        }
        fs::rename(&one, one.with_file_name("01-Low Water")).unwrap();
        let p = Project::load(&d).unwrap();
        assert_eq!(p.meta.chapter_word(), "Poem");
        let book = crate::export::book(&p, None, crate::export::Scope::Whole).unwrap();
        let out = crate::export::markdown(&book);
        assert_eq!(book.chapters, 2, "{out}");
        assert!(
            out.contains("Low Water") && out.contains("Poem Two"),
            "{out}"
        );
        assert!(!out.contains("Chapter"), "{out}");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_short_story_keeps_the_starter_kit() {
        let d = temp_dir("short-story-kit");
        Template::ShortStory.scaffold(&d, None).unwrap();
        for area in Area::ALL {
            assert!(area.path(&d).exists(), "missing {area:?}");
        }
        assert!(
            d.join("front-matter/02-Paperback/02-Copyright.md")
                .is_file()
        );
        assert!(
            d.join("back-matter/01-Paperback/02-About-the-Author.md")
                .is_file()
        );
        assert!(d.join("template-sheets/01-Character-Sketch.md").is_file());
        assert!(d.join("research/01-Sample-Output").is_dir());
        assert!(upgrade(&d).unwrap().is_empty());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_new_project_has_only_the_new_names() {
        let d = temp_dir("new-names");
        scaffold(&d).unwrap();
        crate::sessions::assign_id(&d, false).unwrap();
        for kind in project_files::FileKind::ALL {
            assert!(d.join(kind.name()).exists(), "{}", kind.name());
            assert!(!d.join(kind.legacy()).exists(), "{}", kind.legacy());
        }
        // A folder with the old names opens just the same, kit and all.
        let old = temp_dir("old-names");
        scaffold(&old).unwrap();
        project_files::restore_legacy(&old).unwrap();
        let p = Project::load(&old).unwrap();
        assert!(p.meta_unreadable.is_none());
        assert!(Area::Format.path(&old).ends_with("Novel-Format.md"));
        assert!(Area::Format.path(&old).is_file(), "the kit is still found");
        fs::remove_dir_all(&d).unwrap();
        fs::remove_dir_all(&old).unwrap();
    }

    /// Every section, in this order, each one a row that folds.
    #[test]
    fn a_new_book_has_every_section_in_order() {
        let d = temp_dir("sections");
        scaffold(&d).unwrap();
        let p = Project::load(&d).unwrap();
        let rows: Vec<(String, Kind)> = p
            .roots
            .iter()
            .map(|&r| (p.nodes[r].title.clone(), p.nodes[r].kind))
            .collect();
        let want: Vec<(String, Kind)> = Area::ALL
            .iter()
            .map(|a| {
                (
                    a.title().to_string(),
                    if *a == Area::Format {
                        Kind::Scene
                    } else {
                        Kind::Category
                    },
                )
            })
            .collect();
        assert_eq!(rows, want);

        let under = |area: Area| -> Vec<String> {
            let r = p
                .roots
                .iter()
                .find(|&&r| p.nodes[r].area == area)
                .copied()
                .unwrap();
            p.nodes[r]
                .children
                .iter()
                .map(|&c| p.nodes[c].title.clone())
                .collect()
        };
        assert_eq!(under(Area::FrontMatter), FRONT_MATTER_FORMATS);
        assert_eq!(under(Area::Research), ["Sample Output"]);
        assert_eq!(
            under(Area::Templates),
            ["Character Sketch", "Setting Sketch"]
        );
        assert!(under(Area::Characters).is_empty() && under(Area::Places).is_empty());

        // Starter front matter is there, but nothing of it goes into a book yet.
        let fm: Vec<&Node> = p
            .nodes
            .iter()
            .filter(|n| n.kind == Kind::Scene && n.front_matter)
            .collect();
        assert_eq!(fm.len(), 7);
        assert!(fm.iter().all(|n| !n.compile));
        assert!(
            p.nodes
                .iter()
                .filter(|n| n.kind == Kind::Scene && n.area == Area::Templates)
                .all(|n| !n.area.is_notebook())
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn every_section_folds_and_the_trash_starts_folded() {
        let d = temp_dir("fold");
        scaffold(&d).unwrap();
        let p = Project::load(&d).unwrap();
        for &r in &p.roots {
            let n = &p.nodes[r];
            if n.kind == Kind::Category {
                assert_eq!(n.expanded, n.area != Area::Trash, "{}", n.title);
                assert!(n.children.iter().all(|&c| p.nodes[c].depth == 1));
            }
        }
        let visible = p.visible();
        let fm = p
            .roots
            .iter()
            .copied()
            .find(|&r| p.nodes[r].area == Area::FrontMatter)
            .unwrap();
        let editions = &p.nodes[fm].children;
        assert!(
            editions.iter().all(|&e| !p.nodes[e].expanded),
            "each edition starts folded"
        );
        assert!(!visible.iter().any(|&v| p.nodes[v].title == "Copyright"));
        fs::remove_dir_all(&d).unwrap();
    }

    /// A book from before sections: parts, and a notebook holding everything.
    fn old_book(tag: &str) -> PathBuf {
        let d = temp_dir(tag);
        let put = |rel: &str, text: &str| {
            let path = d.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        fs::write(d.join("novel.toml"), "title = \"Old\"\n").unwrap();
        put(
            "manuscript/01-part-one/01-chapter-one/01-opening.md",
            "---\ntitle: Opening\n---\n\nWren waits. See [[notes/01-Characters/01-Wren]].\n",
        );
        put(
            "manuscript/02-Part-Two/01-Chapter-Two/01-later.md",
            "Later.\n",
        );
        put(
            "notes/01-Characters/01-Wren.md",
            "---\ntitle: Wren\n---\n\nSee [[manuscript/02-Part-Two/01-Chapter-Two/01-later]].\n",
        );
        put("notes/places/harbour.md", "Salt.\n");
        put("notes/03-Magic-System/01-rules.md", "Rules.\n");
        put("notes/07-Notes/01-stray.md", "A thought.\n");
        put("notes/08-Research/01-tides.md", "Tides.\n");
        d
    }

    #[test]
    fn opening_an_old_book_brings_it_into_sections_without_losing_anything() {
        let d = old_book("upgrade");
        let done = upgrade(&d).unwrap();
        assert!(!done.is_empty());

        assert!(d.join("characters/01-Wren.md").exists());
        assert!(d.join("places/harbour.md").exists());
        assert!(d.join("research/01-tides.md").exists());
        assert!(
            d.join("notes/01-stray.md").exists(),
            "a Notes folder inside notes empties into it"
        );
        assert!(!d.join("notes/07-Notes").exists());
        assert!(
            d.join("notes/03-Magic-System/01-rules.md").exists(),
            "other notebook folders stay"
        );
        assert!(
            d.join("manuscript/01-part-one/01-chapter-one/01-opening.md")
                .exists(),
            "parts keep their names"
        );
        assert!(
            d.join("manuscript/02-Part-Two/01-Chapter-Two/01-later.md")
                .exists()
        );
        assert!(
            d.join("Project-Format.md").exists()
                && d.join("template-sheets/01-Character-Sketch.md").exists()
        );
        assert!(d.join("front-matter/01-Manuscript-Format").is_dir());
        let fm_files = fs::read_dir(d.join("front-matter/02-Paperback"))
            .unwrap()
            .count();
        assert_eq!(
            fm_files, 0,
            "an existing book gets no starter pages in its exports"
        );

        // Links follow the notebook's move, and the ones into the
        // manuscript still point where they did.
        let opening =
            fs::read_to_string(d.join("manuscript/01-part-one/01-chapter-one/01-opening.md"))
                .unwrap();
        assert!(opening.contains("[[characters/01-Wren]]"), "{opening}");
        let wren = fs::read_to_string(d.join("characters/01-Wren.md")).unwrap();
        assert!(
            wren.contains("[[manuscript/02-Part-Two/01-Chapter-Two/01-later]]"),
            "{wren}"
        );

        let p = Project::load(&d).unwrap();
        assert_eq!(p.meta.part_word(), "Part");
        assert!(
            !fs::read_to_string(d.join("novel.toml"))
                .unwrap()
                .contains("part_label"),
            "a book of parts needs no label written"
        );
        assert_eq!(p.total_words(), 5);
        assert!(upgrade(&d).unwrap().is_empty(), "it happens once");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_book_that_counts_in_acts_keeps_them() {
        let d = old_book("upgrade-acts");
        fs::write(
            d.join("novel.toml"),
            "title = \"Old\"\npart_label = \"Act\"\n",
        )
        .unwrap();
        upgrade(&d).unwrap();
        assert!(
            d.join("manuscript/01-part-one").exists(),
            "its own word was chosen; parts aren't touched"
        );
        fs::remove_dir_all(&d).unwrap();
    }

    /// 0.3.0–0.3.6 renamed a label-less book's parts to pages. It keeps
    /// them, and writes the word down so new ones are pages too.
    #[test]
    fn a_book_whose_parts_became_pages_keeps_counting_in_pages() {
        let d = temp_dir("upgrade-pages");
        let put = |rel: &str, text: &str| {
            let path = d.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        // With a table at its end: the word belongs above it, not inside.
        fs::write(
            d.join("novel.toml"),
            "title = \"Paged\"\n\n[ebook]\nlanguage = \"fr\"\n",
        )
        .unwrap();
        put("manuscript/01-Page-One/01-Chapter-One/01-a.md", "A.\n");
        put("manuscript/02-Page-Two/01-Chapter-Two/01-b.md", "B.\n");
        let done = upgrade(&d).unwrap();
        assert!(done.iter().any(|l| l.contains("pages")), "{done:?}");
        assert!(d.join("manuscript/01-Page-One").is_dir(), "nothing renamed");
        let toml = fs::read_to_string(d.join("novel.toml")).unwrap();
        assert!(toml.starts_with("title = \"Paged\"\n"), "{toml}");
        let p = Project::load(&d).unwrap();
        assert_eq!(p.meta.title, "Paged");
        assert_eq!(p.meta.part_word(), "Page");
        assert_eq!(p.meta.ebook.language, "fr", "the table is as it was");
        assert!(upgrade(&d).unwrap().is_empty(), "written once");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn r4_migrate_a_page_label_above_a_bom_prefixed_table() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let page = root.join("manuscript/01-Page-One/01-Chapter-One");
        fs::create_dir_all(&page).unwrap();
        fs::write(page.join("01-a.md"), "Words.\n").unwrap();
        let settings = root.join("novel.toml");
        fs::write(&settings, "\u{feff}[ebook]\nlanguage = 'fr'\n").unwrap();
        upgrade(root).unwrap();
        let p = Project::load(root).unwrap();
        assert_eq!(p.meta.part_word(), "Page");
        assert_eq!(p.meta.ebook.language, "fr");
        assert!(
            fs::read_to_string(settings)
                .unwrap()
                .starts_with('\u{feff}')
        );
    }

    #[test]
    fn a_scene_finds_the_chapter_that_came_back_under_another_name() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let rain = root.join("manuscript/01-Rain");
        let scene = |name: &str| {
            fs::create_dir_all(&rain).unwrap();
            fs::write(rain.join(name), name).unwrap();
            rain.join(name)
        };
        // A scene goes, then its chapter. Another chapter gets the same name, and loses one too.
        scene("02-Lamp.md");
        let ferry = trash(root, &scene("01-Ferry.md")).unwrap();
        let old = trash(root, &rain).unwrap();
        scene("02-Coal.md");
        let other = trash(root, &scene("01-Other.md")).unwrap();

        // The one that comes back is the first again, and the newer one makes room.
        let back = restore(root, &old).unwrap();
        assert!(back.join("02-Lamp.md").is_file());
        let newer = root.join("manuscript/02-Rain");
        assert!(newer.join("02-Coal.md").is_file());
        assert_eq!(restore(root, &other).unwrap().parent(), Some(&*newer));
        assert_eq!(restore(root, &ferry).unwrap().parent(), Some(&*back));
    }

    #[test]
    fn a_scene_of_a_deleted_chapter_does_not_follow_a_newer_one_with_its_name() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let rain = root.join("manuscript/01-Rain");
        let scene = |name: &str| {
            fs::create_dir_all(&rain).unwrap();
            fs::write(rain.join(name), name).unwrap();
            rain.join(name)
        };
        scene("02-Lamp.md");
        let ferry = trash(root, &scene("01-Ferry.md")).unwrap();
        let old = trash(root, &rain).unwrap();
        scene("02-Coal.md");
        let other = trash(root, &scene("01-Other.md")).unwrap();
        let hail = root.join("manuscript/01-Hail");
        apply_moves(root, &[(rain.clone(), hail.clone())], false).unwrap();

        assert_eq!(restore(root, &other).unwrap().parent(), Some(&*hail));
        let back = restore(root, &old).unwrap();
        assert!(back.join("02-Lamp.md").is_file());
        assert_eq!(restore(root, &ferry).unwrap().parent(), Some(&*back));
    }

    #[test]
    fn a_scene_of_a_deleted_chapter_follows_the_part_they_were_in() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let part = root.join("manuscript/01-Coast");
        let rain = part.join("01-Rain");
        fs::create_dir_all(part.join("02-Hail")).unwrap();
        fs::create_dir_all(&rain).unwrap();
        fs::write(rain.join("01-Ferry.md"), "Ferry").unwrap();
        fs::write(part.join("02-Hail/01-Lamp.md"), "Lamp").unwrap();
        let ferry = trash(root, &rain.join("01-Ferry.md")).unwrap();
        trash(root, &rain).unwrap();
        let new = root.join("manuscript/02-Coast");
        apply_moves(root, &[(part.clone(), new.clone())], false).unwrap();
        let back = restore(root, &ferry).unwrap();
        assert_eq!(back, new.join("01-Rain/01-Ferry.md"));
        assert!(!part.exists());
    }

    /// Three chapters had the same place, one after the other. Each lost a
    /// scene before it went.
    #[test]
    fn scenes_find_the_right_one_of_three_chapters_with_one_name() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let rain = root.join("manuscript/01-Rain");
        let gone = ["Ferry", "Coal", "Salt"].map(|name| {
            fs::create_dir_all(&rain).unwrap();
            fs::write(rain.join("01-Cut.md"), format!("{name} was cut")).unwrap();
            fs::write(rain.join("02-Kept.md"), format!("{name} was kept")).unwrap();
            let scene = trash(root, &rain.join("01-Cut.md")).unwrap();
            (name, scene, trash(root, &rain).unwrap())
        });
        for (name, scene, chapter) in gone {
            let chapter = restore(root, &chapter).unwrap();
            let scene = restore(root, &scene).unwrap();
            let chapter = scene.parent().filter(|at| *at == chapter).unwrap();
            let kept = fs::read_to_string(chapter.join("02-Kept.md")).unwrap();
            assert_eq!(kept, format!("{name} was kept"));
        }
    }

    /// The scene is gone, and the copy changes in the instant before it takes
    /// its place. Nobody has read those words yet.
    #[test]
    fn a_copy_that_changes_after_it_was_compared_stays_where_it_is() {
        for how in [Settle::TakeCopy, Settle::KeepOriginal, Settle::KeepBoth] {
            let d = tempfile::tempdir().unwrap();
            let root = d.path().canonicalize().unwrap();
            let scene = root.join("Scene.md");
            let copy = root.join("Scene (conflicted copy).md");
            fs::write(&copy, "The lamp.").unwrap();
            let shown = Fingerprint::read(&copy);
            AFTER_COMPARED.set(Some(|copy| fs::write(copy, "The candle.").unwrap()));
            let done = settle_compared(&root, &copy, how, None, shown);
            // As a scene of its own it takes nobody's place, whatever it says.
            if let (Settle::KeepBoth, Ok(done)) = (how, &done) {
                let kept = done.kept.as_ref().unwrap();
                assert_eq!(fs::read_to_string(kept).unwrap(), "The candle.");
                continue;
            }
            assert!(done.is_err(), "{how:?}");
            assert_eq!(fs::read_to_string(&copy).unwrap(), "The candle.", "{how:?}");
            assert!(!scene.exists(), "{how:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn r8_a_scene_deleted_while_a_folder_moves_keeps_its_home() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let old = root.join("manuscript/01-One");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("01-Ash.md"), "Ash.").unwrap();
        fs::write(old.join("02-Birch.md"), "Birch.").unwrap();
        let ash = trash(root, &old.join("01-Ash.md")).unwrap();
        BEFORE_SETTLED.set(Some(|trash| {
            let last = read_origins(trash).last;
            queue_origins(trash, last, "02-Elm.md\tmanuscript/02-Two/02-Elm.md\n").unwrap();
        }));
        let now = root.join("manuscript/03-Three");
        apply_moves(root, &[(old, now)], false).unwrap();
        let origins = read_origins(&trash_dir(root)).text;
        let home = |name: &str| {
            let all = origins.lines().rev().filter_map(|l| l.split_once('\t'));
            let mut its = all.filter(|(n, _)| *n == name).map(|(_, home)| home);
            its.next().map(str::to_owned)
        };
        let name = ash.file_name().unwrap().to_str().unwrap();
        assert_eq!(home(name).as_deref(), Some("manuscript/03-Three/01-Ash.md"));
        assert_eq!(
            home("02-Elm.md").as_deref(),
            Some("manuscript/02-Two/02-Elm.md"),
            "{origins}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn r6_tree_checks_ignore_the_same_linked_trash_as_loading() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let other = dir.path().join("elsewhere");
        fs::create_dir_all(root.join("manuscript")).unwrap();
        fs::create_dir_all(other.join("trash")).unwrap();
        fs::write(other.join("trash/01.md"), "Other words.").unwrap();
        std::os::unix::fs::symlink(&other, root.join(".grimoire")).unwrap();
        assert!(!Project::load(&root).unwrap().tree_is_stale());
    }

    #[cfg(unix)]
    #[test]
    fn r4_a_reloaded_empty_scene_can_become_editable_again() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let file = root.join("manuscript/01.md");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "Words still here.\n").unwrap();
        let mut old = Project::load(root).unwrap();
        let scene = |p: &Project| p.nodes.iter().position(|n| n.path == file).unwrap();
        let i = scene(&old);
        fs::write(&file, "").unwrap();
        assert!(matches!(
            old.check_disk(i, true).unwrap(),
            DiskChange::Unavailable(_)
        ));
        let mode = fs::metadata(&file).unwrap().permissions();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read(&file).is_ok() {
            fs::set_permissions(&file, mode).unwrap();
            return;
        }
        let mut next = Project::load(root).unwrap();
        let i = scene(&next);
        assert!(next.nodes[i].read_only);
        old.hand_over(&mut next);
        fs::set_permissions(&file, mode).unwrap();
        fs::write(&file, "Words still here.\n").unwrap();
        assert_eq!(next.check_disk(i, true).unwrap(), DiskChange::Available);
        assert!(!next.nodes[i].read_only);
        assert!(next.nodes[i].body.contains("Words still here."));
    }

    #[test]
    fn words_taken_out_just_before_a_reload_are_in_the_history() {
        crate::sessions::tests::own_data();
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        let file = root.join("manuscript/01.md");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "One two three four.\n").unwrap();
        let old = Project::load(&root).unwrap();
        fs::write(&file, "One two four.\n").unwrap();
        let mut next = Project::load(&root).unwrap();
        old.hand_over(&mut next);
        let kept: Vec<_> = (history::versions(&root, &file).into_iter())
            .map(|v| v.text)
            .collect();
        assert_eq!(kept, ["One two three four.\n"]);
    }

    /// Nobody looked at the file between the two, as when a sync reads the
    /// project again.
    #[test]
    fn a_scene_emptied_just_before_a_reload_keeps_its_words() {
        crate::sessions::tests::own_data();
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        let file = root.join("manuscript/01.md");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "One two three.\n").unwrap();
        let old = Project::load(&root).unwrap();
        fs::write(&file, "").unwrap();
        let mut next = Project::load(&root).unwrap();
        old.hand_over(&mut next);
        let scene = next.nodes.iter().find(|n| n.path == file).unwrap();
        assert!(scene.body.contains("One two three."));
        assert_eq!(scene.disk.unavailable, Some(Unavailable::empty()));
        let kept = history::versions(&root, &file);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].text, "One two three.\n");
    }

    #[test]
    fn words_taken_out_of_a_link_before_a_reload_are_in_the_history() {
        crate::sessions::tests::own_data();
        for (was, now, kept) in [
            ("[[Wren|the old harbour]]", "[[Wren|harbour]]", true),
            ("[[Wren|harbour]]", "[[Wren Hill|harbour]]", false),
            // Without words of its own a link shows the name.
            ("[[Wren]]", "[[Hale]]", true),
        ] {
            let d = tempfile::tempdir().unwrap();
            let root = d.path().canonicalize().unwrap();
            let file = root.join("manuscript/01.md");
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, format!("To {was}.\n")).unwrap();
            let old = Project::load(&root).unwrap();
            fs::write(&file, format!("To {now}.\n")).unwrap();
            let mut next = Project::load(&root).unwrap();
            old.hand_over(&mut next);
            assert_eq!(!history::versions(&root, &file).is_empty(), kept, "{now}");
        }
    }

    /// The same for a scene that was emptied: its words go into the history as
    /// soon as they fit, though nothing changed in its file since.
    #[test]
    fn words_of_an_emptied_scene_are_kept_once_there_is_room() {
        crate::sessions::tests::own_data();
        for reload in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let root = d.path().canonicalize().unwrap();
            let file = root.join("manuscript/01.md");
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, "One two three.\n").unwrap();
            let mut p = Project::load(&root).unwrap();
            let i = scene_idx(&p, &file);
            fs::write(&file, "").unwrap();
            let full = atomic::drive::that_cant(atomic::drive::Cant {
                room: true,
                ..Default::default()
            });
            let empty = DiskChange::Unavailable(Unavailable::empty());
            assert_eq!(p.check_disk(i, true).unwrap(), empty);
            assert!(history::versions(&root, &file).is_empty(), "{reload}");
            drop(full);
            if reload {
                let mut next = Project::load(&root).unwrap();
                p.hand_over(&mut next);
                p = next;
            } else {
                assert_eq!(p.check_disk(i, false).unwrap(), DiskChange::Same);
            }
            // Looking again keeps nothing twice.
            assert_eq!(p.check_disk(i, false).unwrap(), DiskChange::Same);
            let kept: Vec<_> = (history::versions(&root, &file).into_iter())
                .map(|v| v.text)
                .collect();
            assert_eq!(kept, ["One two three.\n"], "{reload}");
        }
    }

    /// Another program took words out of a scene, and the disk is full. Here is
    /// the only place where they still are.
    #[test]
    fn words_taken_out_stay_until_there_is_room_to_keep_them() {
        crate::sessions::tests::own_data();
        for reload in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let root = d.path().canonicalize().unwrap();
            let file = root.join("manuscript/01.md");
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, "One two three four.\n").unwrap();
            let mut p = Project::load(&root).unwrap();
            let i = scene_idx(&p, &file);
            fs::write(&file, "One two.\n").unwrap();
            let full = atomic::drive::that_cant(atomic::drive::Cant {
                room: true,
                ..Default::default()
            });
            if reload {
                let mut next = Project::load(&root).unwrap();
                p.hand_over(&mut next);
                p = next;
            }
            let _ = p.check_disk(i, true).unwrap();
            assert_eq!(p.nodes[i].body, "One two three four.\n", "{reload}");
            assert!(p.nodes[i].disk.unavailable.is_some(), "never saved over");
            drop(full);
            assert_eq!(p.check_disk(i, true).unwrap(), DiskChange::Available);
            assert_eq!(p.nodes[i].body, "One two.\n");
            let kept: Vec<_> = (history::versions(&root, &file).into_iter())
                .map(|v| v.text)
                .collect();
            assert_eq!(kept, ["One two three four.\n"], "{reload}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn r4_a_full_disk_leaves_no_partial_move_and_keeps_the_original() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let ms = root.join("manuscript");
        fs::create_dir(&ms).unwrap();
        let from = ms.join("01-Mine.md");
        let to = ms.join("02-Away.md");
        fs::write(&from, "Original words.").unwrap();
        let _drive = atomic::drive::that_cant(atomic::drive::Cant {
            claim: true,
            link: true,
            ..Default::default()
        });
        atomic::drive::FILL_AT.replace(Some(to.clone()));
        assert!(apply_moves(root, &[(from.clone(), to.clone())], false).is_err());
        assert_eq!(fs::read(&from).unwrap(), b"Original words.");
        // Half a scene in the new place would be taken for the scene, and it
        // would be in the way of the next try.
        assert!(!to.exists());
        assert_eq!(fs::read_dir(&ms).unwrap().count(), 1);
        apply_moves(root, &[(from.clone(), to.clone())], false).unwrap();
        assert_eq!(fs::read(&to).unwrap(), b"Original words.");
    }

    #[cfg(unix)]
    #[test]
    fn r4_a_move_rollback_keeps_a_new_file_in_the_old_place() {
        fn compete(to: &Path) {
            if to.file_name().unwrap() != "04-Done.md" {
                atomic::drive::when_claimed(compete);
                return;
            }
            fs::write(to.with_file_name("01-Mine.md"), "New words.").unwrap();
            let other = to.with_extension("incoming");
            fs::write(&other, "Other words.").unwrap();
            fs::rename(other, to).unwrap();
        }
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let ms = root.join("manuscript");
        fs::create_dir(&ms).unwrap();
        let one = ms.join("01-Mine.md");
        let two = ms.join("02-Two.md");
        let three = ms.join("03-Done.md");
        let four = ms.join("04-Done.md");
        fs::write(&one, "Original words.").unwrap();
        fs::write(&two, "Second scene.").unwrap();
        let _drive = atomic::drive::that_cant(atomic::drive::Cant {
            claim: true,
            ..Default::default()
        });
        atomic::drive::when_claimed(compete);
        let result = apply_moves(
            root,
            &[(one.clone(), three), (two.clone(), four.clone())],
            false,
        );
        let error = format!("{:#}", result.unwrap_err());
        assert_eq!(fs::read(&one).unwrap(), b"New words.");
        assert_eq!(fs::read(&two).unwrap(), b"Second scene.");
        assert_eq!(fs::read(&four).unwrap(), b"Other words.");
        let waiting = find_stranded(root);
        assert_eq!(waiting.len(), 1);
        assert_eq!(fs::read(&waiting[0]).unwrap(), b"Original words.");
        assert!(error.contains(&*waiting[0].to_string_lossy()));
        let restored = restore_stranded(root);
        assert_eq!(restored.len(), 1);
        assert_eq!(fs::read(&restored[0]).unwrap(), b"Original words.");
        assert_eq!(fs::read(&one).unwrap(), b"New words.");
    }

    /// The editor shows Markdown as typed, so the guide a new book opens on
    /// has no emphasis marks or code quotes in it.
    #[test]
    fn the_novel_format_guide_reads_as_plain_prose() {
        assert!(starter::NOVEL_FORMAT.starts_with("---\ntitle: \"Project Format\"\n---\n"));
        let body = starter::NOVEL_FORMAT.split("---\n").nth(2).unwrap();
        assert_eq!(
            body.trim_start().lines().next(),
            Some(
                "How this project is laid out. Every section of the tree folds: Enter or Space \
                 opens and closes one. Esc opens the menu, from anywhere."
            )
        );
        assert!(!body.contains("**") && !body.contains('`'), "{body}");
        assert!(body.contains("parts hold chapters"), "{body}");
    }

    #[test]
    fn a_page_folder_is_named_as_one() {
        let is = |n: &str| is_page_folder(Path::new(n));
        assert!(is("02-Page-Two") && is("01-page-one") && is("PAGE III"));
        assert!(!is("03-Pageant") && !is("01-Part-One") && !is("04-Chapter-One"));
    }

    #[test]
    fn the_trash_is_in_the_tree_from_the_start_and_counts_for_nothing() {
        let d = temp_dir("trash-shown");
        scaffold(&d).unwrap();
        let scene = Project::load(&d)
            .unwrap()
            .nodes
            .iter()
            .find(|n| n.kind == Kind::Scene)
            .map(|n| n.path.clone())
            .unwrap();
        fs::write(&scene, "---\ntitle: \"Scene One\"\n---\n\nOne two three.\n").unwrap();
        trash(&d, &scene).unwrap();

        let p = Project::load(&d).unwrap();
        assert!(
            p.nodes
                .iter()
                .any(|n| n.kind == Kind::Category && n.title == "Trash"),
            "the section shows"
        );
        let gone = p
            .nodes
            .iter()
            .position(|n| n.title.contains("Scene One") && n.path.starts_with(trash_dir(&d)))
            .expect("the deleted scene is listed under it");
        assert!(p.in_trash(gone));
        assert!(!p.nodes[gone].in_manuscript);
        assert_eq!(
            p.total_words(),
            0,
            "trashed words don't count toward the draft"
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_spelled_out_chapter_keeps_its_hyphen_but_a_title_keeps_its_spaces() {
        assert_eq!(
            display_title(Path::new("07-Chapter-Twenty-Seven"), None),
            "Chapter Twenty-Seven"
        );
        assert_eq!(
            display_title(Path::new("01-the-archive.md"), None),
            "The Archive"
        );
        assert_eq!(display_title(Path::new("03-Act-Three"), None), "Act Three");
    }

    #[test]
    fn renaming_keeps_the_number_and_rewrites_the_title() {
        let d = temp_dir("rename");
        let scene = create(&d, "Opening", false).unwrap();
        let to = rename(&scene, "The Gravel Road").unwrap();
        assert_eq!(to.file_name().unwrap(), "01-The-Gravel-Road.md");
        assert!(!scene.exists());
        let raw = fs::read_to_string(&to).unwrap();
        let (front, body) = split_frontmatter(&raw);
        assert_eq!(display_title(&to, front.as_deref()), "The Gravel Road");
        assert!(
            front.unwrap().contains("status: draft"),
            "the rest of the frontmatter stays"
        );
        assert!(body.is_empty());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn renaming_a_folder_carries_everything_inside_it() {
        let d = temp_dir("rename-folder");
        let part = create(&d, "Part One", true).unwrap();
        create(&part, "Opening", false).unwrap();
        let to = rename(&part, "Act One").unwrap();
        assert_eq!(to.file_name().unwrap(), "01-Act-One");
        assert!(to.join("01-Opening.md").exists());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn renaming_to_the_name_it_already_has_is_not_an_error() {
        let d = temp_dir("rename-same");
        let scene = create(&d, "Opening", false).unwrap();
        assert_eq!(rename(&scene, "Opening").unwrap(), scene);
        assert!(rename(&scene, "   ").is_err(), "a blank name is refused");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn deleting_moves_it_to_the_trash_rather_than_destroying_it() {
        let d = temp_dir("trash");
        let scene = create(&d, "Cut This", false).unwrap();
        let gone = trash(&d, &scene).unwrap();
        assert!(!scene.exists());
        assert!(gone.exists(), "it's still on disk");
        assert!(gone.starts_with(d.join(".grimoire/trash")));
        fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_move_that_fails_halfway_puts_everything_back() {
        use std::os::unix::fs::PermissionsExt;
        let d = temp_dir("rollback");
        let (src, locked) = (d.join("src"), d.join("locked"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&locked).unwrap();
        fs::write(src.join("01-A.md"), "scene a").unwrap();
        fs::write(src.join("02-B.md"), "scene b").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
        let renames = vec![
            (src.join("01-A.md"), src.join("03-A.md")),
            (src.join("02-B.md"), locked.join("new").join("01-B.md")),
        ];
        let result = rename_all(&renames);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(result.is_err(), "the locked folder refuses");
        assert_eq!(fs::read_to_string(src.join("01-A.md")).unwrap(), "scene a");
        assert_eq!(fs::read_to_string(src.join("02-B.md")).unwrap(), "scene b");
        assert!(
            !src.join("03-A.md").exists(),
            "the half that landed went back"
        );
        let left: Vec<String> = fs::read_dir(&src)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .filter(|n| n.starts_with(MOVING))
            .collect();
        assert!(
            left.is_empty(),
            "nothing hidden under a temporary name: {left:?}"
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn what_a_cut_short_move_left_hidden_comes_back() {
        let d = temp_dir("stranded");
        let ch = d.join("manuscript/01-Act-One/01-Chapter-One");
        fs::create_dir_all(&ch).unwrap();
        // A crash between the passes: one scene still under its moving name.
        fs::write(
            ch.join(".grimoire-moving-0-4000000-02-Low-Tide.md"),
            "the tide",
        )
        .unwrap();
        // Its old name has since been taken by something else.
        fs::write(
            ch.join(".grimoire-moving-1-4000000-01-Gravel.md"),
            "gravel, hidden",
        )
        .unwrap();
        fs::write(ch.join("01-Gravel.md"), "gravel, visible").unwrap();
        // The old form, from before names rode along.
        fs::write(ch.join(".grimoire-moving-2-4000000"), "nameless").unwrap();
        let back = restore_stranded(&d);
        assert_eq!(back.len(), 3, "{back:?}");
        assert_eq!(
            fs::read_to_string(ch.join("02-Low-Tide.md")).unwrap(),
            "the tide"
        );
        assert_eq!(
            fs::read_to_string(ch.join("01-Gravel.md")).unwrap(),
            "gravel, visible"
        );
        assert_eq!(
            fs::read_to_string(ch.join("01-Gravel-recovered.md")).unwrap(),
            "gravel, hidden"
        );
        assert_eq!(
            fs::read_to_string(ch.join("Recovered-2-4000000.md")).unwrap(),
            "nameless"
        );
        let p = Project::load(&d).unwrap();
        assert!(
            p.nodes.iter().any(|n| n.path == ch.join("02-Low-Tide.md")),
            "it's in the tree"
        );
        fs::remove_dir_all(&d).unwrap();
    }

    /// On a drive with locks the lock says so. On one without, the number of
    /// the program that's moving it does.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_move_another_grimoire_is_making_right_now_is_left_alone() {
        let d = temp_dir("stranded-live");
        fs::create_dir_all(d.join("manuscript")).unwrap();
        let _back = drive::that_cant(drive::Cant {
            lock: true,
            ..drive::Cant::default()
        });
        // pid 1 is always running.
        fs::write(d.join(".grimoire-moving-0-1-01-Busy.md"), "mid-move").unwrap();
        assert!(restore_stranded(&d).is_empty());
        assert!(d.join(".grimoire-moving-0-1-01-Busy.md").exists());
        assert!(d.join(".grimoire/outline.lock").exists());
        fs::remove_dir_all(&d).unwrap();
    }

    /// The number of a program that's gone is soon some other program's.
    /// Holding the book's lock is proof enough that no move is under way.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_scene_comes_back_when_another_program_has_the_old_number() {
        let d = temp_dir("stranded-number");
        fs::create_dir(d.join("manuscript")).unwrap();
        fs::write(d.join(".grimoire-moving-0-1-01-Gone.md"), "my words").unwrap();
        assert_eq!(restore_stranded(&d), [d.join("01-Gone.md")]);
        assert_eq!(
            fs::read_to_string(d.join("01-Gone.md")).unwrap(),
            "my words"
        );
    }

    /// A laptop can have another name on every network. What it left hidden
    /// under the old one isn't hidden for good.
    #[test]
    fn a_scene_from_a_computer_with_another_name_comes_back_after_a_day() {
        let d = temp_dir("stranded-renamed");
        fs::create_dir(d.join("manuscript")).unwrap();
        let hidden = d.join(".grimoire-moving-0-1~AIR_AT_HOME-01-Gone.md");
        fs::write(&hidden, "my words").unwrap();
        let hours =
            |h: u64| std::time::SystemTime::now() + std::time::Duration::from_secs(h * 3600);
        assert!(restore_stranded_at(&d, hours(1)).is_empty());
        assert!(hidden.exists(), "that computer may still be at it");
        assert_eq!(restore_stranded_at(&d, hours(25)), [d.join("01-Gone.md")]);
        assert_eq!(
            fs::read_to_string(d.join("01-Gone.md")).unwrap(),
            "my words"
        );
    }

    /// Some network drives have no locks. That's no reason to say another
    /// window is busy with the book.
    #[test]
    fn a_book_on_a_drive_without_locks_can_be_rearranged() {
        let d = temp_dir("no-locks");
        let (a, b) = (d.join("01-One.md"), d.join("02-Two.md"));
        fs::write(&a, "one").unwrap();
        fs::write(&b, "two").unwrap();
        let _back = drive::that_cant(drive::Cant {
            lock: true,
            ..drive::Cant::default()
        });
        rename_all(&[(a.clone(), b.clone()), (b.clone(), a.clone())]).unwrap();
        assert_eq!(fs::read_to_string(&a).unwrap(), "two");
        assert_eq!(fs::read_to_string(&b).unwrap(), "one");
    }

    /// A file that another program (a sync app, say) puts in the way after the
    /// tree was read is never written over.
    #[test]
    fn a_move_never_lands_on_another_file() {
        for plain in [false, true] {
            let d = temp_dir(if plain {
                "in-the-way-plain"
            } else {
                "in-the-way"
            });
            let _back = drive::that_cant(drive::Cant {
                claim: plain,
                link: plain,
                ..drive::Cant::default()
            });
            let (a, b, c) = (
                d.join("01-One.md"),
                d.join("02-Two.md"),
                d.join("03-Three.md"),
            );
            fs::write(&a, "one").unwrap();
            fs::write(&b, "two").unwrap();
            fs::write(&c, "from the phone").unwrap();
            let e = rename_all(&[(a.clone(), b.clone()), (b.clone(), c.clone())]).unwrap_err();
            assert_eq!(fs::read_to_string(&a).unwrap(), "one");
            assert_eq!(fs::read_to_string(&b).unwrap(), "two");
            assert_eq!(fs::read_to_string(&c).unwrap(), "from the phone");
            assert_eq!(
                short_reason(&e),
                "there's already something called 03-Three.md there"
            );
            let mut names: Vec<String> = fs::read_dir(&d)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
                .filter(|n| n != ".grimoire")
                .collect();
            names.sort();
            assert_eq!(names, ["01-One.md", "02-Two.md", "03-Three.md"]);
        }
    }

    /// Another program can give a scene any name the disk takes.
    #[test]
    fn a_scene_with_the_longest_name_moves_and_comes_back_from_the_trash() {
        let d = temp_dir("longest");
        let ch = d.join("manuscript");
        fs::create_dir_all(&ch).unwrap();
        // 252 bytes and ".md": the most a name can be on nearly every disk.
        let long = format!("01-{}.md", "é".repeat(124) + "e");
        assert_eq!(long.len(), 255);
        let (a, b) = (ch.join(&long), ch.join(long.replacen("01", "02", 1)));
        fs::write(&a, "words").unwrap();
        rename_all(&[(a.clone(), b.clone())]).unwrap();
        assert_eq!(fs::read_to_string(&b).unwrap(), "words");
        let went = trash(&d, &b).unwrap();
        assert!(!b.exists());
        assert_eq!(fs::read_to_string(&went).unwrap(), "words");
        assert_eq!(
            went.extension().unwrap(),
            "md",
            "still a scene in the Trash"
        );
        assert_eq!(restore(&d, &went).unwrap(), b, "back under its own name");
        assert_eq!(fs::read_to_string(&b).unwrap(), "words");
    }

    #[test]
    fn two_deletes_of_the_same_name_in_one_second_both_stay_in_the_trash() {
        let d = temp_dir("trash-same-name");
        let (a, b) = (d.join("one"), d.join("two"));
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(a.join("01-Scene-One.md"), "the first chapter's words").unwrap();
        fs::write(b.join("01-Scene-One.md"), "the second chapter's words").unwrap();
        let first = trash(&d, &a.join("01-Scene-One.md")).unwrap();
        let second = trash(&d, &b.join("01-Scene-One.md")).unwrap();
        assert_ne!(first, second);
        assert_eq!(
            fs::read_to_string(&first).unwrap(),
            "the first chapter's words"
        );
        assert_eq!(
            fs::read_to_string(&second).unwrap(),
            "the second chapter's words"
        );
        fs::remove_dir_all(&d).unwrap();
    }

    fn names_in(dir: &Path) -> Vec<String> {
        tree_entries(dir)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
            .collect()
    }

    fn move_book(tag: &str) -> PathBuf {
        let d = temp_dir(tag);
        let ch = |a: &str, c: &str| d.join("manuscript").join(a).join(c);
        for (a, c, scenes) in [
            (
                "01-Act-One",
                "01-Chapter-One",
                vec!["01-Gravel.md", "02-Low-Tide.md"],
            ),
            (
                "01-Act-One",
                "02-Chapter-Two",
                vec!["01-Ashfall.md", "02-The-Crossing.md"],
            ),
            ("02-Act-Two", "03-Chapter-Three", vec!["01-Lantern.md"]),
        ] {
            fs::create_dir_all(ch(a, c)).unwrap();
            for s in scenes {
                fs::write(
                    ch(a, c).join(s),
                    format!("---\ntitle: {s}\n---\n\nwords of {s}\n"),
                )
                .unwrap();
            }
        }
        fs::create_dir_all(d.join("notes/01-Characters")).unwrap();
        fs::write(
            d.join("notes/01-Characters/01-Wren.md"),
            "See [[02-Low-Tide]], [[manuscript/01-Act-One/01-Chapter-One/01-Gravel|the lot]] and [[01-Act-One/02-Chapter-Two/01-Ashfall#Bells]].\n",
        )
        .unwrap();
        d
    }

    #[test]
    fn moving_within_a_chapter_swaps_numbers_and_follows_links() {
        let d = move_book("move-swap");
        let ch1 = d.join("manuscript/01-Act-One/01-Chapter-One");
        let m = move_item(&d, &ch1.join("02-Low-Tide.md"), true).unwrap();
        assert_eq!(names_in(&ch1), ["01-Low-Tide.md", "02-Gravel.md"]);
        assert_eq!(m.target, ch1.join("01-Low-Tide.md"));
        assert_eq!(m.renames.len(), 2, "only the two that swapped");
        assert!(
            fs::read_to_string(ch1.join("01-Low-Tide.md"))
                .unwrap()
                .contains("words of 02-Low-Tide.md"),
            "content travels with the name"
        );
        let note = fs::read_to_string(d.join("notes/01-Characters/01-Wren.md")).unwrap();
        assert!(note.contains("[[01-Low-Tide]]"));
        assert!(note.contains("[[manuscript/01-Act-One/01-Chapter-One/02-Gravel|the lot]]"));
        assert_eq!(m.links, 1);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_top_scene_moving_up_goes_to_the_end_of_the_previous_chapter() {
        let d = move_book("move-up-cross");
        let ch1 = d.join("manuscript/01-Act-One/01-Chapter-One");
        let ch2 = d.join("manuscript/01-Act-One/02-Chapter-Two");
        move_item(&d, &ch2.join("01-Ashfall.md"), true).unwrap();
        assert_eq!(
            names_in(&ch1),
            ["01-Gravel.md", "02-Low-Tide.md", "03-Ashfall.md"]
        );
        assert_eq!(
            names_in(&ch2),
            ["02-The-Crossing.md"],
            "the gap is left; nothing else renamed"
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_bottom_scene_moving_down_goes_to_the_start_of_the_next_chapter_across_acts() {
        let d = move_book("move-down-cross");
        let ch2 = d.join("manuscript/01-Act-One/02-Chapter-Two");
        let ch3 = d.join("manuscript/02-Act-Two/03-Chapter-Three");
        let m = move_item(&d, &ch2.join("02-The-Crossing.md"), false).unwrap();
        assert_eq!(
            names_in(&ch3),
            ["01-The-Crossing.md", "02-Lantern.md"],
            "the first there shifts along to make room"
        );
        assert_eq!(m.target, ch3.join("01-The-Crossing.md"));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_chapter_moves_between_acts_and_links_through_it_follow() {
        let d = move_book("move-chapter");
        let act1 = d.join("manuscript/01-Act-One");
        let act2 = d.join("manuscript/02-Act-Two");
        move_item(&d, &act1.join("02-Chapter-Two"), false).unwrap();
        assert_eq!(names_in(&act1), ["01-Chapter-One"]);
        assert_eq!(names_in(&act2), ["02-Chapter-Two", "03-Chapter-Three"]);
        assert!(
            act2.join("02-Chapter-Two/01-Ashfall.md").exists(),
            "scenes travel inside"
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn nothing_moves_past_the_ends() {
        let d = move_book("move-ends");
        assert!(move_item(&d, &d.join("manuscript/01-Act-One"), true).is_err());
        assert!(
            move_item(
                &d,
                &d.join("manuscript/02-Act-Two/03-Chapter-Three/01-Lantern.md"),
                false
            )
            .is_err()
        );
        assert!(move_item(&d, &d.join("manuscript"), true).is_err());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_move_can_be_taken_back_and_done_again_with_its_links() {
        let d = move_book("move-undo");
        let ch1 = d.join("manuscript/01-Act-One/01-Chapter-One");
        let m = move_item(&d, &ch1.join("02-Low-Tide.md"), true).unwrap();
        let back: Vec<(PathBuf, PathBuf)> = m
            .renames
            .iter()
            .map(|(f, t)| (t.clone(), f.clone()))
            .collect();
        apply_moves(&d, &back, true).unwrap();
        assert_eq!(names_in(&ch1), ["01-Gravel.md", "02-Low-Tide.md"]);
        let note = fs::read_to_string(d.join("notes/01-Characters/01-Wren.md")).unwrap();
        assert!(
            note.contains("[[02-Low-Tide]]"),
            "links follow it back: {note}"
        );
        apply_moves(&d, &m.renames, true).unwrap();
        assert_eq!(names_in(&ch1), ["01-Low-Tide.md", "02-Gravel.md"]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_delete_comes_back_out_of_the_trash_unless_its_place_is_taken() {
        let d = temp_dir("untrash");
        let scene = create(&d, "Cut This", false).unwrap();
        let gone = trash(&d, &scene).unwrap();
        apply_moves(&d, &[(gone.clone(), scene.clone())], false).unwrap();
        assert!(scene.exists() && !gone.exists());

        let gone = trash(&d, &scene).unwrap();
        fs::write(&scene, "something new in its place").unwrap();
        assert!(
            apply_moves(&d, &[(gone.clone(), scene.clone())], false).is_err(),
            "never overwrites"
        );
        assert!(gone.exists(), "and touches nothing when it refuses");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_note_without_a_number_gets_one_so_it_can_move() {
        let d = temp_dir("move-unnumbered");
        let chars = d.join("characters");
        fs::create_dir_all(&chars).unwrap();
        fs::write(chars.join("ann.md"), "Ann.\n").unwrap();
        fs::write(chars.join("bo.md"), "Bo, see [[ann]].\n").unwrap();
        let m = move_item(&d, &chars.join("bo.md"), true).unwrap();
        assert_eq!(names_in(&chars), ["01-bo.md", "02-ann.md"]);
        assert_eq!(
            fs::read_to_string(chars.join("01-bo.md")).unwrap(),
            "Bo, see [[02-ann]].\n"
        );
        // Undo is one set of moves back to the original names.
        let back: Vec<(PathBuf, PathBuf)> = m
            .renames
            .iter()
            .map(|(f, t)| (t.clone(), f.clone()))
            .collect();
        apply_moves(&d, &back, true).unwrap();
        assert_eq!(names_in(&chars), ["ann.md", "bo.md"]);
        assert_eq!(
            fs::read_to_string(chars.join("bo.md")).unwrap(),
            "Bo, see [[ann]].\n"
        );
        // A lone note with nowhere to go is left exactly as it was.
        fs::create_dir_all(d.join("places")).unwrap();
        fs::write(d.join("places/harbour.md"), "Salt.\n").unwrap();
        assert!(move_item(&d, &d.join("places/harbour.md"), true).is_err());
        assert_eq!(names_in(&d.join("places")), ["harbour.md"]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn sections_keep_the_order_they_are_given_with_the_trash_last() {
        let d = temp_dir("section-order");
        scaffold(&d).unwrap();
        let order = [Area::Characters, Area::Trash, Area::Manuscript];
        save_section_order(&d, &order).unwrap();
        let toml = fs::read_to_string(d.join("project.toml")).unwrap();
        assert!(
            toml.contains("part_label = \"Part\""),
            "the rest of project.toml stays"
        );
        let p = Project::load(&d).unwrap();
        let areas: Vec<Area> = p.roots.iter().map(|&r| p.nodes[r].area).collect();
        assert_eq!(&areas[..2], [Area::Characters, Area::Manuscript]);
        assert_eq!(areas.last(), Some(&Area::Trash));
        assert_eq!(areas.len(), Area::ALL.len());
        save_section_order(&d, &Area::ALL).unwrap();
        assert_eq!(
            fs::read_to_string(d.join("project.toml"))
                .unwrap()
                .matches("sections =")
                .count(),
            1
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn swapping_two_scenes_with_the_same_title_does_not_collide() {
        let d = temp_dir("move-same");
        fs::write(d.join("01-Scene.md"), "first").unwrap();
        fs::write(d.join("02-Scene.md"), "second").unwrap();
        let m = move_item(&d, &d.join("02-Scene.md"), true).unwrap();
        assert_eq!(fs::read_to_string(d.join("01-Scene.md")).unwrap(), "second");
        assert_eq!(fs::read_to_string(d.join("02-Scene.md")).unwrap(), "first");
        assert_eq!(m.target, d.join("01-Scene.md"));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn setting_a_frontmatter_value_touches_only_that_line() {
        let front = "title: \"Gravel\"\n# a comment\npov:\nmood: grey\ntags:\n  - lot\n";
        let out = set_front(Some(front), "pov", "Wren");
        assert_eq!(
            out,
            "title: \"Gravel\"\n# a comment\npov: Wren\nmood: grey\ntags:\n  - lot\n"
        );
        let out = set_front(Some(&out), "synopsis", "Confronts the caretaker: again");
        assert!(
            out.ends_with("synopsis: \"Confronts the caretaker: again\"\n"),
            "added at the end, quoted for the colon"
        );
        assert_eq!(
            front_get(&out, "synopsis").as_deref(),
            Some("Confronts the caretaker: again")
        );
        let out = set_front(Some(&out), "pov", "");
        assert!(out.contains("\npov:\n"), "clearing leaves the key");
        assert_eq!(set_front(None, "status", "draft"), "status: draft\n");
    }

    #[test]
    fn the_first_item_in_a_new_folder_is_number_one() {
        let d = temp_dir("empty");
        fs::create_dir(d.join("manuscript")).unwrap();
        let p = create(&d.join("new-chapter"), "Opening", false).unwrap();
        assert_eq!(p.file_name().unwrap(), "01-Opening.md");
        fs::remove_dir_all(&d).unwrap();
    }

    // ---- the book changing under us ------------------------------------

    /// A one-scene book: manuscript/01-Act-One/01-Chapter-One/01-Gravel.md.
    fn sync_book(tag: &str) -> (PathBuf, PathBuf) {
        let d = temp_dir(&format!("sync-{tag}"));
        let ch = d.join("manuscript/01-Act-One/01-Chapter-One");
        fs::create_dir_all(&ch).unwrap();
        fs::write(d.join("novel.toml"), "title = \"Sync\"\n").unwrap();
        let scene = ch.join("01-Gravel.md");
        fs::write(
            &scene,
            "---\ntitle: \"Gravel\"\n---\n\nThe lot was empty.\n",
        )
        .unwrap();
        (d, scene)
    }

    fn scene_idx(p: &Project, path: &Path) -> usize {
        p.nodes.iter().position(|n| n.path == path).unwrap()
    }

    #[test]
    fn a_save_never_overwrites_a_change_made_elsewhere() {
        let (d, scene) = sync_book("clash");
        let mut p = Project::load(&d).unwrap();
        let i = scene_idx(&p, &scene);

        // the phone writes the scene; this session is still typing in it
        fs::write(&scene, "---\ntitle: \"Gravel\"\n---\n\nPHONE EDIT.\n").unwrap();
        p.nodes[i].body = "The lot was empty. Then a van.\n".into();
        p.nodes[i].dirty = true;

        let report = p.save_dirty();
        assert!(
            report.saved.is_empty() && report.failed.is_empty(),
            "{report:?}"
        );
        let (at, copy) = &report.parked[0];
        assert_eq!(*at, i);
        // the phone's words are the scene, on disk and in memory
        assert!(fs::read_to_string(&scene).unwrap().contains("PHONE EDIT."));
        assert_eq!(p.nodes[i].body, "PHONE EDIT.\n");
        assert!(!p.nodes[i].dirty);
        // and this session's words are parked beside it, not lost
        assert!(copy.starts_with(scene.parent().unwrap()));
        assert!(fs::read_to_string(copy).unwrap().contains("Then a van."));
        assert!(sync::is_conflict_copy(copy));
        fs::remove_dir_all(&d).unwrap();
    }

    /// The guide isn't in any folder of the project, and its copies aren't
    /// either.
    #[test]
    fn a_copy_of_the_format_page_is_in_the_tree() {
        for how in [Settle::TakeCopy, Settle::KeepOriginal, Settle::KeepBoth] {
            let (d, _) = sync_book("format-copy");
            add_sections(&d, false).unwrap();
            let guide = Area::Format.path(&d);
            let before = fs::read_to_string(&guide).unwrap();
            fs::write(d.join("Letter.md"), "Dear Wren.\n").unwrap();
            let p = Project::load(&d).unwrap();
            assert!(!p.tree_is_stale());
            let copy = sync::write_conflict_copy(&guide, "Scenes end in rain.\n").unwrap();
            assert!(p.tree_is_stale());

            let p = Project::load(&d).unwrap();
            assert!(!p.tree_is_stale());
            let format = |p: &Project| -> Vec<PathBuf> {
                let roots = p.roots.iter().map(|&i| &p.nodes[i]);
                let of = roots.filter(|n| n.area == Area::Format);
                of.map(|n| n.path.clone()).collect()
            };
            assert_eq!(format(&p), [guide.clone(), copy.clone()]);
            let node = p.nodes.iter().find(|n| n.path == copy).unwrap();
            assert!(node.copy_of.is_some() && !node.in_manuscript);

            // There's no place for two guides.
            let done = settle(&d, &copy, how, None);
            assert_eq!(done.is_err(), how == Settle::KeepBoth, "{how:?}");
            assert_eq!(copy.exists(), how == Settle::KeepBoth, "{how:?}");
            let now = fs::read_to_string(&guide).unwrap();
            let took = how == Settle::TakeCopy;
            assert_eq!(now == before, !took, "{how:?}");
            assert_eq!(now == "Scenes end in rain.\n", took, "{how:?}");
            fs::remove_dir_all(&d).unwrap();
        }
    }

    #[test]
    fn a_scene_deleted_elsewhere_is_not_brought_back_and_its_words_go_to_the_trash() {
        let (d, scene) = sync_book("gone");
        let mut p = Project::load(&d).unwrap();
        let i = scene_idx(&p, &scene);
        fs::remove_file(&scene).unwrap();
        p.nodes[i].body = "Words typed after it went.\n".into();
        p.nodes[i].dirty = true;

        // Missing once is a sync client replacing it: the words wait.
        let report = p.save_dirty();
        assert_eq!(report.waiting, vec![i]);
        assert!(p.nodes[i].dirty, "still unsaved, not dropped");
        assert_eq!(p.check_disk(i, false).unwrap(), DiskChange::Same);
        // Missing twice is gone.
        let DiskChange::GoneParked(parked) = p.check_disk(i, false).unwrap() else {
            panic!("a second miss should park the words in the trash");
        };
        assert!(!scene.exists(), "resurrected at its old path");
        assert!(parked.starts_with(trash_dir(&d)));
        assert!(
            fs::read_to_string(parked)
                .unwrap()
                .contains("Words typed after it went.")
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn an_unreadable_novel_toml_is_never_rewritten_by_the_section_order() {
        use std::os::unix::fs::PermissionsExt;
        let (d, _) = sync_book("sections-unreadable");
        let toml = d.join("novel.toml");
        let before = fs::read(&toml).unwrap();
        fs::set_permissions(&toml, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read(&toml).is_ok() {
            fs::set_permissions(&toml, fs::Permissions::from_mode(0o644)).unwrap();
            fs::remove_dir_all(&d).unwrap();
            return; // root: permissions don't stop reads
        }
        assert!(save_section_order(&d, &[Area::Notes, Area::Manuscript]).is_err());
        fs::set_permissions(&toml, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(fs::read(&toml).unwrap(), before, "untouched");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn a_scene_that_turns_unreadable_is_parked_once_not_every_check() {
        use std::os::unix::fs::PermissionsExt;
        let (d, scene) = sync_book("unreadable-park");
        let mut p = Project::load(&d).unwrap();
        let i = scene_idx(&p, &scene);
        p.nodes[i].body = "Mine, unsaved.\n".into();
        p.nodes[i].dirty = true;
        // Changed elsewhere and then unreadable: an online-only file gone
        // offline, say.
        fs::write(&scene, "---\ntitle: \"Gravel\"\n---\n\nTheirs.\n").unwrap();
        fs::set_permissions(&scene, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read(&scene).is_ok() {
            // Running as root: permissions don't stop reads, nothing to test.
            fs::set_permissions(&scene, fs::Permissions::from_mode(0o644)).unwrap();
            fs::remove_dir_all(&d).unwrap();
            return;
        }
        // Unreadable: the words wait (nothing can be compared yet), and no
        // copy is made however many checks go by.
        assert!(matches!(
            p.check_disk(i, true).unwrap(),
            DiskChange::Unavailable(_)
        ));
        for _ in 0..3 {
            // Said once; after that, nothing new to report.
            assert!(!matches!(
                p.check_disk(i, true).unwrap(),
                DiskChange::Parked(_)
            ));
        }
        assert!(p.nodes[i].dirty, "the words are still here, waiting");
        let copies = |d: &Path| {
            fs::read_dir(d)
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().contains(" (from "))
                .count()
        };
        let dir = scene.parent().unwrap().to_path_buf();
        assert_eq!(copies(&dir), 0, "no copy every two seconds");
        // Readable again, and changed elsewhere: parked beside it, once.
        fs::set_permissions(&scene, fs::Permissions::from_mode(0o644)).unwrap();
        let mut parked = 0;
        for _ in 0..4 {
            if matches!(p.check_disk(i, true).unwrap(), DiskChange::Parked(_)) {
                parked += 1;
            }
        }
        assert_eq!(parked, 1);
        assert!(!p.nodes[i].dirty, "the words are in the copy now");
        assert_eq!(copies(&dir), 1, "one copy, not one every check");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn r7_polling_finds_a_replaced_scene_with_the_same_time() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let scene = root.join("manuscript/01.md");
        fs::create_dir_all(scene.parent().unwrap()).unwrap();
        let write = |words| {
            fs::write(&scene, words).unwrap();
            fs::File::options()
                .write(true)
                .open(&scene)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH)
                .unwrap();
        };
        write("Rain.");
        let mut p = Project::load(root).unwrap();
        let i = scene_idx(&p, &scene);
        fs::rename(&scene, root.join("before")).unwrap();
        write("Wind.");
        assert_eq!(p.check_disk(i, false).unwrap(), DiskChange::Same);
        assert_eq!(p.check_disk(i, false).unwrap(), DiskChange::Adopted);
        assert_eq!(p.nodes[i].body, "Wind.");
    }

    #[test]
    fn a_change_on_disk_is_taken_in_or_parked_depending_on_what_is_unsaved() {
        let (d, scene) = sync_book("check");
        let mut p = Project::load(&d).unwrap();
        let i = scene_idx(&p, &scene);
        assert_eq!(p.check_disk(i, false).unwrap(), DiskChange::Same);

        // nothing unsaved here: the new version is simply taken in
        fs::write(&scene, "---\ntitle: \"Gravel\"\n---\n\nSynced in.\n").unwrap();
        assert_eq!(p.check_disk(i, true).unwrap(), DiskChange::Adopted);
        assert_eq!(p.nodes[i].body, "Synced in.\n");
        assert_eq!(p.check_disk(i, true).unwrap(), DiskChange::Same);

        // unsaved words here, and it changes again: both are kept
        p.nodes[i].body = "Mine, unsaved.\n".into();
        p.nodes[i].dirty = true;
        fs::write(&scene, "---\ntitle: \"Gravel\"\n---\n\nTheirs again.\n").unwrap();
        let DiskChange::Parked(copy) = p.check_disk(i, true).unwrap() else {
            panic!("should have parked");
        };
        assert_eq!(p.nodes[i].body, "Theirs again.\n");
        assert!(
            fs::read_to_string(&copy)
                .unwrap()
                .contains("Mine, unsaved.")
        );

        // and a scene that vanishes with nothing unsaved is gone — on the
        // second look, not the first
        fs::remove_file(&scene).unwrap();
        assert_eq!(p.check_disk(i, false).unwrap(), DiskChange::Same);
        assert_eq!(p.check_disk(i, false).unwrap(), DiskChange::Gone);
        fs::remove_dir_all(&d).unwrap();
    }

    /// An empty folder where a drive was would hide the drive's own.
    #[test]
    fn nothing_is_made_for_a_project_whose_folder_has_gone() {
        let (d, _) = sync_book("gone-room");
        fs::remove_dir_all(&d).unwrap();
        let file = d.join(".grimoire/writingdeck/pins.json");
        assert!(room_for(&d, &file).is_err());
        assert!(!d.exists());
        fs::create_dir(&d).unwrap();
        assert!(room_for(&d, &file).is_err());
        fs::create_dir(d.join("manuscript")).unwrap();
        room_for(&d, &file).unwrap();
        assert!(file.parent().unwrap().is_dir());
        fs::remove_dir_all(&d).unwrap();
    }

    /// Words that were only in this file, and that another program took out
    /// of it, are among the scene's earlier versions.
    #[test]
    fn words_another_program_takes_out_are_in_the_history() {
        let (d, scene) = sync_book("taken-out");
        let mut p = Project::load(&d).unwrap();
        let i = scene_idx(&p, &scene);
        let versions = || history::versions(&d, &scene);
        let kept = |words: &str| versions().iter().any(|v| v.text.contains(words));
        assert!(versions().is_empty());

        // Emptied: the page keeps the words, and so does the history.
        fs::write(
            &scene,
            "Every word of a long evening.
",
        )
        .unwrap();
        p.check_disk(i, true).unwrap();
        fs::write(&scene, "").unwrap();
        p.check_disk(i, true).unwrap();
        assert!(kept("Every word of a long evening."));

        // Cut short right after: no wait between versions holds that back.
        fs::write(
            &scene,
            "Another long evening of words.
",
        )
        .unwrap();
        p.check_disk(i, true).unwrap();
        fs::write(
            &scene, "Short.
",
        )
        .unwrap();
        assert_eq!(p.check_disk(i, true).unwrap(), DiskChange::Adopted);
        assert!(kept("Another long evening of words."));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_file_added_or_removed_elsewhere_makes_the_tree_stale() {
        let (d, scene) = sync_book("stale");
        let p = Project::load(&d).unwrap();
        assert!(!p.tree_is_stale());
        let new = scene.with_file_name("02-From-The-Phone.md");
        fs::write(&new, "New.\n").unwrap();
        assert!(p.tree_is_stale());
        fs::remove_file(&new).unwrap();
        assert!(!p.tree_is_stale());
        fs::remove_file(&scene).unwrap();
        assert!(p.tree_is_stale());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_new_book_is_not_stale_the_moment_it_is_read() {
        // Otherwise every tick would re-read the whole book.
        let d = temp_dir("sync-scaffold");
        let root = d.join("Book");
        fs::create_dir_all(&root).unwrap();
        scaffold(&root).unwrap();
        let p = Project::load(&root).unwrap();
        assert!(p.nodes.len() > 80);
        assert!(!p.tree_is_stale());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_parked_copy_is_shown_but_never_counted_or_compiled() {
        let (d, scene) = sync_book("parkedcount");
        let before = Project::load(&d).unwrap().total_words();
        let copy = sync::write_conflict_copy(&scene, "Four more words here.\n").unwrap();
        let p = Project::load(&d).unwrap();
        let j = scene_idx(&p, &copy);
        assert!(p.nodes[j].parked && !p.nodes[j].compile);
        assert_eq!(p.total_words(), before);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn one_file_that_is_not_utf8_does_not_lock_the_book() {
        let (d, scene) = sync_book("latin1");
        let odd = scene.with_file_name("02-Cafe.md");
        let bytes = b"Le caf\xe9 \xe9tait ferm\xe9.\n".to_vec();
        fs::write(&odd, &bytes).unwrap();

        let mut p = Project::load(&d).expect("the book opens");
        let i = scene_idx(&p, &odd);
        assert!(p.nodes[i].read_only);
        assert!(p.nodes[i].body.contains("caf"));
        assert!(!p.nodes[scene_idx(&p, &scene)].read_only);

        // even if something marks it changed, it is never written
        p.nodes[i].body = "overwritten".into();
        p.nodes[i].dirty = true;
        let report = p.save_dirty();
        assert!(report.failed.is_empty());
        assert_eq!(fs::read(&odd).unwrap(), bytes);
        assert_eq!(p.check_disk(i, true).unwrap(), DiskChange::Same);

        // and renaming it keeps its bytes
        let renamed = rename(&odd, "Bistro").unwrap();
        assert_eq!(fs::read(&renamed).unwrap(), bytes);
        fs::remove_dir_all(&d).unwrap();
    }

    // ---- review fixes -----------------------------------------------------

    #[test]
    fn a_title_with_a_backslash_makes_a_book_that_opens() {
        let d = temp_dir("rv-toml-title");
        let book = d.join("book");
        fs::create_dir_all(&book).unwrap();
        let title = r#"Ada's "Back\Slash" Book"#;
        scaffold_with(&book, Some(title), &Shape::novel()).unwrap();
        let toml_text = fs::read_to_string(book.join("project.toml")).unwrap();
        let table: toml::Table = toml::from_str(&toml_text).expect("project.toml parses");
        assert_eq!(table["title"].as_str(), Some(title), "kept exactly");
        assert!(toml_text.contains("part_label = \"Part\""));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_scene_from_a_deleted_chapter_goes_back_to_that_chapter() {
        let d = temp_dir("rv-restore-nested");
        let ch = d.join("manuscript/01-Act-One/02-Chapter-Two");
        fs::create_dir_all(&ch).unwrap();
        fs::write(ch.join("01-Dawn.md"), "Ada wakes.").unwrap();
        fs::write(ch.join("02-Dusk.md"), "Ada sleeps.").unwrap();
        let gone = trash(&d, &ch).unwrap();
        let dawn = gone.join("01-Dawn.md");
        assert_eq!(trashed_from(&d, &dawn), Some(ch.join("01-Dawn.md")));

        // Its chapter is back (made again by hand): the scene goes home.
        fs::create_dir_all(&ch).unwrap();
        let (to, note) = restore_with_note(&d, &dawn).unwrap();
        assert_eq!(to, ch.join("01-Dawn.md"));
        assert_eq!(note, None);
        assert_eq!(fs::read_to_string(&to).unwrap(), "Ada wakes.");
        assert!(
            trashed_from(&d, &gone).is_some(),
            "the chapter's record stays"
        );

        // Its chapter is gone for good: somewhere safe, and it says where.
        fs::remove_dir_all(&ch).unwrap();
        let (to, note) = restore_with_note(&d, &gone.join("02-Dusk.md")).unwrap();
        assert_eq!(to, d.join("manuscript/02-Dusk.md"));
        let note = note.expect("says where it went");
        assert!(note.contains("manuscript"), "{note}");
        assert!(!note.contains('\u{2014}'), "{note}");
        assert_eq!(fs::read_to_string(&to).unwrap(), "Ada sleeps.");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn renaming_keeps_links_and_renaming_back_restores_them() {
        let d = temp_dir("rv-rename-links");
        fs::write(d.join("project.toml"), "title = \"Links\"\n").unwrap();
        let ch = d.join("manuscript/01-Chapter-One");
        let notes = d.join("notes/01-Characters");
        fs::create_dir_all(&ch).unwrap();
        fs::create_dir_all(&notes).unwrap();
        let scene = ch.join("01-Opening.md");
        let text = "---\ntitle: Opening\n---\n\nAda sees [[notes/01-Characters/01-Wren]] \
                    and [[01-Wren|the boy]]. Back in [[manuscript/01-Chapter-One/01-Opening#Top]].\n";
        fs::write(&scene, text).unwrap();
        let wren = notes.join("01-Wren.md");
        fs::write(&wren, "---\ntitle: Wren\n---\n\nSee [[01-Opening]].\n").unwrap();

        let kestrel = rename(&wren, "Kestrel").unwrap();
        assert_eq!(kestrel, notes.join("01-Kestrel.md"));
        let now = fs::read_to_string(&scene).unwrap();
        assert!(now.contains("[[notes/01-Characters/01-Kestrel]]"), "{now}");
        assert!(now.contains("[[01-Kestrel|the boy]]"), "{now}");

        // A folder: links through it follow.
        let ch2 = rename(&ch, "The Start").unwrap();
        let scene2 = ch2.join("01-Opening.md");
        let now = fs::read_to_string(&scene2).unwrap();
        assert!(
            now.contains("[[manuscript/01-The-Start/01-Opening#Top]]"),
            "{now}"
        );

        // Undo, in reverse: every link is as it was.
        let ch_back = rename(&ch2, "Chapter One").unwrap();
        assert_eq!(ch_back, ch);
        rename(&kestrel, "Wren").unwrap();
        assert_eq!(fs::read_to_string(&scene).unwrap(), text);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn links_follow_a_rename_and_the_words_on_the_page_stay() {
        let d = temp_dir("rv-nickname");
        fs::create_dir_all(d.join("manuscript")).unwrap();
        fs::create_dir_all(d.join("characters")).unwrap();
        let scene = d.join("manuscript/01-Opening.md");
        fs::write(
            &scene,
            "She paid [[the ferryman]] twice. [[Wren Hale]] laughed, [[Hale]] and [[Wren]] too. \
             [[Wren Hale|He]] ran, [[Wren#Home]] and [[Wren-Hale|again]].\n",
        )
        .unwrap();
        let note = d.join("characters/Wren-Hale.md");
        fs::write(
            &note,
            "---\ntitle: Wren Hale\naliases: [the ferryman]\n---\n",
        )
        .unwrap();
        let (now, pending) = rename_with_links(&note, "Ada Hale").unwrap();
        assert_eq!(pending, Vec::<PathBuf>::new());
        let text = fs::read_to_string(&scene).unwrap();
        assert_eq!(
            text,
            "She paid [[the ferryman]] twice. [[Ada Hale]] laughed, [[Hale]] and \
             [[characters/Ada-Hale|Wren]] too. [[characters/Ada-Hale|He]] ran, \
             [[characters/Ada-Hale#Home|Wren]] and [[Ada-Hale|again]].\n"
        );
        // And each of them still opens the note.
        let p = Project::load(&d).unwrap();
        let entries = crate::codex::index(&p, &p.parents(), &|_| false);
        for (at, _) in text.match_indices("[[") {
            let found = crate::codex::link_at(&text, text[..at].chars().count() + 3, &entries);
            assert_eq!(
                found.map(|i| &entries[i].note),
                Some(&now),
                "{}",
                &text[at..]
            );
        }
        fs::remove_dir_all(&d).unwrap();
    }

    /// Each chapter has its own "01-Opening.md", and a chapter can be called
    /// what a scene is called.
    #[test]
    fn a_link_by_a_name_two_files_have_stays_as_written() {
        let d = temp_dir("rv-two-openings");
        let one = d.join("manuscript/01-One");
        let two = d.join("manuscript/02-Two");
        for dir in [&one, &two, &d.join("characters")] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(one.join("01-Opening.md"), "a\n").unwrap();
        fs::write(two.join("01-Opening.md"), "b\n").unwrap();
        fs::write(two.join("02-One.md"), "c\n").unwrap();
        fs::write(two.join("03-01-One.md"), "d\n").unwrap();
        let note = d.join("characters/Wren.md");
        let text = "In [[01-Opening]], [[manuscript/01-One/01-Opening]] and [[01-One]].\n";
        fs::write(&note, text).unwrap();
        let (now, pending) = rename_with_links(&one.join("01-Opening.md"), "Gulls").unwrap();
        assert_eq!(now, one.join("01-Gulls.md"));
        assert_eq!(pending, vec![note.clone()]);
        let text = text.replace("01-One/01-Opening", "01-One/01-Gulls");
        assert_eq!(fs::read_to_string(&note).unwrap(), text);
        // A chapter: links through it follow, a link by its name isn't one.
        rename_with_links(&one, "Rain").unwrap();
        let text = text.replace("manuscript/01-One", "manuscript/01-Rain");
        assert_eq!(fs::read_to_string(&note).unwrap(), text);
        // Moving a scene leaves the doubtful link alone as well. It's the only
        // one of that name by now, and so the next move takes it along.
        move_item(&d, &two.join("01-Opening.md"), false).unwrap();
        let text = text.replace("[[01-Opening]]", "[[02-Opening]]");
        assert_eq!(fs::read_to_string(&note).unwrap(), text);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn two_with_one_number_really_swap_places() {
        let d = temp_dir("rv-nudge");
        let ch = d.join("manuscript/01-Chapter-One");
        fs::create_dir_all(&ch).unwrap();
        fs::write(ch.join("02-Bar.md"), "bar").unwrap();
        fs::write(ch.join("02-Foo.md"), "foo").unwrap();
        let order = || -> Vec<String> {
            tree_entries(&ch)
                .iter()
                .map(|p| fs::read_to_string(p).unwrap())
                .collect()
        };
        assert_eq!(order(), ["bar", "foo"]);
        move_item(&d, &ch.join("02-Foo.md"), true).unwrap();
        assert_eq!(order(), ["foo", "bar"], "up puts it first");
        let foo = tree_entries(&ch)[0].clone();
        move_item(&d, &foo, false).unwrap();
        assert_eq!(order(), ["bar", "foo"], "and down puts it back");
        // The same number again, moving the first one down.
        for p in tree_entries(&ch) {
            fs::remove_file(p).unwrap();
        }
        fs::write(ch.join("02-Bar.md"), "bar").unwrap();
        fs::write(ch.join("02-Foo.md"), "foo").unwrap();
        move_item(&d, &ch.join("02-Bar.md"), false).unwrap();
        assert_eq!(order(), ["foo", "bar"], "down puts it second");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_hundredth_chapter_comes_after_the_ninety_ninth() {
        let d = temp_dir("rv-hundred");
        let ms = d.join("manuscript");
        for name in [
            "100-Ch", "09-Ch", "10-Ch", "11-Ch", "99-Ch", "101-Ch", "Loose",
        ] {
            fs::create_dir_all(ms.join(name)).unwrap();
        }
        let want = [
            "09-Ch", "10-Ch", "11-Ch", "99-Ch", "100-Ch", "101-Ch", "Loose",
        ];
        let names = |v: Vec<PathBuf>| -> Vec<String> {
            v.iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
                .collect()
        };
        assert_eq!(names(tree_entries(&ms)), want);
        let p = Project::load(&d).unwrap();
        let tree: Vec<PathBuf> = p
            .manuscript()
            .iter()
            .map(|&i| p.nodes[i].path.clone())
            .collect();
        assert_eq!(names(tree), want);
        // Moving the 99th down swaps it with the 100th, not with the 10th.
        let moved = move_item(&d, &ms.join("99-Ch"), false).unwrap();
        assert_eq!(moved.target, ms.join("100-Ch"));
        assert!(ms.join("099-Ch").is_dir(), "padded to match the 100th");
        assert_eq!(names(tree_entries(&ms))[3..5], ["099-Ch", "100-Ch"]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn quoted_values_round_trip_through_two_saves() {
        for value in [
            "\"Run,\" she said.",
            "C:\\Books\\Ada: notes",
            "'Tis \"odd\" \\ true",
            "#1 \"\"",
        ] {
            let once = set_front(Some("title: Gravel\n"), "synopsis", value);
            assert_eq!(
                front_get(&once, "synopsis").as_deref(),
                Some(value),
                "{once}"
            );
            let read = front_get(&once, "synopsis").unwrap();
            let twice = set_front(Some(&once), "synopsis", &read);
            assert_eq!(twice, once, "a second save changes nothing");
            assert_eq!(front_get(&twice, "synopsis").as_deref(), Some(value));
        }
        // Plain values and other apps' quoting read as before.
        assert_eq!(front_get("pov: Wren\n", "pov").as_deref(), Some("Wren"));
        assert_eq!(front_get("pov: 'Wren'\n", "pov").as_deref(), Some("Wren"));
        assert_eq!(
            front_get("pov: 'It''s Ada'\n", "pov").as_deref(),
            Some("It's Ada")
        );
        assert_eq!(
            front_get("title: \"Gravel\"\n", "title").as_deref(),
            Some("Gravel")
        );
    }

    #[test]
    fn crlf_frontmatter_is_frontmatter_and_stays_crlf() {
        let raw = "---\r\ntitle: Gravel\r\ncompile: false\r\n---\r\n\r\nThe lot was empty.\r\n";
        let (front, body) = split_frontmatter(raw);
        assert_eq!(
            front.as_deref(),
            Some("title: Gravel\r\ncompile: false\r\n")
        );
        assert_eq!(body, "The lot was empty.\r\n");

        let d = temp_dir("rv-crlf");
        let ch = d.join("manuscript/01-Act-One");
        fs::create_dir_all(&ch).unwrap();
        let scene = ch.join("01-Gravel.md");
        fs::write(&scene, raw).unwrap();
        let mut p = Project::load(&d).unwrap();
        let i = p.nodes.iter().position(|n| n.path == scene).unwrap();
        let n = &mut p.nodes[i];
        assert!(!n.compile, "compile: false is read");
        assert_eq!(n.title, "Gravel");
        assert_eq!(n.words(), 4, "the YAML isn't prose");
        assert_eq!(n.file_text(), raw, "untouched, it writes back as it was");
        n.set_meta("synopsis", "Ada waits.");
        assert_eq!(
            n.file_text(),
            "---\r\ntitle: Gravel\r\ncompile: false\r\nsynopsis: Ada waits.\r\n---\r\n\r\nThe lot was empty.\r\n",
            "one block, still CRLF"
        );
        n.set_meta_list("aliases", &["Lot".into()]);
        assert!(!n.file_text().replace("\r\n", "").contains('\n'));

        let renamed = rename(&scene, "Gravel Lot").unwrap();
        let text = fs::read_to_string(&renamed).unwrap();
        assert_eq!(
            text,
            "---\r\ntitle: \"Gravel Lot\"\r\ncompile: false\r\n---\r\n\r\nThe lot was empty.\r\n"
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn cr264_4986194904_a_move_that_breaks_an_alias_puts_the_numbers_back() {
        use std::os::unix::fs::symlink;
        let root = temp_dir("cr264-alias-numbering");
        let notes = root.join("notes");
        fs::create_dir_all(&notes).unwrap();
        fs::write(notes.join("Target.md"), "Target.\n").unwrap();
        symlink("Target.md", notes.join("Alias.md")).unwrap();
        fs::create_dir_all(root.join("research")).unwrap();
        let reference = root.join("research/Reference.md");
        fs::write(&reference, "See [[02-Target]].\n").unwrap();
        assert!(move_item(&root, &notes.join("Alias.md"), false).is_err());
        assert_eq!(
            fs::read_to_string(&reference).unwrap(),
            "See [[02-Target]].\n",
            "an unrelated link is left as it was"
        );
        assert!(
            notes.join("Target.md").is_file(),
            "the target keeps its name"
        );
        assert!(
            notes.join("Alias.md").symlink_metadata().is_ok(),
            "the alias keeps its name"
        );
        assert!(!notes.join("01-Alias.md").exists() && !notes.join("02-Target.md").exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn relink_skips_linked_entries() {
        use std::os::unix::fs::symlink;

        let root = temp_dir("relink-skips-links-root");
        let outside = temp_dir("relink-skips-links-outside");
        let ch = root.join("manuscript/01-Chapter");
        let notes = root.join("notes");
        fs::create_dir_all(&ch).unwrap();
        fs::create_dir_all(&notes).unwrap();
        fs::create_dir_all(outside.join("linked-dir")).unwrap();

        let scene = ch.join("01-X.md");
        fs::write(&scene, "Scene body.\n").unwrap();
        let renamed = ch.join("02-X.md");
        fs::rename(&scene, &renamed).unwrap();

        let local_note = notes.join("local.md");
        fs::write(&local_note, "See [[01-X]].\n").unwrap();

        let outside_dir_note = outside.join("linked-dir/other.md");
        fs::write(&outside_dir_note, "Outside dir sees [[01-X]].\n").unwrap();
        let outside_file_note = outside.join("single.md");
        fs::write(&outside_file_note, "Outside file sees [[01-X]].\n").unwrap();

        symlink(outside.join("linked-dir"), notes.join("ext-dir")).unwrap();
        symlink(&outside_file_note, notes.join("ext-file.md")).unwrap();

        let changed = rewrite_links(&root, &[(scene, renamed)]);
        assert_eq!(changed, 1, "only the real local note should be rewritten");
        assert_eq!(fs::read_to_string(&local_note).unwrap(), "See [[02-X]].\n");
        assert_eq!(
            fs::read_to_string(&outside_dir_note).unwrap(),
            "Outside dir sees [[01-X]].\n"
        );
        assert_eq!(
            fs::read_to_string(&outside_file_note).unwrap(),
            "Outside file sees [[01-X]].\n"
        );
        assert!(
            notes
                .join("ext-dir")
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(
            notes
                .join("ext-file.md")
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );

        fs::remove_dir_all(&root).unwrap();
        fs::remove_dir_all(&outside).unwrap();
    }

    #[test]
    fn the_last_scene_comes_back_when_only_the_trash_is_left() {
        let root = temp_dir("restore-only-trash");
        let scene = root.join("manuscript/01-One.md");
        fs::create_dir_all(root.join("manuscript")).unwrap();
        fs::write(&scene, "The only scene.\n").unwrap();
        let trashed = trash(&root, &scene).unwrap();
        fs::remove_dir(root.join("manuscript")).unwrap();
        assert!(!is_here(&root));
        assert_eq!(restore(&root, &trashed).unwrap(), scene);
        assert_eq!(fs::read_to_string(&scene).unwrap(), "The only scene.\n");

        // A project that isn't there at all is never made again.
        fs::remove_dir_all(&root).unwrap();
        let err = restore(&root, &trashed).unwrap_err();
        assert_eq!(err.to_string(), AWAY);
        assert!(!root.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_scene_never_comes_back_through_a_link() {
        let root = temp_dir("bring-back-root");
        let other = temp_dir("bring-back-other");
        fs::create_dir_all(root.join("manuscript")).unwrap();
        std::os::unix::fs::symlink(&other, root.join("manuscript/01-Chapter")).unwrap();
        let was = Path::new("manuscript/01-Chapter/01-One.md");
        let back = bring_back(&root, was, "As it was.\n").unwrap();
        assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
        assert_eq!(back, root.join("manuscript/01-One.md"));
        assert!(bring_back(&root, Path::new("../01-One.md"), "Out.\n").is_err());
        fs::remove_dir_all(&root).unwrap();
        fs::remove_dir_all(&other).unwrap();
    }

    #[test]
    fn r5_a_note_returns_to_its_section_even_if_the_section_is_gone() {
        for area in [Area::Notes, Area::Characters, Area::Places, Area::Research] {
            let d = tempfile::tempdir().unwrap();
            let root = d.path();
            fs::create_dir(Area::Manuscript.path(root)).unwrap();
            let section = area.path(root);
            let folder = section.join("Gathered");
            fs::create_dir_all(&folder).unwrap();
            let saved = "---\nsynopsis: Make a map\n---\nNames for the river.\n";
            fs::write(folder.join("River.md"), saved).unwrap();
            let trashed = trash(root, &folder).unwrap();
            fs::remove_dir(&section).unwrap();

            let (from_trash, _) = restore_with_note(root, &trashed.join("River.md")).unwrap();
            assert_eq!(from_trash, section.join("River.md"));
            assert_eq!(fs::read_to_string(&from_trash).unwrap(), saved);
            fs::remove_file(&from_trash).unwrap();
            fs::remove_dir(&section).unwrap();

            let rel = folder.join("River.md");
            let from_history = bring_back(root, rel.strip_prefix(root).unwrap(), saved).unwrap();
            assert_eq!(from_history, section.join("River.md"));
            assert_eq!(fs::read_to_string(&from_history).unwrap(), saved);
        }
    }

    #[cfg(unix)]
    #[test]
    fn restore_stays_inside_project() {
        use std::os::unix::fs::symlink;

        let root = temp_dir("restore-stays-root");
        let other = temp_dir("restore-stays-other");
        let ch = root.join("manuscript/01-Chapter");
        fs::create_dir_all(&ch).unwrap();
        fs::create_dir_all(other.join("manuscript")).unwrap();

        // Case 1: deleted scene whose old parent is replaced with a symlink to sibling project.
        let scene = ch.join("01-One.md");
        fs::write(&scene, "Original scene.\n").unwrap();
        let trashed = trash(&root, &scene).unwrap();
        let origins_path = trash_dir(&root).join(ORIGINS);
        let orig_origins = fs::read_to_string(&origins_path).unwrap();
        fs::remove_dir_all(&ch).unwrap();
        symlink(other.join("manuscript"), &ch).unwrap();
        let err = restore(&root, &trashed).unwrap_err();
        assert!(
            err.to_string().contains("linked folder"),
            "unexpected error: {err}"
        );
        assert_eq!(fs::read_to_string(&trashed).unwrap(), "Original scene.\n");
        assert_eq!(fs::read_to_string(&origins_path).unwrap(), orig_origins);
        assert!(
            fs::read_dir(other.join("manuscript"))
                .unwrap()
                .next()
                .is_none()
        );

        // Clean symlink before testing record escapes.
        fs::remove_file(&ch).unwrap();

        // Case 2: absolute path in .origins.
        let trash_name = trashed.file_name().unwrap().to_string_lossy().to_string();
        let abs_target = other.join("abs/01-One.md");
        let abs_origins = format!("{trash_name}\t{}\n", abs_target.display());
        fs::write(&origins_path, &abs_origins).unwrap();
        assert!(restore(&root, &trashed).is_err());
        assert!(!other.join("abs").exists());
        assert_eq!(fs::read_to_string(&trashed).unwrap(), "Original scene.\n");
        assert_eq!(fs::read_to_string(&origins_path).unwrap(), abs_origins);

        // Case 3: parent-relative ../ path in .origins.
        let rel_origins = format!(
            "{trash_name}\t../{}/escaped/01-One.md\n",
            other.file_name().unwrap().to_string_lossy()
        );
        fs::write(&origins_path, &rel_origins).unwrap();
        assert!(restore(&root, &trashed).is_err());
        assert!(!other.join("escaped").exists());
        assert_eq!(fs::read_to_string(&trashed).unwrap(), "Original scene.\n");
        assert_eq!(fs::read_to_string(&origins_path).unwrap(), rel_origins);

        fs::remove_dir_all(&root).unwrap();
        fs::remove_dir_all(&other).unwrap();
    }

    #[test]
    fn zero_prefix_move_never_replaces_scene() {
        let root = temp_dir("zero-prefix-move");
        let ch1 = root.join("manuscript/01-Chapter-One");
        let ch2 = root.join("manuscript/02-Chapter-Two");
        let notes = root.join("notes");
        fs::create_dir_all(&ch1).unwrap();
        fs::create_dir_all(&ch2).unwrap();
        fs::create_dir_all(&notes).unwrap();

        let s1 = ch1.join("01-X.md");
        let s2 = ch2.join("00-X.md");
        fs::write(&s1, "First chapter scene.\n").unwrap();
        fs::write(&s2, "Second chapter scene.\n").unwrap();
        let note = notes.join("links.md");
        let orig_note = "Links: [[01-X]] and [[00-X]].\n";
        fs::write(&note, orig_note).unwrap();

        // The two scenes would have the same name after the move, so the one that was there first
        // gets another number. Both keep their words, and each link still finds its own scene.
        let moved = move_item(&root, &s1, false).unwrap();
        assert_eq!(names_in(&ch1), Vec::<String>::new());
        let there = names_in(&ch2);
        assert_eq!(there.len(), 2, "{there:?}");
        let words = |stem: &str| fs::read_to_string(ch2.join(format!("{stem}.md"))).unwrap();
        let text = fs::read_to_string(&note).unwrap();
        let links: Vec<&str> = text
            .split("[[")
            .skip(1)
            .filter_map(|t| t.split("]]").next())
            .collect();
        assert_eq!(links.len(), 2, "{text}");
        assert_eq!(words(links[0]), "First chapter scene.\n", "{text}");
        assert_eq!(words(links[1]), "Second chapter scene.\n", "{text}");
        // Undo puts back both, and what linked to them.
        for renames in moved.batches().iter().rev() {
            let back: Vec<_> = renames
                .iter()
                .map(|(a, b)| (b.clone(), a.clone()))
                .collect();
            apply_moves(&root, &back, true).unwrap();
        }
        assert_eq!(fs::read_to_string(&s1).unwrap(), "First chapter scene.\n");
        assert_eq!(fs::read_to_string(&s2).unwrap(), "Second chapter scene.\n");
        assert_eq!(fs::read_to_string(&note).unwrap(), orig_note);
        let stranded = find_stranded(&root);
        assert!(
            stranded.is_empty(),
            "expected no staged files, got {stranded:?}"
        );

        // Two distinct sources targeting the same destination must also be refused.
        let dup_dest = ch2.join("01-Same.md");
        let err =
            rename_all(&[(s1.clone(), dup_dest.clone()), (s2.clone(), dup_dest)]).unwrap_err();
        assert!(
            err.to_string().contains("would move to"),
            "unexpected error: {err}"
        );
        assert_eq!(fs::read_to_string(&s1).unwrap(), "First chapter scene.\n");
        assert_eq!(fs::read_to_string(&s2).unwrap(), "Second chapter scene.\n");
        let stranded = find_stranded(&root);
        assert!(
            stranded.is_empty(),
            "expected no staged files, got {stranded:?}"
        );

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn many_parked_copies_group_once() {
        let mut p = Project {
            root: PathBuf::from("/tmp/synthetic-copies"),
            meta: ProjectMeta::default(),
            nodes: Vec::new(),
            roots: Vec::new(),
            meta_unreadable: None,
            recovery_identity: Default::default(),
        };
        let mut out = Vec::with_capacity(2000);
        // Push 1000 originals and 1000 parked copies interleaved in reverse order.
        let mut orig_ids = Vec::with_capacity(1000);
        let mut copy_ids = Vec::with_capacity(1000);
        for n in 0..1000usize {
            let orig_stem = format!("{n:04}-Scene");
            let copy_id = p.push(Node {
                kind: Kind::Scene,
                area: Area::Manuscript,
                title: format!("{orig_stem} (copy)"),
                path: PathBuf::from(format!(
                    "/tmp/synthetic-copies/manuscript/{orig_stem} (copy).md"
                )),
                depth: 1,
                expanded: false,
                children: Vec::new(),
                in_manuscript: true,
                compile: false,
                front_matter: false,
                front: None,
                body: String::new(),
                dirty: false,
                pov: None,
                status: None,
                seen: None,
                stat: None,
                read_only: false,
                parked: true,
                clash: false,
                copy_of: Some(sync::CopyOf {
                    source: sync::Source::Dropbox,
                    original: orig_stem.clone(),
                    suffix: " (copy)".into(),
                }),
                disk: DiskState::default(),
            });
            copy_ids.push(copy_id);
        }
        for n in 0..1000usize {
            let orig_stem = format!("{n:04}-Scene");
            let orig_id = p.push(Node {
                kind: Kind::Scene,
                area: Area::Manuscript,
                title: orig_stem.clone(),
                path: PathBuf::from(format!("/tmp/synthetic-copies/manuscript/{orig_stem}.md")),
                depth: 1,
                expanded: false,
                children: Vec::new(),
                in_manuscript: true,
                compile: true,
                front_matter: false,
                front: None,
                body: String::new(),
                dirty: false,
                pov: None,
                status: None,
                seen: None,
                stat: None,
                read_only: false,
                parked: false,
                clash: false,
                copy_of: None,
                disk: DiskState::default(),
            });
            orig_ids.push(orig_id);
        }
        out.extend(copy_ids.iter().copied());
        out.extend(orig_ids.iter().copied());

        let mut stem_calls = 0usize;
        let ordered = p.copies_after_originals_counted(out, &mut stem_calls);
        assert_eq!(ordered.len(), 2000);
        assert!(
            stem_calls <= 2000,
            "expected linear stem lookups, got {stem_calls}"
        );
        for n in 0..1000usize {
            assert_eq!(ordered[n * 2], orig_ids[n], "original {n} out of place");
            assert_eq!(
                ordered[n * 2 + 1],
                copy_ids[n],
                "copy {n} not adjacent to original"
            );
        }
    }

    #[test]
    fn section_move_preserves_multiline_settings() {
        for name in ["project.toml", "novel.toml"] {
            let root = temp_dir(&format!("sec-multiline-{}", name.replace('.', "-")));
            let settings = root.join(name);
            let original = "title = \"Salt House\"
sections = [
  \"manuscript\",
  \"notes\",
  \"characters\",
]
sections_extra = [\"keep-me\"]

[nested]
sections = [\"nested-keep\"]
";
            fs::write(&settings, original).unwrap();

            let new_order = [Area::Characters, Area::Manuscript, Area::Notes, Area::Trash];
            save_section_order(&root, &new_order).unwrap();
            let updated = fs::read_to_string(&settings).unwrap();
            let parsed: toml::Table = toml::from_str(&updated).unwrap();
            assert_eq!(
                parsed.get("title").and_then(|v| v.as_str()),
                Some("Salt House")
            );
            assert_eq!(
                parsed.get("sections").and_then(|v| v.as_array()).unwrap(),
                &vec![
                    toml::Value::String("characters".into()),
                    toml::Value::String("manuscript".into()),
                    toml::Value::String("notes".into()),
                ]
            );
            assert_eq!(
                parsed
                    .get("sections_extra")
                    .and_then(|v| v.as_array())
                    .unwrap(),
                &vec![toml::Value::String("keep-me".into())]
            );
            assert_eq!(
                parsed
                    .get("nested")
                    .and_then(|v| v.as_table())
                    .and_then(|t| t.get("sections"))
                    .and_then(|v| v.as_array())
                    .unwrap(),
                &vec![toml::Value::String("nested-keep".into())]
            );
            // Unsupported triple-quoted/malformed layout must be refused byte-identically.
            let bad = "sections = [\n  \"manuscript\",\n  \"\"\"not-ok\"\"\",\n]\n";
            fs::write(&settings, bad).unwrap();
            assert!(save_section_order(&root, &new_order).is_err());
            assert_eq!(fs::read_to_string(&settings).unwrap(), bad);

            fs::remove_dir_all(&root).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn incomplete_chapter_blocks_export() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_dir("incomplete-chapter-export");
        let ch1 = root.join("manuscript/01-Readable");
        let ch2 = root.join("manuscript/02-Unreadable");
        fs::create_dir_all(&ch1).unwrap();
        fs::create_dir_all(&ch2).unwrap();
        fs::write(ch1.join("01-One.md"), "Readable prose.\n").unwrap();
        fs::write(ch2.join("01-Two.md"), "Hidden prose.\n").unwrap();

        fs::set_permissions(&ch2, fs::Permissions::from_mode(0o000)).unwrap();
        // Skip permission-deny assertions if running as root (chmod 000 is still readable).
        let denied = fs::read_dir(&ch2).is_err();
        if denied {
            let p = Project::load(&root).unwrap();
            let missing = p.missing_from_manuscript();
            assert!(
                !missing.is_empty(),
                "unreadable chapter must be reported missing"
            );
            assert!(
                p.ensure_whole().is_err(),
                "ensure_whole must block incomplete manuscript"
            );

            let opts = crate::export::ExportOptions {
                markdown: true,
                docx: false,
                epub: false,
                ..Default::default()
            };
            assert!(crate::export::export(&p, &opts).is_err());
        }

        fs::set_permissions(&ch2, fs::Permissions::from_mode(0o755)).unwrap();
        let mut p = Project::load(&root).unwrap();
        assert!(p.missing_from_manuscript().is_empty());
        assert!(p.ensure_whole().is_ok());

        // Simulated mid-list iterator error on a readable chapter still blocks export.
        let ch1_idx = p.nodes.iter().position(|n| n.path == ch1).unwrap();
        p.nodes[ch1_idx].disk.unavailable = Some(Unavailable::from_io(&std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "simulated read_dir error",
        )));
        assert!(p.nodes.iter().any(|n| n.path == ch1.join("01-One.md")));
        assert!(p.ensure_whole().is_err());

        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn linked_chapter_is_never_followed() {
        use std::os::unix::fs::symlink;

        // Case 1: self-linked folder is skipped promptly and the project still opens.
        let root_self = temp_dir("linked-chapter-self");
        let ms_self = root_self.join("manuscript");
        fs::create_dir_all(&ms_self).unwrap();
        let self_link = ms_self.join("02-Self");
        symlink(&ms_self, &self_link).unwrap();

        let proj_self = Project::load(&root_self).unwrap();
        assert!(
            !proj_self
                .nodes
                .iter()
                .any(|n| n.path == self_link || n.path.starts_with(&self_link))
        );
        let mut listed = std::collections::BTreeSet::new();
        list_tree(&ms_self, &root_self, &mut listed);
        assert!(!listed.contains(&self_link));
        assert!(tree_entries(&ms_self).is_empty());
        fs::remove_dir_all(&root_self).unwrap();

        // Case 2: outside linked Markdown file is skipped and left untouched.
        let root_ext = temp_dir("linked-scene-root");
        let outside = temp_dir("linked-scene-outside");
        let ch = root_ext.join("manuscript/01-Chapter");
        fs::create_dir_all(&ch).unwrap();
        let outside_file = outside.join("secret.md");
        fs::write(&outside_file, "Outside prose.\n").unwrap();
        let scene_link = ch.join("01-Ext.md");
        symlink(&outside_file, &scene_link).unwrap();

        let proj_ext = Project::load(&root_ext).unwrap();
        assert!(!proj_ext.nodes.iter().any(|n| n.path == scene_link));
        assert_eq!(
            fs::read_to_string(&outside_file).unwrap(),
            "Outside prose.\n"
        );
        let mut listed = std::collections::BTreeSet::new();
        list_tree(&ch, &root_ext, &mut listed);
        assert!(!listed.contains(&scene_link));
        assert!(tree_entries(&ch).is_empty());
        fs::remove_dir_all(&root_ext).unwrap();
        fs::remove_dir_all(&outside).unwrap();

        // Case 3: in-project symlink from notes/ to manuscript/ still loads as before.
        let root_in = temp_dir("linked-scene-in-project");
        let ch_in = root_in.join("manuscript/01-Chapter");
        let notes_in = root_in.join("notes");
        fs::create_dir_all(&ch_in).unwrap();
        fs::create_dir_all(&notes_in).unwrap();
        let scene = ch_in.join("01-Scene.md");
        fs::write(&scene, "Inside prose.\n").unwrap();
        let alias = notes_in.join("primary-symbolic-alias.md");
        symlink(&scene, &alias).unwrap();

        let proj_in = Project::load(&root_in).unwrap();
        assert!(proj_in.nodes.iter().any(|n| n.path == alias));
        let mut listed = std::collections::BTreeSet::new();
        list_tree(&notes_in, &root_in, &mut listed);
        assert!(listed.contains(&alias));
        assert!(tree_entries(&notes_in).contains(&alias));
        fs::remove_dir_all(&root_in).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn r7_outline_moves_never_leave_a_linked_scene_pointing_at_other_words() {
        use std::os::unix::fs::symlink;
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let first = root.join("manuscript/01-Prologue");
        let next = root.join("manuscript/02-Part/01-Chapter");
        let target = root.join("characters");
        let other = root.join("manuscript/characters");
        for dir in [&first, &next, &target, &other] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(target.join("Lamp.md"), "The first words.").unwrap();
        fs::write(other.join("Lamp.md"), "Other words.").unwrap();
        let link = first.join("01-Scene.md");
        symlink("../../characters/Lamp.md", &link).unwrap();
        let moved = crate::moving::move_to(root, &link, &crate::moving::Spot::First(next.clone()));
        assert!(moved.is_err());
        assert_eq!(fs::read_to_string(&link).unwrap(), "The first words.");
        assert!(fs::read_dir(&next).unwrap().next().is_none());

        let same = first.join("02-Lamp.md");
        apply_moves(root, &[(link, same.clone())], true).unwrap();
        assert_eq!(fs::read_to_string(same).unwrap(), "The first words.");
    }

    #[cfg(unix)]
    #[test]
    fn cr264_4974106389_blocks_export_when_chapter_lists_but_cannot_stat_scene() {
        use std::os::unix::fs::PermissionsExt;
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        scaffold(root).unwrap();
        let ch = root.join("manuscript/01-Ch");
        fs::create_dir_all(&ch).unwrap();
        fs::write(ch.join("Scene.md"), "Words.").unwrap();
        fs::set_permissions(&ch, fs::Permissions::from_mode(0o444)).unwrap();
        let p = Project::load(root).unwrap();
        let res = p.ensure_whole();
        let _ = fs::set_permissions(&ch, fs::Permissions::from_mode(0o755));
        assert!(
            res.is_err(),
            "expected ensure_whole to block export when Scene.md cannot be statted"
        );
    }

    #[test]
    fn cr264_4974097211_dir_scan_readable_checks_full_iteration() {
        let d = tempfile::tempdir().unwrap();
        assert!(dir_scan_readable(d.path()));
        assert!(!dir_scan_readable(&d.path().join("missing")));
    }

    #[cfg(unix)]
    #[test]
    fn cr264_4974097216_keeps_deleted_relative_md_alias_visible_in_trash() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        scaffold(root).unwrap();
        let scene = root.join("manuscript/Scene.md");
        fs::write(&scene, "Words.").unwrap();
        let notes = root.join("notes");
        fs::create_dir_all(&notes).unwrap();
        let alias = notes.join("Alias.md");
        std::os::unix::fs::symlink("../manuscript/Scene.md", &alias).unwrap();
        let gone = trash(root, &alias).unwrap();
        let p = Project::load(root).unwrap();
        let row = p
            .nodes
            .iter()
            .find(|n| n.path == gone)
            .expect("trashed relative alias should stay visible in Trash");
        assert!(row.disk.unavailable.is_some());
        let restored = restore(root, &gone).unwrap();
        assert_eq!(restored, alias);
        assert!(
            restored
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn cr264_4974106392_allows_section_order_save_with_unrelated_nan() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        scaffold(root).unwrap();
        let cfg = project_files::path(root, FileKind::Settings);
        let mut contents = fs::read_to_string(&cfg).unwrap();
        contents.push_str("\ncustom = nan\n");
        fs::write(&cfg, contents).unwrap();
        save_section_order(root, &[Area::Notes, Area::Manuscript]).unwrap();
        let after = fs::read_to_string(&cfg).unwrap();
        assert!(after.contains("custom = nan"));
    }
}

#[cfg(all(test, unix))]
#[test]
fn cr264_4976658566_dir_scan_readable_requires_metadata_access() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("chapter");
    fs::create_dir(&dir).expect("mkdir");
    fs::write(dir.join("cover.png"), b"png").expect("write");

    assert!(dir_scan_readable(&dir));

    fs::set_permissions(&dir, fs::Permissions::from_mode(0o444)).expect("chmod 0444");
    let readable_0444 = dir_scan_readable(&dir);
    // Restore permissions before dropping tempdir.
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("chmod 0755");
    if unsafe { libc::geteuid() } != 0 {
        assert!(
            !readable_0444,
            "0444 folder without metadata access must not look recovered"
        );
    }
    assert!(dir_scan_readable(&dir));
}

#[cfg(test)]
#[test]
fn cr264_4976658579_display_title_rejoins_number_hyphens() {
    assert_eq!(
        display_title(Path::new("07-Chapter-Twenty-Seven.md"), None),
        "Chapter Twenty-Seven"
    );
    assert_eq!(
        display_title(
            Path::new("07-Chapter-Twenty-Seven.md"),
            Some("title: Custom Title\n")
        ),
        "Custom Title"
    );
}

#[cfg(test)]
#[test]
fn a_date_to_be_done_by_is_read_quoted_or_bare_and_a_strange_one_is_no_date() {
    let by = |line: &str| {
        toml::from_str::<ProjectMeta>(&format!("title = \"Salt\"\n{line}\n"))
            .unwrap_or_else(|e| panic!("{line}: {e}"))
            .finish_by
            .map(|d| d.to_string())
    };
    assert_eq!(
        by("finish_by = \"2027-03-01\"").as_deref(),
        Some("2027-03-01")
    );
    assert_eq!(by("finish_by = 2027-03-01").as_deref(), Some("2027-03-01"));
    for strange in [
        "",
        "finish_by = \"\"",
        "finish_by = \"soon\"",
        "finish_by = \"früh im März\"",
        "finish_by = 3",
        "finish_by = [1]",
    ] {
        assert_eq!(by(strange), None, "{strange}");
    }
}

#[cfg(test)]
mod r2_tests {
    use super::*;

    #[test]
    fn r2_the_same_guide_is_not_the_same_project() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        fs::create_dir(root.join("manuscript")).unwrap();
        fs::write(root.join("Project-Format.md"), "How to write.").unwrap();
        let scene = root.join("manuscript/01-Tide.md");
        fs::write(&scene, "The sea at night.").unwrap();
        let p = Project::load(root).unwrap();
        assert!(p.is_still_there());
        fs::write(&scene, "A different page.").unwrap();
        assert!(!p.is_still_there());
    }

    /// A writer made a folder `Research` in Notes. The next time the project
    /// opens, that folder is a section of its own.
    #[test]
    fn notes_that_become_a_section_keep_their_earlier_versions() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        fs::create_dir_all(root.join("manuscript")).unwrap();
        let note = root.join("notes/01-Research/01-Ships.md");
        fs::create_dir_all(note.parent().unwrap()).unwrap();
        fs::write(&note, "The Gull had two masts.\n").unwrap();
        crate::history::snapshot(root, &note, "The Gull had three masts.\n", None).unwrap();

        upgrade(root).unwrap();

        let now = root.join("research/01-Ships.md");
        assert!(now.is_file());
        assert_eq!(
            crate::history::versions(root, &now).len(),
            1,
            "the note moved, and its History is empty"
        );
    }

    #[test]
    fn notes_that_become_a_section_keep_their_pins_and_editing_notes() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        fs::create_dir_all(root.join("manuscript")).unwrap();
        fs::write(root.join("project.toml"), "title = \"The Gull\"\n").unwrap();
        let note = root.join("notes/01-Research/01-Ships.md");
        fs::create_dir_all(note.parent().unwrap()).unwrap();
        let words = "The Gull had two masts.\n";
        fs::write(&note, words).unwrap();
        let at = "notes/01-Research/01-Ships.md";
        let mut pins = crate::pins::Store::load(root).unwrap();
        pins.update(|s| s.add(at.into())).unwrap();
        let mut notes = crate::review_notes::ReviewNotes::load(root).unwrap();
        let anchor = crate::review_notes::Anchor::capture(words, 4, 8).unwrap();
        notes
            .update(|s| s.add(at, anchor, "Check the name".into()))
            .unwrap();

        upgrade(root).unwrap();

        let now = "research/01-Ships.md";
        assert!(root.join(now).is_file());
        let notes = crate::review_notes::ReviewNotes::load(root).unwrap();
        let doc = notes.value.document(1).unwrap();
        assert_eq!((&*doc.path, doc.needs_reconnect), (now, false));
        let pins = crate::pins::Store::load(root).unwrap();
        assert_eq!(pins.state.pins[0].source, Path::new(now));
    }
}
