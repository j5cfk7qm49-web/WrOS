//! The book itself: one Loro document, and what it says as plain content.
//!
//! | Part | One entry for each |
//! |---|---|
//! | `texts` | chapter or page: its text, its folder or file, whether it's gone |
//! | `scenes` | scene, by the ID in its `#scene("…")` line; and page, by its own |
//! | `files` | small file of the project that isn't prose |
//! | `carried` | move of words from one text to another |
//!
//! Nothing is ever taken out of `texts`: what's deleted is marked `gone`. Two
//! devices that each take one out and put it back would have two of it.

use crate::fresh_id;
use crate::ids::{Edit, edits, follow, spans};
use crate::working::{details, in_order};
use anyhow::{Context, Result, anyhow, bail};
use grimoire_core::typst_text::turn;
use loro::{
    Container, ContainerTrait, ExpandType, ExportMode, LoroDoc, LoroError, LoroMap, LoroText,
    LoroValue, StyleConfig, StyleConfigMap, TextDelta, ValueOrContainer, VersionVector,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use typst_syntax::SyntaxKind;

/// What this version writes. One that is newer is never guessed at.
pub const FORMAT: i64 = 1;

/// A version of WrOS after this one wrote it. Nothing of it may be changed.
#[derive(Debug)]
pub struct Newer;

impl std::fmt::Display for Newer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("this project was saved by a newer version of WrOS. Update WrOS to open it")
    }
}

impl std::error::Error for Newer {}

const PID: &str = "pid";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// A folder of the manuscript: its scenes, one after the other.
    Chapter,
    /// One file by itself: a character, a note, a page before the story.
    Page,
}

/// One text of the book, as plain content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Text {
    pub kind: Kind,
    /// Its folder (a chapter) or its file (a page), from the project's folder.
    pub place: String,
    pub gone: bool,
    pub typst: String,
    /// The ID of each paragraph, in order.
    pub ids: Vec<String>,
    /// Which text box it is in. An answered question gets a new one.
    #[serde(skip)]
    pub held: String,
}

impl Text {
    /// The same words in the same place, whichever box they're in.
    pub fn same(&self, other: &Text) -> bool {
        self.gone == other.gone
            && self.place == other.place
            && self.typst == other.typst
            && self.ids == other.ids
    }

    /// Its scenes, by ID, each with its own Typst. What stands before the first
    /// one belongs to none: only a merge gone wrong leaves something there.
    pub fn scenes(&self) -> (&str, Vec<(&str, &str)>) {
        let mut marks: Vec<(usize, usize, &str)> = Vec::new();
        let mut at = 0;
        for line in self.typst.split_inclusive('\n') {
            let bare = line.trim_end_matches('\n');
            if let Some(id) = scene_in(bare) {
                marks.push((at, at + bare.len(), id));
            }
            at += line.len();
        }
        let stray = &self.typst[..marks.first().map_or(self.typst.len(), |m| m.0)];
        let mut scenes = Vec::new();
        for (k, &(_, end, id)) in marks.iter().enumerate() {
            let next = marks.get(k + 1).map(|m| m.0);
            let raw = &self.typst[end..next.unwrap_or(self.typst.len())];
            let raw = raw.strip_prefix("\n\n").unwrap_or(raw);
            // Nothing was put after the last one.
            let words = match next {
                Some(_) => raw.strip_suffix("\n\n").unwrap_or(raw),
                None => raw,
            };
            scenes.push((id, words));
        }
        (stray.trim(), scenes)
    }

    /// A page's words.
    pub fn page(&self) -> &str {
        self.typst.strip_prefix("\n\n").unwrap_or(&self.typst)
    }
}

/// The scene that begins with this line, if one does.
pub(crate) fn scene_in(line: &str) -> Option<&str> {
    scene_and_words(line)
        .filter(|(_, words)| words.is_empty())
        .map(|(id, _)| id)
}

/// The scene that begins here, and what somebody wrote behind it in its line.
fn scene_and_words(line: &str) -> Option<(&str, &str)> {
    line.strip_prefix("#scene(\"")?.split_once("\")")
}

