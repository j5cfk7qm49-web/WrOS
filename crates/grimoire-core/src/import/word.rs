//! Reading a Word file: its paragraphs in order, with the headings, scene
//! breaks, italics, footnotes and comments that are in it.

use super::{
    Block, Notes, decode, is_break, is_heading_line, name_the_heading, named, one_line,
    read_limited, within_limit,
};
use crate::prose::{Run, typed_marks, written};
use anyhow::{Context, Result, anyhow, bail, ensure};
use roxmltree::Document;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read;
use std::path::Path;

type Xml<'a, 'i> = roxmltree::Node<'a, 'i>;
type ById<'a, 'i> = HashMap<WordId<'a>, Vec<Xml<'a, 'i>>>;
/// Italic, bold.
type Look = [bool; 2];

const WORD: [&str; 2] = [
    "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
    // "Strict Open XML Document", the other kind of .docx Word can save.
    "http://purl.oclc.org/ooxml/wordprocessingml/main",
];

// A draft can come from anyone. These are far past any real one.
const MAX_NODES: u32 = 4_000_000;
pub(super) const MAX_DEPTH: usize = 128;
pub(super) const MAX_ATTRIBUTES: usize = 1_000;
/// The longest text a list can write before a heading: "Chapter %1".
const MAX_LIST_TEXT: usize = 100;

/// How deep the tags in `xml` go, and the most attributes on one. The parser works its way down with
/// the program's own stack, and compares each attribute with the others on its tag, so both have to
/// be known before it starts.
pub(super) fn xml_shape(xml: &str) -> (usize, usize) {
    let (mut rest, mut depth, mut deepest, mut most) = (xml, 0usize, 0, 0);
    while let Some(at) = rest.find('<') {
        rest = &rest[at..];
        let skipped = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>")]
            .into_iter()
            .find(|(open, _)| rest.starts_with(open));
        if let Some((open, close)) = skipped {
            let Some(end) = rest[open.len()..].find(close) else {
                break;
            };
            rest = &rest[open.len() + end + close.len()..];
            continue;
        }
        // A `>` inside quotes (0x27 is the single one) doesn't end the tag.
        let (mut quote, mut values) = (None, 0);
        let end = rest.bytes().position(|c| match quote {
            Some(open) => {
                if c == open {
                    quote = None;
                    values += 1;
                }
                false
            }
            None => {
                if c == b'"' || c == 0x27 {
                    quote = Some(c);
                }
                c == b'>'
            }
        });
        most = most.max(values);
        let Some(end) = end else { break };
        let tag = &rest[..end];
        if tag.starts_with("</") {
            depth = depth.saturating_sub(1);
        } else if !tag.ends_with('/') && !tag.starts_with("<!") {
            depth += 1;
            deepest = deepest.max(depth);
        }
        rest = &rest[end + 1..];
    }
    (deepest, most)
}

/// Parse one part of a Word file, refusing one built to be slow or huge.
pub(super) fn parse<'a>(xml: &'a str, what: &str) -> Result<Document<'a>> {
    let (depth, attributes) = xml_shape(xml);
    ensure!(depth <= MAX_DEPTH, "{what} is nested too deeply to read");
    ensure!(
        attributes <= MAX_ATTRIBUTES,
        "a tag in {what} has too many attributes"
    );
    let options = roxmltree::ParsingOptions {
        nodes_limit: MAX_NODES,
        ..Default::default()
    };
    Document::parse_with_options(xml, options).map_err(|e| match e {
        roxmltree::Error::NodesLimitReached => anyhow!("{what} has too many pieces to read"),
        _ => anyhow!("{what} is damaged, so it can't be read"),
    })
}

/// A part with words of the writer's in it. It may be missing, but one that is there has to be
/// readable, or those words would be gone without a sign.
fn words_part<'a>(xml: &'a str, what: &str) -> Result<Option<Document<'a>>> {
    if xml.trim().is_empty() {
        return Ok(None);
    }
    // A text box holds paragraphs inside a paragraph. More than a few around each other are no
    // draft.
    const MAX_AROUND: usize = 4;
    let doc = parse(xml, what)?;
    for p in doc.descendants().filter(|n| word(*n) == "p") {
        let around = p.ancestors().skip(1).filter(|a| word(*a) == "p");
        ensure!(
            around.take(MAX_AROUND + 1).count() <= MAX_AROUND,
            "{what} has text boxes nested too deeply to read"
        );
    }
    Ok(Some(doc))
}

/// The paragraphs of the Word file at `path`, and the words of the footnotes and endnotes that they
/// refer to, by their labels: `[^docx-7]`.
pub(super) fn blocks(path: &Path) -> Result<(Vec<Block>, Notes)> {
    let mut package = Package::open(path)?;
    let Some((main, xml)) = package.main()? else {
        bail!("{} has no document inside it", path.display());
    };
    let name = path.display().to_string();
    let doc = words_part(&xml, &name)?.with_context(|| format!("{name} is empty"))?;
    // Without this list, notes and comments under other names would be gone without a sign.
    let parts = package.parts_of(&main)?;
    let text = |package: &mut Package, kind: &str| -> Result<String> {
        if let Some(part) = parts.get(kind)
            && let Some(xml) = package.text(part)?
        {
            return Ok(xml);
        }
        let usual = package.text(&beside(&main, &format!("{kind}.xml")))?;
        Ok(usual.unwrap_or_default())
    };
    // Only the book itself has to be there. Without its styles, or with a
    // footnote gone, all the other words still come in.
    let styles = text(&mut package, "styles").unwrap_or_default();
    let lists = text(&mut package, "numbering").unwrap_or_default();
    let footnotes = text(&mut package, "footnotes")?;
    let endnotes = text(&mut package, "endnotes")?;
    let comments = text(&mut package, "comments")?;
    let footnotes = words_part(&footnotes, "the list of footnotes in this Word file")?;
    let endnotes = words_part(&endnotes, "the list of endnotes in this Word file")?;
    let comments = words_part(&comments, "the list of comments in this Word file")?;
    let styles = parse(&styles, "").map_or_else(|_| Styles::default(), |d| Styles::read(&d));
    let mut lists = parse(&lists, "").map_or_else(|_| Lists::default(), |d| Lists::read(&d));
    let named = |(id, style): (&String, &Style)| Some((id.clone(), style.list.id.clone()?));
    lists.named = styles.by_id.iter().filter_map(named).collect();
    let mut reader = Reader {
        styles,
        lists,
        notes: [
            by_id(footnotes.as_ref(), "footnote"),
            by_id(endnotes.as_ref(), "endnote"),
        ],
        comments: by_id(comments.as_ref(), "comment"),
        in_a_comment: false,
        in_a_note: false,
        nested: false,
        chunk: false,
        counted: HashMap::new(),
        begun: HashSet::new(),
        listed: 0,
        too_long: false,
        noted: HashSet::new(),
        odd: HashMap::new(),
        waiting: VecDeque::new(),
        carried: Vec::new(),
        quotes: false,
        quoted: None,
        out: Vec::new(),
    };
    reader.quotes = reader.styles.quote_some_of(&doc);
    reader.blocks(doc.root_element());
    reader.finish_paragraph(None, false, Found::default());
    let draft = std::mem::take(&mut reader.out);
    reader.in_a_note = true;
    let mut notes = Notes::new();
    while let Some((label, these)) = reader.waiting.pop_front() {
        let mut words = Vec::new();
        for note in these {
            words.append(&mut reader.apart(note));
        }
        if words.is_empty() {
            words.push("(This note has no words in the Word file.)".into());
        }
        notes.insert(label, words.join("\n\n"));
    }
    if reader.chunk {
        bail!(
            "its words are in a form that only Word can read. Open it in Word, save it there, and bring it in again"
        );
    }
    ensure!(
        !reader.nested,
        "a Word footnote contains another footnote reference"
    );
    ensure!(
        !reader.too_long,
        "a list in it has more than {MAX_LIST_TEXT} letters before each item. Make that shorter in Word, and bring it in again"
    );
    // What a list writes isn't in the file, so it can grow past it.
    within_limit(&mut 0, reader.listed)?;
    Ok((draft, notes))
}