/// In an example or a comment, a line can look like one that begins a scene.
/// Those are found without asking Typst, so such a piece is kept as text, the
/// way the page itself keeps it.
fn without_false_scenes(typst: &str) -> String {
    // With something behind it, a comment that never ends goes past the end.
    // Real scenes may stand in that one.
    let root = typst_syntax::parse(&format!("{typst}\n\n."));
    let mut out = String::new();
    let mut from = 0;
    let mut nodes = vec![(0, &root)];
    while let Some((at, node)) = nodes.pop() {
        let end = at + node.len();
        if !matches!(node.kind(), SyntaxKind::Raw | SyntaxKind::BlockComment) {
            let mut at = end;
            for child in node.children().rev() {
                at -= child.len();
                nodes.push((at, child));
            }
            continue;
        }
        let Some(piece) = typst.get(at..end) else {
            continue;
        };
        if piece.lines().any(|l| scene_and_words(l).is_some()) {
            out.push_str(&typst[from..at]);
            out.push_str(&as_text(piece));
            from = end;
        }
    }
    out.push_str(&typst[from..]);
    out
}

/// A piece of Typst as text that Typst doesn't read: what the page shows for
/// it is a block of source.
fn as_text(piece: &str) -> String {
    let itself = turn(piece);
    if itself.kept == [piece] {
        return itself.typst;
    }
    let most = piece.split(|c| c != '`').map(str::len).max();
    let ticks = "`".repeat(most.unwrap_or_default().max(2) + 1);
    turn(&format!("{ticks}typst\n{piece}\n{ticks}")).typst
}

/// A chapter's text from its scenes: each one's line, and its words.
pub(crate) fn chapter<'a>(scenes: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    scenes
        .map(|(id, typst)| format!("\n\n#scene(\"{id}\")\n\n{typst}"))
        .collect()
}

/// What a scene's or a page's file has besides its words.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Scene {
    /// The name of its file, number and all.
    pub file: String,
    /// The lines between `---` at its top, exactly.
    pub front: Option<String>,
    /// Its lines end the Windows way.
    pub crlf: bool,
}

/// All of a book as plain content, with nothing of its past.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct State {
    pub texts: BTreeMap<String, Text>,
    pub scenes: BTreeMap<String, Scene>,
    pub files: BTreeMap<String, String>,
}

/// What taking in the project's folder changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Taken {
    /// The texts with other words, another place or other details, by ID.
    pub texts: Vec<String>,
}

pub struct Book {
    pub(crate) doc: LoroDoc,
    /// A merge still needs to reach the working folder.
    pub(crate) merged: bool,
    /// Paragraphs that went away since the book was opened, by their words: the
    /// ID and the text they were in. Undo and Paste bring them back.
    lost: HashMap<String, Vec<(String, String)>>,
}

pub(crate) fn style(doc: &LoroDoc) {
    let mut s = StyleConfigMap::new();
    // Words typed beside a mark don't get one.
    let expand = ExpandType::None;
    s.insert(PID.into(), StyleConfig { expand });
    doc.config_text_style(s);
}

fn string(map: &LoroMap, key: &str) -> Option<String> {
    match map.get(key) {
        Some(ValueOrContainer::Value(LoroValue::String(s))) => Some(s.to_string()),
        _ => None,
    }
}

fn yes(map: &LoroMap, key: &str) -> bool {
    matches!(
        map.get(key),
        Some(ValueOrContainer::Value(LoroValue::Bool(true)))
    )
}

fn keys(map: &LoroMap) -> Vec<String> {
    map.keys().map(|k| k.to_string()).collect()
}

/// The IDs a text box holds: for each marked letter, its place and the ID.
fn marks(text: &LoroText) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut at = 0;
    for piece in text.to_delta() {
        if let TextDelta::Insert { insert, attributes } = piece {
            let n = insert.chars().count();
            if let Some(LoroValue::String(id)) = attributes.as_ref().and_then(|a| a.get(PID)) {
                out.extend((at..at + n).map(|i| (i, id.to_string())));
            }
            at += n;
        }
    }
    out
}

/// The paragraphs of a text box, with the ID that stands before each.
fn paragraphs(chars: &[char], marks: &[(usize, String)]) -> Vec<(usize, usize, String)> {
    let mut before = 0;
    let mut next = 0;
    let mut used: HashSet<&str> = HashSet::new();
    let mut out = Vec::new();
    for (s, e) in spans(chars) {
        let mut id = "";
        while let Some((at, there)) = marks.get(next).filter(|m| m.0 < s) {
            if *at >= before && !used.contains(there.as_str()) {
                id = there;
            }
            next += 1;
        }
        if !id.is_empty() {
            used.insert(id);
        }
        before = e;
        out.push((s, e, id.to_string()));
    }
    out
}

// Where words run together, count each letter as one unit.
fn units(s: &str) -> impl Iterator<Item = &str> {
    fn letter(c: char) -> bool {
        matches!(c as u32, 0xe00..=0xe7f | 0x3040..=0x30ff | 0x31f0..=0x31ff
            | 0x3400..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x3ffff)
            && c.is_alphabetic()
    }
    s.split_whitespace().flat_map(|mut word| {
        std::iter::from_fn(move || {
            let first = word.chars().next()?;
            let end = if letter(first) {
                first.len_utf8()
            } else {
                word.find(letter).unwrap_or(word.len())
            };
            let (unit, rest) = word.split_at(end);
            word = rest;
            Some(unit)
        })
    })
}

/// Words enough to be sure that they moved, and not two people's "she said".
fn enough(words: &str) -> bool {
    units(words).nth(5).is_some()
}

/// Is it the same paragraph with a word or two changed? Words count as often as
/// they stand in it.
fn alike(a: &str, b: &str) -> bool {
    let list = |s: &str| -> Vec<String> {
        let mut words: Vec<_> = units(s).map(String::from).collect();
        words.sort();
        words
    };
    let (a, mut b) = (list(a), list(b));
    let most = a.len().max(b.len());
    let mut shared = 0;
    for word in a {
        if let Ok(at) = b.binary_search(&word) {
            b.remove(at);
            shared += 1;
        }
    }
    shared >= 3 && shared * 4 >= most * 3
}

/// A text about to be written: how it changes, and whose each paragraph is.
struct Change {
    id: String,
    text: LoroText,
    new: Vec<char>,
    edits: Vec<Edit>,
    ids: Vec<Option<String>>,
}

impl Default for Book {
    fn default() -> Self {
        Self::new()
    }
}

impl Book {
    pub(crate) fn around(doc: LoroDoc) -> Book {
        Book {
            doc,
            lost: HashMap::new(),
            merged: false,
        }
    }

    pub fn new() -> Book {
        let doc = LoroDoc::new();
        style(&doc);
        let book = Book::around(doc);
        let _ = book.doc.get_map("book").insert("format", FORMAT);
        let _ = book.tell("project", &fresh_id());
        book.doc.commit();
        book
    }

    /// Something about the book itself.
    pub(crate) fn about(&self, key: &str) -> Option<String> {
        string(&self.doc.get_map("book"), key)
    }

    pub(crate) fn tell(&self, key: &str, value: &str) -> Result<()> {
        self.doc.get_map("book").insert(key, value)?;
        Ok(())
    }

    /// A book from [`Book::bytes`]. Each opening writes under an ID of its own:
    /// one used again after a save was lost would stop syncing for good.
    pub fn read(bytes: &[u8]) -> Result<Book> {
        let doc = LoroDoc::new();
        style(&doc);
        let status = doc
            .import(bytes)
            .map_err(|e| anyhow!("the book file can't be read ({e})"))?;
        if status.pending.is_some() {
            return Err(anyhow!("a part of the book file is missing"));
        }
        let book = Book::around(doc);
        book.check_format()?;
        Ok(book)
    }