// ---- The package ----------------------------------------------------------

/// A .docx is a zip with files in it that point at each other.
struct Package {
    zip: zip::ZipArchive<std::fs::File>,
    /// The name of each file, as it is looked for and as it is.
    names: HashMap<String, String>,
}

/// Some programs write `Word\Document.xml`.
fn looked_for(name: &str) -> String {
    name.replace('\\', "/")
        .trim_start_matches('/')
        .to_lowercase()
}

/// The path of `target`, as the file `from` in the package says it.
fn beside(from: &str, target: &str) -> String {
    let mut path: Vec<&str> = match target.starts_with('/') {
        true => Vec::new(),
        false => from.split('/').rev().skip(1).collect(),
    };
    path.reverse();
    for piece in target.split('/') {
        match piece {
            "" | "." => {}
            ".." => {
                path.pop();
            }
            _ => path.push(piece),
        }
    }
    path.join("/")
}

impl Package {
    fn open(path: &Path) -> Result<Package> {
        let mut file =
            std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let mut start = [0; 4];
        let old = file.read(&mut start).is_ok() && start == [0xd0, 0xcf, 0x11, 0xe0];
        let name = path.display();
        if old {
            bail!(
                "{name} is an old Word file, or one with a password. Open it in Word, save it as a new .docx without a password, and bring that in"
            );
        }
        let zip = zip::ZipArchive::new(file)
            .map_err(|_| anyhow!("{name} isn't a Word file Grimoire can open"))?;
        let names = zip
            .file_names()
            .filter_map(|n| Some((looked_for(n.as_ref().ok()?), n.ok()?.into_owned())))
            .collect();
        Ok(Package { zip, names })
    }

    fn text(&mut self, name: &str) -> Result<Option<String>> {
        let Some(name) = self.names.get(&looked_for(name)) else {
            return Ok(None);
        };
        let damaged = || anyhow!("this Word file is damaged, so it can't be read");
        let file = self.zip.by_name(name).map_err(|_| damaged())?;
        let raw = read_limited(file).map_err(|e| match e.is::<std::io::Error>() {
            true => damaged(),
            false => e,
        })?;
        Ok(Some(decode(&raw)))
    }

    /// The file with the book in it: its name and its words.
    fn main(&mut self) -> Result<Option<(String, String)>> {
        // A book under the usual name is found without the list.
        let named = self.parts_of("").unwrap_or_default();
        let named = named.get("officeDocument").cloned();
        for name in named.into_iter().chain(["word/document.xml".into()]) {
            if let Some(xml) = self.text(&name)? {
                return Ok(Some((name, xml)));
            }
        }
        Ok(None)
    }

    /// The files that `name` points at, by their kind: "styles".
    fn parts_of(&mut self, name: &str) -> Result<HashMap<String, String>> {
        let file = name.rsplit('/').next().unwrap_or_default();
        let list = beside(name, &format!("_rels/{file}.rels"));
        let Some(xml) = self.text(&list)? else {
            return Ok(HashMap::new());
        };
        let doc = parse(&xml, "the list of parts in this Word file")?;
        let parts = doc.root_element();
        Ok(parts
            .children()
            .filter(|r| r.attribute("TargetMode") != Some("External"))
            .filter_map(|r| {
                let kind = r.attribute("Type")?.rsplit('/').next()?;
                Some((kind.to_string(), beside(name, r.attribute("Target")?)))
            })
            .collect())
    }
}

// ---- Words for its XML ----------------------------------------------------

/// The name of an element of Word's own, or "" for one of another kind.
fn word<'a>(n: Xml<'a, '_>) -> &'a str {
    match n.tag_name().namespace() {
        Some(space) if WORD.contains(&space) => n.tag_name().name(),
        _ => "",
    }
}

fn child<'a, 'i>(n: Xml<'a, 'i>, name: &str) -> Option<Xml<'a, 'i>> {
    n.children().find(|c| word(*c) == name)
}

fn attr<'a>(n: Xml<'a, '_>, name: &str) -> Option<&'a str> {
    n.attributes()
        .find(|a| a.name() == name && a.namespace().is_none_or(|space| WORD.contains(&space)))
        .map(|a| a.value())
}

/// What the child `name` says: `<w:pStyle w:val="Heading1"/>`.
fn val<'a>(n: Xml<'a, '_>, name: &str) -> Option<&'a str> {
    attr(child(n, name)?, "val")
}

fn number<T: std::str::FromStr>(n: Xml, name: &str) -> Option<T> {
    val(n, name)?.trim().parse().ok()
}

/// Whether `<w:i/>` and its like are on, off or not there.
fn switch(props: Option<Xml>, name: &str) -> Option<bool> {
    let n = child(props?, name)?;
    Some(!matches!(
        attr(n, "val"),
        Some("0" | "false" | "off" | "none")
    ))
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum WordId<'a> {
    Decimal(i64),
    Literal(&'a str),
}

impl<'a> WordId<'a> {
    fn read(node: Xml<'a, '_>) -> Option<Self> {
        attr(node, "id").map(Self::parse)
    }

    fn parse(id: &'a str) -> Self {
        id.trim().parse().map_or(Self::Literal(id), Self::Decimal)
    }

    fn canonical(id: &'a str) -> String {
        match WordId::parse(id) {
            Self::Decimal(id) => id.to_string(),
            Self::Literal(id) => id.to_owned(),
        }
    }
}

/// Two with one number are both kept.
fn by_id<'a, 'i>(doc: Option<&'a Document<'i>>, name: &str) -> ById<'a, 'i> {
    let mut out = ById::new();
    for n in doc.into_iter().flat_map(|d| d.descendants()) {
        if word(n) == name
            && let Some(id) = WordId::read(n)
        {
            out.entry(id).or_default().push(n);
        }
    }
    out
}

// ---- Styles and lists -----------------------------------------------------

#[derive(Default)]
struct Style {
    /// Word translates a style's id, but never its name: "heading 1".
    name: String,
    based_on: Option<String>,
    outline: Option<u8>,
    look: [Option<bool>; 2],
    underlined: Option<bool>,
    list: ListRef,
}

/// The list that numbers a paragraph, and its level in it.
#[derive(Default, Clone)]
struct ListRef {
    id: Option<String>,
    level: Option<u8>,
}

impl ListRef {
    fn read(props: Option<Xml>) -> ListRef {
        let list = props.and_then(|p| child(p, "numPr"));
        ListRef {
            id: list.and_then(|n| val(n, "numId")).map(WordId::canonical),
            level: list
                .and_then(|n| val(n, "ilvl"))
                .map(|n| n.parse().unwrap_or(u8::MAX)),
        }
    }
}

#[derive(Default)]
struct Styles {
    by_id: HashMap<String, Style>,
    /// The style of a paragraph that names none. How it looks is how the
    /// whole book looks, so it is no sign of anything.
    usual: String,
}

impl Styles {
    fn read(doc: &Document) -> Styles {
        let mut out = Styles::default();
        for s in doc.descendants().filter(|n| word(*n) == "style") {
            let Some(id) = attr(s, "styleId") else {
                continue;
            };
            let kind = attr(s, "type").unwrap_or("paragraph");
            if kind == "paragraph" && matches!(attr(s, "default"), Some("1" | "true" | "on")) {
                out.usual = id.to_string();
            }
            let name = val(s, "name").unwrap_or("").to_lowercase();
            let (props, para) = (child(s, "rPr"), child(s, "pPr"));
            let named = |means: &str| (kind == "character" && name == means).then_some(true);
            let style = Style {
                based_on: val(s, "basedOn").map(String::from),
                outline: para.and_then(|p| number(p, "outlineLvl")),
                look: [
                    switch(props, "i").or(named("emphasis")),
                    switch(props, "b").or(named("strong")),
                ],
                // That line says where a link is, and nothing about its words.
                underlined: match name.as_str() {
                    "hyperlink" | "followedhyperlink" => Some(false),
                    _ => switch(props, "u"),
                },
                list: ListRef::read(para),
                name,
            };
            out.by_id.insert(id.to_string(), style);
        }
        out
    }

    /// The style `id` and the ones it is based on.
    fn chain<'s>(&'s self, id: &str) -> impl Iterator<Item = (&'s str, &'s Style)> {
        let find = |id: &str| self.by_id.get_key_value(id).map(|(id, s)| (id.as_str(), s));
        std::iter::successors(find(id), move |(_, s)| find(s.based_on.as_deref()?)).take(20)
    }

    /// Whether `id` is a heading, and how deep: 0 is the book's title.
    fn level(&self, id: &str) -> Option<u8> {
        if !self.by_id.contains_key(id) {
            return usual_heading(id);
        }
        for (at, (_, s)) in self.chain(id).enumerate() {
            if s.name == "title" {
                return (at == 0).then_some(0);
            }
            let level = s.name.strip_prefix("heading ");
            if let Some(level) = level.and_then(|n| n.trim().parse().ok())
                && (1..=9).contains(&level)
            {
                return Some(level);
            }
            if let Some(outline) = s.outline {
                return (outline < 9).then_some(outline + 1);
            }
        }
        None
    }

    /// Whether `id` is what Grimoire and others call the line with a chapter's
    /// name, under its number.
    fn names_a_chapter(&self, id: &str) -> bool {
        let name = self.by_id.get(id).map_or(id, |s| &s.name);
        name.replace(' ', "").eq_ignore_ascii_case("chaptertitle")
    }

    /// Whether `id` is a style for what stands apart from the story: a letter
    /// that somebody reads, a song.
    fn sets_apart(&self, id: &str) -> bool {
        const WORDS: [&str; 5] = ["verse", "poem", "poetry", "epigraph", "extract"];
        let apart = |name: &str| {
            name.contains("quot")
                || name.replace(' ', "") == "blocktext"
                || name.split_whitespace().any(|w| WORDS.contains(&w))
        };
        if self.by_id.contains_key(id) {
            self.chain(id).any(|(_, s)| apart(&s.name))
        } else {
            apart(&id.to_lowercase())
        }
    }

    /// Whether such a style says anything in this file. One that most of the
    /// book is written in is only how the book looks.
    fn quote_some_of(&self, doc: &Document) -> bool {
        let (mut apart, mut all) = (0, 0);
        for p in doc.descendants().filter(|n| word(*n) == "p") {
            let says = |n: Xml| word(n) == "t" && n.text().is_some_and(|t| !t.trim().is_empty());
            if p.descendants().any(says) {
                let style = child(p, "pPr").and_then(|p| val(p, "pStyle"));
                apart += usize::from(style.is_some_and(|id| self.sets_apart(id)));
                all += 1;
            }
        }
        apart * 2 <= all
    }

    fn look(&self, id: Option<&str>) -> Look {
        [0, 1].map(|kind| {
            self.chain(id.unwrap_or_default())
                .filter(|(id, _)| *id != self.usual)
                .find_map(|(_, s)| s.look[kind])
                .unwrap_or(false)
        })
    }

    fn underlined(&self, id: Option<&str>) -> Option<bool> {
        self.chain(id.unwrap_or_default())
            .filter(|(id, _)| *id != self.usual)
            .find_map(|(_, s)| s.underlined)
    }

    fn list(&self, id: Option<&str>) -> ListRef {
        let chain = || self.chain(id.unwrap_or(&self.usual)).map(|(_, s)| &s.list);
        ListRef {
            id: chain().find_map(|l| l.id.clone()),
            level: chain().find_map(|l| l.level),
        }
    }
}

/// What Word and web word processors call their headings, for a file with no
/// list of styles.
fn usual_heading(id: &str) -> Option<u8> {
    if id.eq_ignore_ascii_case("title") {
        return Some(0);
    }
    id.strip_prefix("Heading")
        .and_then(|n| n.parse::<u8>().ok())
        .filter(|n| (1..=9).contains(n))
}