    pub(crate) fn check_format(&self) -> Result<()> {
        match self.doc.get_map("book").get("format") {
            Some(ValueOrContainer::Value(LoroValue::I64(FORMAT))) => Ok(()),
            Some(ValueOrContainer::Value(LoroValue::I64(n))) if n > FORMAT => Err(Newer.into()),
            _ => Err(anyhow!("this isn't a WrOS book file")),
        }
    }

    /// The whole book, with its past.
    pub fn bytes(&self) -> Result<Vec<u8>> {
        self.doc
            .export(ExportMode::Snapshot)
            .map_err(|e| anyhow!("the book can't be written ({e})"))
    }

    /// Only what came after `from`.
    pub fn since(&self, from: &VersionVector) -> Result<Vec<u8>> {
        self.doc
            .export(ExportMode::updates(from))
            .map_err(|e| anyhow!("the changes can't be written ({e})"))
    }

    pub fn version(&self) -> VersionVector {
        self.doc.oplog_vv()
    }

    /// Where its past begins: later in a book that was trimmed.
    pub(crate) fn begins(&self) -> VersionVector {
        self.doc.shallow_since_vv().to_vv()
    }

    /// Add changes from [`Book::since`]. False if something they build on is
    /// missing.
    pub(crate) fn add(&self, bytes: &[u8]) -> Result<bool> {
        match self.doc.import(bytes) {
            Ok(status) => Ok(status.pending.is_none()),
            // It builds on a past that one of the two was trimmed of.
            Err(LoroError::ImportUpdatesThatDependsOnOutdatedVersion) => Ok(false),
            Err(e) => Err(anyhow!("a saved change can't be read ({e})")),
        }
    }

    pub(crate) fn entry(&self, part: &str, id: &str) -> Option<LoroMap> {
        match self.doc.get_map(part).get(id) {
            Some(ValueOrContainer::Container(Container::Map(m))) => Some(m),
            _ => None,
        }
    }

    fn entry_or_new(&self, part: &str, id: &str) -> Result<LoroMap> {
        if let Some(m) = self.entry(part, id) {
            return Ok(m);
        }
        let new = self.doc.get_map(part).insert_container(id, LoroMap::new());
        new.context("a new part of the book")
    }

    fn words(map: &LoroMap) -> Option<LoroText> {
        match map.get("t") {
            Some(ValueOrContainer::Container(Container::Text(t))) => Some(t),
            _ => None,
        }
    }

    pub fn text(&self, id: &str) -> Option<Text> {
        let m = self.entry("texts", id)?;
        let t = Self::words(&m)?;
        let typst = t.to_string();
        let chars: Vec<char> = typst.chars().collect();
        let ids = paragraphs(&chars, &marks(&t));
        Some(Text {
            kind: match string(&m, "kind").as_deref() {
                Some("page") => Kind::Page,
                _ => Kind::Chapter,
            },
            place: string(&m, "place").unwrap_or_default(),
            gone: yes(&m, "gone"),
            typst,
            ids: ids.into_iter().map(|p| p.2).collect(),
            held: t.id().to_string(),
        })
    }

    /// All of it as plain content.
    pub fn state(&self) -> State {
        let mut out = State::default();
        for id in keys(&self.doc.get_map("texts")) {
            if let Some(t) = self.text(&id) {
                out.texts.insert(id, t);
            }
        }
        for id in keys(&self.doc.get_map("scenes")) {
            if let Some(m) = self.entry("scenes", &id) {
                let scene = Scene {
                    file: string(&m, "file").unwrap_or_default(),
                    front: string(&m, "front"),
                    crlf: yes(&m, "crlf"),
                };
                out.scenes.insert(id, scene);
            }
        }
        let files = self.doc.get_map("files");
        for id in keys(&files) {
            if let Some(s) = string(&files, &id) {
                out.files.insert(id, s);
            }
        }
        out
    }

    /// The list of moves: from one text to another.
    pub fn carried(&self) -> BTreeMap<String, (String, String)> {
        let map = self.doc.get_map("carried");
        let mut out = BTreeMap::new();
        for k in keys(&map) {
            let v = string(&map, &k).unwrap_or_default();
            if let Some((a, b)) = v.split_once('|') {
                out.insert(k, (a.to_string(), b.to_string()));
            }
        }
        out
    }