/// What a list writes before its paragraphs at one level: "Chapter %1", and
/// the kind of number that takes the place of `%1`.
struct ListLevel {
    restart: Option<u8>,
    start: usize,
    /// None: it's longer than any that Word makes.
    text: Option<String>,
    kind: String,
    style: Option<String>,
}

impl ListLevel {
    fn read(level: Xml) -> Self {
        let text = val(level, "lvlText").unwrap_or("");
        Self {
            restart: number(level, "lvlRestart"),
            // The format's own rule, and Word's.
            start: number(level, "start").unwrap_or(0),
            text: (text.chars().count() <= MAX_LIST_TEXT).then(|| text.to_string()),
            kind: val(level, "numFmt").unwrap_or("decimal").to_string(),
            style: val(level, "pStyle").map(String::from),
        }
    }
}

struct LevelOverride {
    start: Option<usize>,
    level: Option<ListLevel>,
}

/// The lists by number, each with the plan it follows, and the levels of each plan. Lists with one
/// plan count on from each other.
#[derive(Default)]
struct Lists {
    plans: HashMap<String, String>,
    levels: HashMap<(String, u8), ListLevel>,
    /// The list styles that plans have their levels from, and the plan that
    /// each style is.
    styled: HashMap<String, String>,
    styles: HashMap<String, String>,
    /// The list that each list style names. It can change some of the plan.
    named: HashMap<String, String>,
    overrides: HashMap<String, [Option<LevelOverride>; 9]>,
}