    pub(crate) fn carry(&self, from: &str, to: &str) -> Result<()> {
        let moves = self.doc.get_map("carried");
        moves.insert(&fresh_id(), format!("{from}|{to}"))?;
        Ok(())
    }

    /// Give a scene or page its details. Says whether anything changed.
    pub(crate) fn describe(&self, id: &str, scene: &Scene) -> Result<bool> {
        let m = self.entry_or_new("scenes", id)?;
        let mut changed = false;
        if string(&m, "file").as_ref() != Some(&scene.file) {
            m.insert("file", scene.file.as_str())?;
            changed = true;
        }
        if string(&m, "front") != scene.front {
            match &scene.front {
                Some(f) => m.insert("front", f.as_str())?,
                None => m.delete("front")?,
            }
            changed = true;
        }
        if yes(&m, "crlf") != scene.crlf {
            m.insert("crlf", scene.crlf)?;
            changed = true;
        }
        Ok(changed)
    }

    /// Put a small file in the book, or take it out.
    pub(crate) fn file(&self, name: &str, text: Option<&str>) -> Result<bool> {
        let files = self.doc.get_map("files");
        if string(&files, name).as_deref() == text {
            return Ok(false);
        }
        match text {
            Some(t) => files.insert(name, t)?,
            None => files.delete(name)?,
        }
        Ok(true)
    }

    /// Say where a text belongs, and make it if it's new.
    pub(crate) fn place(&self, id: &str, kind: Kind, place: &str, gone: bool) -> Result<bool> {
        let m = self.entry_or_new("texts", id)?;
        let mut changed = false;
        if Self::words(&m).is_none() {
            m.insert_container("t", LoroText::new())?;
            let kind = match kind {
                Kind::Page => "page",
                Kind::Chapter => "chapter",
            };
            m.insert("kind", kind)?;
            changed = true;
        }
        if string(&m, "place").as_deref() != Some(place) {
            m.insert("place", place)?;
            changed = true;
        }
        if yes(&m, "gone") != gone {
            m.insert("gone", gone)?;
            changed = true;
        }
        Ok(changed)
    }

    /// Write a text into a box of its own, words, IDs and all: an answer, that
    /// no older change can run through.
    pub(crate) fn answer(&self, id: &str, text: &Text) -> Result<()> {
        self.place(id, text.kind, &text.place, text.gone)?;
        let m = self.entry_or_new("texts", id)?;
        let t = m.insert_container("t", LoroText::new())?;
        t.insert(0, &text.typst)?;
        let chars: Vec<char> = text.typst.chars().collect();
        for ((s, _), pid) in spans(&chars).into_iter().zip(&text.ids) {
            if s > 0 && !pid.is_empty() {
                t.mark(s - 1..s, PID, pid.as_str())?;
            }
        }
        Ok(())
    }

    /// Take in a plain copy that somebody changed in another program.
    pub fn take_copy(&mut self, id: &str, typst: &str) -> Result<()> {
        let words = typst.replace("\r\n", "\n");
        let words = if words.starts_with("\n\n") {
            words
        } else {
            format!("\n\n{}", words.trim_start_matches('\n'))
        };
        if typst_syntax::parse(&words).diagnosis().errors {
            return Err(anyhow!("Typst finds a mistake in it"));
        }
        let words = without_false_scenes(&words);
        if typst_syntax::parse(&words).diagnosis().errors {
            return Err(anyhow!(
                "a line in one of its examples looks like the beginning of a scene. Put a space before that line"
            ));
        }
        let words = self.own_scenes(id, words)?;
        self.write_texts(&[(id.to_string(), words)], HashSet::new())?;
        self.doc.commit();
        Ok(())
    }