impl Lists {
    fn read(doc: &Document) -> Lists {
        let mut out = Lists::default();
        for n in doc.descendants() {
            match word(n) {
                "num" => {
                    if let (Some(id), Some(plan)) = (attr(n, "numId"), val(n, "abstractNumId")) {
                        let id = WordId::canonical(id);
                        out.plans.insert(id.clone(), WordId::canonical(plan));
                        for change in n.children().filter(|c| word(*c) == "lvlOverride") {
                            if let Some(at @ 0..=8) =
                                attr(change, "ilvl").and_then(|s| s.parse::<usize>().ok())
                            {
                                let start = number(change, "startOverride");
                                let level = child(change, "lvl").map(ListLevel::read);
                                if start.is_some() || level.is_some() {
                                    out.overrides.entry(id.clone()).or_default()[at] =
                                        Some(LevelOverride { start, level });
                                }
                            }
                        }
                    }
                }
                "abstractNum" => {
                    let Some(plan) = attr(n, "abstractNumId") else {
                        continue;
                    };
                    if let Some(style) = val(n, "numStyleLink") {
                        out.styled
                            .insert(WordId::canonical(plan), style.to_string());
                    }
                    if let Some(style) = val(n, "styleLink") {
                        out.styles
                            .insert(style.to_string(), WordId::canonical(plan));
                    }
                    for level in n.children().filter(|c| word(*c) == "lvl") {
                        let Some(at) = attr(level, "ilvl").and_then(|n| n.parse().ok()) else {
                            continue;
                        };
                        out.levels
                            .insert((WordId::canonical(plan), at), ListLevel::read(level));
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn start(&self, list: &str, at: u8) -> usize {
        let start = |list| self.overridden(list, at)?.start;
        start(list)
            .or_else(|| start(self.linked(list)?))
            .unwrap_or_else(|| self.planned(list, at).map_or(1, |level| level.start))
    }

    /// The list that this one has its levels from, by way of a list style.
    fn linked(&self, list: &str) -> Option<&str> {
        let style = self.styled.get(self.plans.get(list)?)?;
        Some(self.named.get(style)?.as_str())
    }

    fn overridden(&self, list: &str, at: u8) -> Option<&LevelOverride> {
        self.overrides.get(list)?.get(usize::from(at))?.as_ref()
    }

    fn level(&self, list: &str, at: u8) -> Option<&ListLevel> {
        let changed = |list| self.overridden(list, at)?.level.as_ref();
        if let Some(level) = changed(list) {
            return Some(level);
        }
        let plan = self.plans.get(list)?;
        if !self.levels.contains_key(&(plan.clone(), at))
            && let Some(level) = self.linked(list).and_then(changed)
        {
            return Some(level);
        }
        self.planned(list, at)
    }

    /// The level as the plan has it. Where a list changes one, Word still goes
    /// by the plan for where it starts, and for when it starts again.
    fn planned(&self, list: &str, at: u8) -> Option<&ListLevel> {
        let plan = self.plans.get(list)?;
        self.levels.get(&(plan.clone(), at)).or_else(|| {
            let plan = self.styles.get(self.styled.get(plan)?)?;
            self.levels.get(&(plan.clone(), at))
        })
    }

    fn style_level(&self, list: &str, style: &str) -> Option<u8> {
        (0..=8).find(|&at| self.level(list, at).and_then(|l| l.style.as_deref()) == Some(style))
    }
}

/// `n` as a list writes it.
fn counted_as(kind: &str, n: usize) -> String {
    match kind {
        // A start supplied by a file must not expand into millions of Cs.
        "upperRoman" | "lowerRoman" if (1..=3999).contains(&n) => {
            let roman = crate::export::to_roman(n);
            if kind == "lowerRoman" {
                roman.to_ascii_lowercase()
            } else {
                roman
            }
        }
        "upperLetter" | "lowerLetter" if n > 0 && (n - 1) / 26 < MAX_LIST_TEXT => {
            let alphabet = if kind == "lowerLetter" { b'a' } else { b'A' };
            let letter = char::from(alphabet + ((n - 1) % 26) as u8);
            letter.to_string().repeat(1 + (n - 1) / 26)
        }
        "cardinalText" => crate::manuscript::numbered("", n).trim().to_string(),
        _ => n.to_string(),
    }
}

// ---- The words ------------------------------------------------------------

/// What stands in a paragraph, in the order it is read.
enum Piece {
    Words(Run),
    /// A new line, or a new page.
    Line,
    /// A line drawn across the page.
    Rule,
    /// An ornament from a font of pictures.
    Ornament,
    Comment(String),
    /// The label of a footnote or an endnote: `docx-7`.
    Note(String),
}

/// What was found in a paragraph, and what comes after it.
#[derive(Default)]
struct Found<'a, 'i> {
    pieces: Vec<Piece>,
    /// Whether its style sets it apart from the story.
    apart: bool,
    /// Text boxes that hang on it.
    boxes: Vec<Xml<'a, 'i>>,
}

/// How the words in this place look.
#[derive(Clone, Copy, Default)]
struct Place {
    paragraph: Look,
    here: Look,
    /// Whether the paragraph's style draws a line under its words.
    underlined: bool,
    in_a_link: bool,
}

struct Reader<'a, 'i> {
    styles: Styles,
    lists: Lists,
    /// Footnotes and endnotes.
    notes: [ById<'a, 'i>; 2],
    comments: ById<'a, 'i>,
    /// A comment that is mentioned inside another one isn't followed.
    in_a_comment: bool,
    /// Whether the words of a note are being read, and whether one of them had
    /// a note of its own. No export can print that.
    in_a_note: bool,
    nested: bool,
    chunk: bool,
    /// How far each list has counted, level by level.
    counted: HashMap<String, [Option<usize>; 9]>,
    /// The levels of each list that have been used.
    begun: HashSet<(String, u8)>,
    /// How much the lists have written, all together.
    listed: usize,
    /// Whether one of them writes more before an item than is read.
    too_long: bool,
    /// The labels of the notes that are referred to, and the ones among them
    /// that are still to be read.
    noted: HashSet<String>,
    /// The places of the notes that aren't numbered in the file.
    odd: HashMap<(usize, &'a str), usize>,
    waiting: VecDeque<(String, Vec<Xml<'a, 'i>>)>,
    /// The start of the next paragraph: a big first letter that Word keeps in
    /// a frame of its own, or words whose Enter was deleted.
    carried: Vec<Piece>,
    /// Whether this file's styles for quotes are used for quotes.
    quotes: bool,
    /// Where the next line of a quote would go: `out` had this many blocks
    /// when the last one was read.
    quoted: Option<usize>,
    out: Vec<Block>,
}

impl<'a, 'i> Reader<'a, 'i> {
    /// Read the paragraphs in `n`, in tables and frames too.
    fn blocks(&mut self, n: Xml<'a, 'i>) {
        let mut rest = n.children().filter(|c| c.is_element()).peekable();
        while let Some(c) = rest.next() {
            match word(c) {
                "altChunk" => self.chunk = true,
                "p" => {
                    let next = rest
                        .peek()
                        .is_some_and(|n| word(*n) == "p" && line_under(*n));
                    self.paragraph(c, !next);
                }
                "del" | "moveFrom" => {}
                "tbl" => {
                    self.finish_paragraph(None, false, Found::default());
                    self.blocks(c);
                }
                "tc" => self.inside(c),
                _ => self.blocks(chosen(c)),
            }
        }
    }

    /// The same for a cell or a text box: its last words don't run on in
    /// the text around it.
    fn inside(&mut self, n: Xml<'a, 'i>) {
        let carried = std::mem::take(&mut self.carried);
        self.blocks(n);
        self.finish_paragraph(None, false, Found::default());
        self.carried = carried;
    }

    fn paragraph(&mut self, p: Xml<'a, 'i>, last_of_its_kind: bool) {
        let props = child(p, "pPr");
        let style = props.and_then(|p| val(p, "pStyle"));
        let look = self.styles.look(style);
        let mut found = Found {
            apart: self.quotes && style.is_some_and(|id| self.styles.sets_apart(id)),
            ..Found::default()
        };
        let place = Place {
            paragraph: look,
            here: look,
            underlined: self.styles.underlined(style).unwrap_or(false),
            in_a_link: false,
        };
        self.words(p, place, &mut found);

        let mark = props.and_then(|p| child(p, "rPr"));
        let joined = ["del", "moveFrom"].map(|gone| mark.and_then(|m| child(m, gone)));
        let big_letter = props
            .and_then(|p| child(p, "framePr"))
            .and_then(|f| attr(f, "dropCap"))
            .is_some_and(|kind| kind != "none");
        if big_letter || joined.iter().any(Option::is_some) {
            self.carried.append(&mut found.pieces);
            if found.boxes.is_empty() {
                return;
            }
            let pieces = std::mem::take(&mut self.carried);
            self.finish_paragraph(None, false, found);
            self.carried = pieces;
            return;
        }

        let level = match props.and_then(|p| number::<u8>(p, "outlineLvl")) {
            Some(outline) => (outline < 9).then_some(outline + 1),
            None => style.and_then(|id| self.styles.level(id)),
        };
        let own = ListRef::read(props);
        let styled = self.styles.list(style);
        let number = own.id.or(styled.id).filter(|id| id != "0").and_then(|id| {
            let at = own
                .level
                .or_else(|| {
                    let style = style.unwrap_or(&self.styles.usual);
                    self.lists.style_level(&id, style).or_else(|| {
                        self.styles
                            .chain(style)
                            .skip(1)
                            .find_map(|(style, _)| self.lists.style_level(&id, style))
                    })
                })
                .or(styled.level)
                .unwrap_or(level.unwrap_or(1).saturating_sub(1));
            if at >= 9 {
                return None;
            }
            let kind = self.lists.level(&id, at).map(|plan| plan.kind.as_str());
            if level.is_some() {
                return Some(self.count(id, at));
            }
            match kind {
                Some("bullet") => {
                    // Advance Word's list state even when WrOS shows a plain bullet.
                    self.count(id, at);
                    Some("•".to_owned())
                }
                Some(kind) if kind != "none" => Some(self.count(id, at)),
                _ => None,
            }
        });
        let heading = level.map(|level| {
            (
                level,
                number
                    .as_ref()
                    .map(|n| n.trim_end_matches([':', '.', ')']).to_string()),
            )
        });
        if level.is_none()
            && let Some(number) = number.filter(|n| !n.is_empty())
        {
            self.listed += number.len();
            if within_limit(&mut 0, self.listed).is_ok() {
                found.pieces.insert(
                    0,
                    Piece::Words(Run {
                        text: format!("{number} "),
                        italic: false,
                        bold: false,
                    }),
                );
            }
        }
        let before = self.out.len();
        let noted = found.pieces.iter().any(|p| matches!(p, Piece::Note(_)));
        self.finish_paragraph(heading, last_of_its_kind && line_under(p), found);
        if !noted && style.is_some_and(|id| self.styles.names_a_chapter(id)) {
            self.name_the_chapter(before);
        }
    }

    /// The one line that was read since `before` is the name of the chapter
    /// whose number stands right above it.
    fn name_the_chapter(&mut self, before: usize) {
        if let Some((Block::Heading(_, number), [Block::Para(name)])) =
            (self.out.split_at_mut_checked(before))
                .and_then(|(above, new)| Some((above.last_mut()?, new)))
            && let Some(whole) = one_line(name).and_then(|name| named(number, &name))
        {
            *number = whole;
            self.out.truncate(before);
        }
    }

    /// The next number of the list `id` at its level `at`, as Word writes it
    /// before the paragraph: "Chapter 3".
    fn count(&mut self, id: String, at: u8) -> String {
        let this = self.lists.level(&id, at).map(|l| l.text.clone());
        // A level that the plan leaves out counts for its list alone.
        let counter = match (&this, self.lists.plans.get(&id)) {
            (Some(_), Some(plan)) => format!("plan {plan}"),
            _ => format!("list {id}"),
        };
        let counts = self.counted.entry(counter).or_default();
        // A list that says where it starts does so once. Its plan counts on
        // from there, whichever of its lists comes next.
        let first = self.begun.insert((id.clone(), at));
        let own = self.lists.overridden(&id, at).and_then(|o| o.start);
        counts[at as usize] = Some(match (own.filter(|_| first), counts[at as usize]) {
            (Some(start), _) => start,
            (None, Some(last)) => last.saturating_add(1),
            (None, None) => self.lists.start(&id, at),
        });
        for (k, count) in counts.iter_mut().enumerate().skip(at as usize + 1) {
            // Word numbers restart levels from one. Zero means never.
            let restart = self
                .lists
                .planned(&id, k as u8)
                .and_then(|l| l.restart)
                .unwrap_or(k as u8);
            if at < restart {
                *count = None;
            }
        }
        let value = |k| counts[k as usize].unwrap_or_else(|| self.lists.start(&id, k));
        let Some(text) = this else {
            return value(at).to_string();
        };
        let Some(mut text) = text else {
            self.too_long = true;
            return String::new();
        };
        // Word leaves out a label that wants the number of a deeper level.
        if (at + 2..=9).any(|n| text.contains(&format!("%{n}"))) {
            return String::new();
        }
        for k in 0..=at {
            let kind = self.lists.level(&id, k).map_or("", |l| &l.kind);
            let n = value(k);
            text = text.replace(&format!("%{}", k + 1), &counted_as(kind, n));
        }
        text.trim().to_string()
    }

    /// Put a paragraph that was read in the draft. `heading` is its level and
    /// what a list writes before it; `ruled` says that a line is drawn under
    /// it.
    fn finish_paragraph(
        &mut self,
        heading: Option<(u8, Option<String>)>,
        ruled: bool,
        found: Found<'a, 'i>,
    ) {
        let mut pieces = std::mem::take(&mut self.carried);
        pieces.extend(found.pieces);
        let before = self.out.len();
        let under_a_quote = self.quoted.take() == Some(before);
        match heading {
            Some((level, number)) => self.heading(level, number, pieces),
            None => {
                if ruled {
                    pieces.push(Piece::Rule);
                }
                self.lines(pieces);
                if found.apart {
                    self.quote(before, under_a_quote);
                }
            }
        }
        for text in found.boxes {
            self.inside(text);
        }
    }

    fn heading(&mut self, level: u8, number: Option<String>, pieces: Vec<Piece>) {
        self.listed += number.as_ref().map_or(0, String::len);
        // Past the limit the whole draft is refused at the end.
        let number = number.filter(|_| within_limit(&mut 0, self.listed).is_ok());
        let mut notes = Vec::new();
        let mut text = String::new();
        let mut ruled = false;
        let mut next_line = false;
        let mut comments = Vec::new();
        for piece in pieces {
            match piece {
                Piece::Words(run) => {
                    // "Chapter One" and "The Door" on two lines of one heading.
                    if next_line && !run.text.trim().is_empty() {
                        text.truncate(text.trim_end().len());
                        let sign = text.ends_with(|c: char| !c.is_alphanumeric());
                        text.push_str(if sign || text.is_empty() { " " } else { ": " });
                        next_line = false;
                    }
                    text.push_str(&run.text);
                }
                Piece::Line => next_line = true,
                Piece::Rule | Piece::Ornament => ruled = true,
                Piece::Comment(note) => comments.push(note),
                Piece::Note(at) => notes.push(at),
            }
        }
        let words = text.trim();
        let text = match number {
            _ if !words.is_empty() => words.split_whitespace().collect::<Vec<_>>().join(" "),
            Some(number) => number,
            None => String::new(),
        };
        let named = !text.is_empty();
        if named {
            self.out.push(match level {
                0 => Block::Title(text),
                _ => Block::Heading(level, text),
            });
        } else if ruled {
            self.out.push(Block::Break);
        }
        self.out.extend(comments.into_iter().map(|comment| {
            if named {
                Block::HeadingNote(comment, vec![])
            } else {
                Block::Para(comment)
            }
        }));
        self.references(notes, named);
    }

    /// A heading becomes a name in the outline, so the notes on it stand
    /// under it.
    fn references(&mut self, notes: Vec<String>, heading: bool) {
        if !notes.is_empty() {
            let text = notes
                .iter()
                .map(|label| format!("[^{label}]"))
                .collect::<Vec<_>>();
            let text = text.join(" ");
            self.out.push(if heading {
                Block::HeadingNote(text, notes)
            } else {
                Block::Noted(text, notes)
            });
        }
    }

    /// The lines of a paragraph. In a scene each of them is a paragraph, so
    /// each has its own marks, and one that is a scene break or a chapter
    /// stands alone.
    fn lines(&mut self, pieces: Vec<Piece>) {
        let several = pieces.iter().any(|p| matches!(p, Piece::Line));
        let before = self.out.len();
        let mut noted = false;
        let mut para: Vec<String> = Vec::new();
        let mut references = Vec::new();
        let mut line: Vec<Piece> = Vec::new();
        for piece in pieces.into_iter().chain([Piece::Line]) {
            if !matches!(piece, Piece::Line | Piece::Rule) {
                line.push(piece);
                continue;
            }
            let read = Line::of(std::mem::take(&mut line));
            noted |= !read.notes.is_empty();
            let alone = read.is_break || (is_heading_line(&read.words) && (several || read.noted));
            if alone || read.text.is_empty() {
                self.push(&mut para, &mut references);
            }
            match read {
                Line {
                    is_break: true,
                    comments,
                    notes,
                    ..
                } => {
                    self.out.push(Block::Break);
                    self.out.extend(comments.into_iter().map(Block::Para));
                    self.references(notes, false);
                }
                read if alone => {
                    self.out.push(Block::Para(read.marked));
                    let comments = read.comments.into_iter();
                    self.out
                        .extend(comments.map(|comment| Block::HeadingNote(comment, vec![])));
                    self.references(read.notes, true);
                }
                read if !read.text.is_empty() => {
                    para.push(read.text);
                    references.extend(read.notes);
                }
                _ => {}
            }
            if matches!(piece, Piece::Rule) {
                self.push(&mut para, &mut references);
                self.out.push(Block::Break);
            }
        }
        // A name with a footnote stays a line of its own, or the note would be
        // in the name.
        if self.out.len() == before + 1 && !noted {
            name_the_heading(&mut self.out, &mut para, &HashSet::new());
        }
        self.push(&mut para, &mut references);
    }

    /// What was read since `before` is a quote, or one line of it: a song has
    /// a paragraph for each line, and an empty one between two verses.
    fn quote(&mut self, before: usize, goes_on: bool) {
        for block in &mut self.out[before..] {
            if let Block::Para(text) | Block::Noted(text, _) = block
                && !one_line(text).is_some_and(|t| is_heading_line(&t))
            {
                *text = format!("> {}", text.replace('\n', "\n> "));
            }
        }
        // A paragraph with more lines is a verse of its own.
        let (read, new) = self.out.split_at_mut(before);
        let [block] = new else { return };
        let (line, refs) = match block {
            Block::Para(line) => (line, None),
            Block::Noted(line, refs) => (line, Some(refs)),
            _ => return,
        };
        if !line.starts_with("> ") || line.contains('\n') {
            return;
        }
        if goes_on && let Some(above) = read.last_mut() {
            match above {
                Block::Para(text) if text.starts_with("> ") => {
                    text.push('\n');
                    text.push_str(line);
                    if let Some(refs) = refs {
                        *above = Block::Noted(std::mem::take(text), std::mem::take(refs));
                    }
                    self.out.truncate(before);
                }
                Block::Noted(text, labels) if text.starts_with("> ") => {
                    text.push('\n');
                    text.push_str(line);
                    if let Some(refs) = refs {
                        labels.append(refs);
                    }
                    self.out.truncate(before);
                }
                _ => {}
            }
        }
        self.quoted = Some(self.out.len());
    }

    fn push(&mut self, para: &mut Vec<String>, references: &mut Vec<String>) {
        if !para.is_empty() {
            let text = para.join("\n");
            self.out.push(if references.is_empty() {
                Block::Para(text)
            } else {
                Block::Noted(text, std::mem::take(references))
            });
            para.clear();
        }
    }

    /// Everything that is read in `n`, a paragraph or a piece of one.
    fn words(&mut self, n: Xml<'a, 'i>, place: Place, found: &mut Found<'a, 'i>) {
        let say = |found: &mut Found, text: &str| {
            found.pieces.push(Piece::Words(Run {
                text: text.to_string(),
                italic: place.here[0],
                bold: place.here[1],
            }));
        };
        let glyph = |found: &mut Found, glyph: Glyph| match glyph {
            Glyph::Text(text) => say(found, text),
            Glyph::Ornament => found.pieces.push(Piece::Ornament),
        };
        for c in n.children().filter(|c| c.is_element()) {
            match word(c) {
                // Words that tracked changes deleted, or moved elsewhere.
                "del" | "moveFrom" => {}
                "pPr" | "rPr" | "sdtPr" | "instrText" | "delText" => {}
                "r" => {
                    let here = self.look_of(c, place);
                    self.words(c, Place { here, ..place }, found);
                }
                "hyperlink" => {
                    let in_a_link = true;
                    self.words(c, Place { in_a_link, ..place }, found);
                }
                "t" => {
                    let text = c.text().unwrap_or("").replace(['\n', '\r', '\t'], " ");
                    let fonts = child(n, "rPr").and_then(|props| child(props, "rFonts"));
                    let font = fonts.and_then(|f| attr(f, "ascii").or_else(|| attr(f, "hAnsi")));
                    let mut start = 0;
                    if let Some(font) = font.filter(|f| f.eq_ignore_ascii_case("Wingdings")) {
                        for (at, ch) in text.char_indices() {
                            if let Some(sign) = sign(font, ch) {
                                say(found, &text[start..at]);
                                glyph(found, sign);
                                start = at + ch.len_utf8();
                            }
                        }
                    }
                    say(found, &text[start..]);
                }
                "tab" | "ptab" => say(found, " "),
                "br" | "cr" => found.pieces.push(Piece::Line),
                "noBreakHyphen" => say(found, "-"),
                "sym" => {
                    let code = attr(c, "char").unwrap_or_default();
                    if let Some(ch) = u32::from_str_radix(code, 16).ok().and_then(char::from_u32) {
                        if let Some(sign) = sign(attr(c, "font").unwrap_or_default(), ch) {
                            glyph(found, sign);
                        } else {
                            say(found, ch.encode_utf8(&mut [0; 4]));
                        }
                    } else {
                        say(found, code);
                    }
                }
                // How a word is said, in small letters above it.
                "ruby" => {
                    let part = |name: &str| child(c, name);
                    if let Some(base) = part("rubyBase") {
                        self.words(base, place, found);
                    }
                    if let Some(above) = part("rt") {
                        say(found, "(");
                        self.words(above, place, found);
                        say(found, ")");
                    }
                }
                "footnoteReference" => self.note(0, c, found),
                "endnoteReference" => self.note(1, c, found),
                "commentReference" => self.comment(c, found),
                "txbxContent" => found.boxes.push(c),
                "" if c.tag_name().name() == "t" && is_math(c) => {
                    say(found, c.text().unwrap_or(""));
                }
                "" if c.tag_name().name() == "rect" && is_rule(c) => {
                    found.pieces.push(Piece::Rule);
                }
                _ => self.words(chosen(c), place, found),
            }
        }
    }

    fn look_of(&self, run: Xml, place: Place) -> Look {
        let props = child(run, "rPr");
        let id = props.and_then(|p| val(p, "rStyle"));
        let style = self.styles.look(id);
        // Italics in a letter that is all in italics stand upright.
        let look = |kind: usize, name: &str| {
            switch(props, name).unwrap_or(place.paragraph[kind] != style[kind])
        };
        // A typescript has a line under the words that a book has in italics.
        let underlined = !place.in_a_link
            && switch(props, "u")
                .or_else(|| self.styles.underlined(id))
                .unwrap_or(place.underlined);
        [look(0, "i") || underlined, look(1, "b")]
    }

    /// The place of a footnote or an endnote. Its words come in once, however
    /// often it's referred to.
    fn note(&mut self, kind: usize, at: Xml<'a, 'i>, found: &mut Found) {
        if self.in_a_note {
            self.nested = true;
            return;
        }
        let id = WordId::read(at).unwrap_or(WordId::Literal(""));
        // A label is a number, whatever the file says.
        let number = match id {
            WordId::Decimal(id) => id.to_string(),
            WordId::Literal(id) => {
                let next = self.odd.len() + 1;
                match *self.odd.entry((kind, id)).or_insert(next) {
                    1 => "unknown".into(),
                    n => format!("unknown-{n}"),
                }
            }
        };
        let label = format!("docx-{}{number}", ["", "end-"][kind]);
        if self.noted.insert(label.clone()) {
            let these = self.notes[kind].remove(&id).unwrap_or_default();
            self.waiting.push_back((label.clone(), these));
        }
        found.pieces.push(Piece::Note(label));
    }

    /// A comment is a note, in the place where it was made.
    fn comment(&mut self, at: Xml<'a, 'i>, found: &mut Found) {
        if self.in_a_comment {
            return;
        }
        let these = WordId::read(at).and_then(|id| self.comments.remove(&id));
        for comment in these.into_iter().flatten() {
            self.in_a_comment = true;
            let words = self.apart(comment).join(" ").replace('\n', " ");
            self.in_a_comment = false;
            if words.trim().is_empty() {
                continue;
            }
            let who = attr(comment, "author").unwrap_or("").trim();
            let who = if who.is_empty() { "Comment" } else { who };
            let who = marked(&[Run {
                text: who.to_owned(),
                italic: false,
                bold: false,
            }]);
            found
                .pieces
                .push(Piece::Comment(format!("%% {who}: {} %%", words.trim())));
        }
    }

    /// The paragraphs in `n`, which isn't a part of the text around it.
    fn apart(&mut self, n: Xml<'a, 'i>) -> Vec<String> {
        let out = std::mem::take(&mut self.out);
        let quoted = self.quoted.take();
        self.inside(n);
        self.quoted = quoted;
        std::mem::replace(&mut self.out, out)
            .into_iter()
            .filter_map(|b| match b {
                Block::Title(t) | Block::Heading(_, t) if self.in_a_comment => {
                    Some(marked(&[Run {
                        text: t,
                        italic: false,
                        bold: false,
                    }]))
                }
                Block::Title(t)
                | Block::Heading(_, t)
                | Block::Para(t)
                | Block::Code(t)
                | Block::Noted(t, _)
                | Block::HeadingNote(t, _) => Some(t),
                Block::Break => None,
            })
            .collect()
    }
}

/// One line of a paragraph.
struct Line {
    /// Its words, with no marks.
    words: String,
    /// The same with marks, and without the comments.
    marked: String,
    /// All of it, as it goes in a scene.
    text: String,
    comments: Vec<String>,
    notes: Vec<String>,
    noted: bool,
    is_break: bool,
}

impl Line {
    fn of(pieces: Vec<Piece>) -> Line {
        let mut text = String::new();
        let mut comments = Vec::new();
        let mut notes = Vec::new();
        let mut ornament = false;
        let mut all: Vec<Run> = Vec::new();
        let mut runs: Vec<Run> = Vec::new();
        for piece in pieces {
            match piece {
                Piece::Words(run) => runs.push(run),
                Piece::Ornament => ornament = true,
                Piece::Comment(note) => {
                    text.push_str(&marked(&runs));
                    all.append(&mut runs);
                    let gap = !text.is_empty() && !text.ends_with(' ');
                    text.push_str(if gap { " " } else { "" });
                    text.push_str(&note);
                    comments.push(note);
                }
                Piece::Note(at) => {
                    text.push_str(&marked(&runs));
                    all.append(&mut runs);
                    use std::fmt::Write as _;
                    let _ = write!(text, "[^{at}]");
                    notes.push(at);
                }
                Piece::Line | Piece::Rule => {}
            }
        }
        text.push_str(&marked(&runs));
        all.append(&mut runs);
        let words: String = all.iter().map(|r| r.text.as_str()).collect();
        let words = words.trim().to_string();
        Line {
            is_break: is_break(&words) || (words.is_empty() && ornament),
            marked: marked(&all).trim().to_string(),
            text: text.trim().to_string(),
            noted: !comments.is_empty() || !notes.is_empty(),
            words,
            comments,
            notes,
        }
    }
}

fn marked(runs: &[Run]) -> String {
    let plain = |r: &Run| !r.italic && !r.bold && !r.text.contains(['*', '_', '\\', '%']);
    let mut letters = runs.iter().flat_map(|r| r.text.chars());
    let first = letters.find(|c| !c.is_whitespace());
    // Most of a book has nothing to mark, and it can be one long line.
    let text: String = if runs.iter().all(plain) && !matches!(first, Some('#' | '>')) {
        runs.iter().map(|r| r.text.as_str()).collect()
    } else {
        let mut text = written(&typed_marks(runs));
        // At the end of a line it would say that the paragraph goes on, and
        // before the sign of a note that it's only a bracket.
        if crate::clean::goes_on(&text, true) {
            text.push('\\');
        }
        text
    };
    if !text.contains("[^") {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    for part in text.split_inclusive(']') {
        if let Some((before, label)) = part.strip_suffix(']').and_then(|s| s.rsplit_once("[^"))
            && !label.is_empty()
            && !label.contains(['[', '\r', '\n'])
        {
            out.push_str(before);
            out.push('\\');
            out.push_str(&part[before.len()..]);
        } else {
            out.push_str(part);
        }
    }
    out
}

/// Of words that a file has twice, for new and for old programs, the first.
fn chosen<'a, 'i>(n: Xml<'a, 'i>) -> Xml<'a, 'i> {
    if !word(n).is_empty() || n.tag_name().name() != "AlternateContent" {
        return n;
    }
    let has_words = |n: &Xml| n.descendants().any(|d| word(d) == "t");
    let kinds = || n.children().filter(|c| c.is_element());
    kinds()
        .find(has_words)
        .or_else(|| kinds().next())
        .unwrap_or(n)
}

/// Word makes a line under the paragraph above of `***` and Enter. One that
/// belongs to a style, or a box, is only how the page looks.
fn line_under(p: Xml) -> bool {
    let Some(borders) = child(p, "pPr").and_then(|p| child(p, "pBdr")) else {
        return false;
    };
    let drawn = |side: &str| {
        switch(Some(borders), side).unwrap_or(false) && val(borders, side) != Some("nil")
    };
    let empty = !p.descendants().any(|n| word(n) == "t");
    (drawn("bottom") || (empty && drawn("top"))) && !drawn("left") && !drawn("right")
}

/// The line across the page that web word processors draw.
fn is_rule(n: Xml) -> bool {
    n.attributes()
        .any(|a| a.name() == "hr" && matches!(a.value(), "t" | "true" | "1"))
}

fn is_math(n: Xml) -> bool {
    n.tag_name()
        .namespace()
        .is_some_and(|s| s.ends_with("/math"))
}

enum Glyph {
    Text(&'static str),
    Ornament,
}

/// Word gives Wingdings glyphs either as one byte or in the U+F000 range.
fn sign(font: &str, ch: char) -> Option<Glyph> {
    if !font.eq_ignore_ascii_case("Wingdings") {
        return None;
    }
    let code = u32::from(ch);
    let byte = if (0xf000..=0xf0ff).contains(&code) {
        code - 0xf000
    } else {
        code
    };
    Some(Glyph::Text(match byte {
        0x4a => "☺",
        0x4b => "😐",
        0x4c => "☹",
        0x9f => return Some(Glyph::Ornament),
        0xdf => "←",
        0xe0 => "→",
        0xe7 => "⇐",
        0xe8 => "⇒",
        0xf3 => "⇔",
        _ => return None,
    }))
}