    /// The words of a changed copy, where each scene in it is one of its own.
    /// One that came from another chapter's copy keeps its name and its
    /// details, but it takes no other one's file, and it's a new scene while
    /// the other chapter still has it.
    fn own_scenes(&self, id: &str, mut words: String) -> Result<String> {
        let state = self.state();
        let now = state.texts.get(id);
        let now = now.context("a text of the book is missing")?;
        if now.kind == Kind::Page {
            return Ok(words);
        }
        let lines = words.split('\n').map(|line| match scene_and_words(line) {
            // Some programs leave spaces at the end of a line.
            Some((id, more)) if more.trim().is_empty() => format!("#scene(\"{id}\")"),
            Some((id, more)) => format!("#scene(\"{id}\")\n\n{}", more.trim()),
            None => line.to_string(),
        });
        words = lines.collect::<Vec<_>>().join("\n");
        let ids = |typst: &str| -> Vec<String> {
            let lines = typst.lines().filter_map(scene_in);
            lines.map(String::from).collect()
        };
        let new = ids(&words);
        if new.iter().collect::<HashSet<_>>().len() < new.len() {
            return Err(anyhow!(
                "one scene is in it twice. Take one of the two out, with the line above it that begins with #scene"
            ));
        }
        let here = ids(&now.typst);
        let others = state.texts.iter().filter(|(k, t)| *k != id && !t.gone);
        let elsewhere: HashSet<String> = others.flat_map(|(_, t)| ids(&t.typst)).collect();
        let (stay, come): (Vec<&String>, Vec<&String>) = new.iter().partition(|s| here.contains(s));
        // Existing scenes go back to their own files, in filename order.
        if !stay
            .iter()
            .copied()
            .eq(here.iter().filter(|s| new.contains(s)))
        {
            return Err(anyhow!(
                "The scenes are in a different order. Move them in the outline first."
            ));
        }
        let mut used: HashSet<String> = stay
            .into_iter()
            .map(|s| details(&state, s).file.to_lowercase())
            .collect();
        let mut files: HashMap<_, _> = here
            .iter()
            .map(|scene| (scene.as_str(), details(&state, scene).file))
            .collect();
        let mut described = Vec::new();
        for scene in come {
            let mut scene_details = details(&state, scene);
            let stem = scene_details.file.trim_end_matches(".md").to_string();
            let mut n = 1;
            while !used.insert(scene_details.file.to_lowercase()) {
                n += 1;
                scene_details.file = format!("{stem}-{n}.md");
            }
            files.insert(scene, scene_details.file.clone());
            if !elsewhere.contains(scene) {
                described.push((scene.clone(), scene_details));
                continue;
            }
            let own = fresh_id();
            described.push((own.clone(), scene_details));
            let lines = words.split('\n').map(|line| match scene_in(line) {
                Some(there) if there == scene => format!("#scene(\"{own}\")"),
                _ => line.to_string(),
            });
            words = lines.collect::<Vec<_>>().join("\n");
        }
        let file = |scene: &String| files[scene.as_str()].as_str();
        if !new
            .windows(2)
            .all(|pair| in_order(file(&pair[0]), file(&pair[1])).is_lt())
        {
            bail!("The scene order would change. Add or move the scenes in the outline first.");
        }
        for (scene, details) in described {
            self.describe(&scene, &details)?;
        }
        Ok(words)
    }

    /// Make the texts say `want`, by ID, with small edits, so that what another
    /// device wrote in the same text still fits. Paragraphs keep their IDs, in
    /// the same text or carried to another. `moves` are those already known: from
    /// one text to another.
    pub(crate) fn write_texts(
        &mut self,
        want: &[(String, String)],
        mut moves: HashSet<(String, String)>,
    ) -> Result<Vec<String>> {
        let mut changes = Vec::new();
        let mut just_lost: Vec<(String, String, String)> = Vec::new();
        // What each text lost, in runs long enough to know again.
        let mut runs: Vec<(String, String)> = Vec::new();
        for (id, typst) in want {
            let text = self.entry("texts", id).and_then(|m| Self::words(&m));
            let text = text.context("a text of the book is missing")?;
            let old = text.to_string();
            if old == *typst {
                continue;
            }
            let old: Vec<char> = old.chars().collect();
            let new: Vec<char> = typst.chars().collect();
            let old_ids = paragraphs(&old, &marks(&text));
            let edits = edits(&old, &new);
            let ids = follow(&old, &old_ids, &new, &edits);
            let still: HashSet<&String> = ids.iter().flatten().collect();
            for (s, e, pid) in &old_ids {
                if !pid.is_empty() && !still.contains(pid) {
                    let words: String = old[*s..*e].iter().collect();
                    just_lost.push((words, pid.clone(), id.clone()));
                }
            }
            for e in &edits {
                let gone: String = old[e.at..e.at + e.gone].iter().collect();
                if enough(&gone) {
                    runs.push((id.clone(), gone));
                }
            }
            changes.push(Change {
                id: id.clone(),
                text,
                new,
                edits,
                ids,
            });
        }
        // Undo restores the latest cut first, in its original paragraph order.
        for (words, pid, from) in just_lost.iter().rev() {
            self.lost
                .entry(words.clone())
                .or_default()
                .push((pid.clone(), from.clone()));
        }
        // An ID lost in one text may be found in the next one.
        for c in &mut changes {
            for (k, (s, e)) in spans(&c.new).into_iter().enumerate() {
                if c.ids[k].is_some() {
                    continue;
                }
                let words: String = c.new[s..e].iter().collect();
                if let Some(previous) = self.lost.get_mut(&words)
                    && let Some((pid, from)) = previous.pop()
                {
                    if previous.is_empty() {
                        self.lost.remove(&words);
                    }
                    just_lost.retain(|l| l.1 != pid);
                    if from != c.id {
                        moves.insert((from, c.id.clone()));
                    }
                    c.ids[k] = Some(pid);
                }
            }
        }
        // What moved and changed a little at the same time, after all those that
        // moved as they were.
        for c in &mut changes {
            for (k, (s, e)) in spans(&c.new).into_iter().enumerate() {
                let words: String = c.new[s..e].iter().collect();
                if c.ids[k].is_none()
                    && let Some(at) = just_lost.iter().position(|l| alike(&l.0, &words))
                {
                    let (was, pid, from) = just_lost.remove(at);
                    if let Some(previous) = self.lost.get_mut(&was) {
                        previous.retain(|(other, _)| *other != pid);
                        if previous.is_empty() {
                            self.lost.remove(&was);
                        }
                    }
                    if from != c.id {
                        moves.insert((from, c.id.clone()));
                    }
                    c.ids[k] = Some(pid);
                }
            }
            for e in c.edits.iter().filter(|e| enough(&e.come)) {
                for (from, gone) in runs.iter().filter(|(from, _)| *from != c.id) {
                    if gone.contains(e.come.trim()) || e.come.contains(gone.trim()) {
                        moves.insert((from.clone(), c.id.clone()));
                    }
                }
            }
        }
        for (from, to) in &moves {
            self.carry(from, to)?;
        }
        for c in &changes {
            c.write()?;
        }
        Ok(changes.into_iter().map(|c| c.id).collect())
    }
}

impl Change {
    fn write(&self) -> Result<()> {
        for e in self.edits.iter().rev() {
            if e.gone > 0 {
                self.text.delete(e.at, e.gone)?;
            }
            if !e.come.is_empty() {
                self.text.insert(e.at, &e.come)?;
            }
        }
        let mut stands: BTreeMap<usize, String> = BTreeMap::new();
        for ((s, _), pid) in spans(&self.new).into_iter().zip(&self.ids) {
            if s > 0 {
                stands.insert(s - 1, pid.clone().unwrap_or_else(fresh_id));
            }
        }
        for (at, pid) in marks(&self.text) {
            if stands.get(&at) == Some(&pid) {
                stands.remove(&at);
            } else {
                self.text.unmark(at..at + 1, PID)?;
            }
        }
        for (at, pid) in stands {
            self.text.mark(at..at + 1, PID, pid.as_str())?;
        }
        Ok(())
    }
}
