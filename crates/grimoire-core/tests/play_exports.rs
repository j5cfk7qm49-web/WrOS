//! Projects that a writer filled in random order go out as Word, EPUB,
//! Markdown and Typst. Every word has to be in each of them, in order, and
//! still there when Word and Markdown are brought back in as a new project.
#![cfg(test)]

#[path = "writer/alone.rs"]
mod alone;
mod writer;

use alone::Alone;
use grimoire_core::clean::{Block, Kind, Side};
use grimoire_core::export::{ExportOptions, export};
use grimoire_core::project::{self, Area, Project};
use grimoire_core::{import, typst_text};
use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization as _;
use writer::hunt::{Dice, Round, hunt};
use writer::model::{Fault, Text, fault, is_break, read_afresh, say};
use writer::page::{Hands, Page, Press, Scene, Words, any, detour};

/// What can go wrong in a file format, and still is only words on the page.
const HARD: [&str; 20] = [
    "a<b",
    "R&D",
    "<i>",
    "snake_case",
    "[sic]",
    "(c)",
    "5--6",
    "wait...",
    "it's",
    "\"so\"",
    "rock‑solid",
    "$5",
    "@you",
    "~ish",
    "`tick`",
    "50%",
    "a|b",
    "and/or",
    "«là»",
    "x=y",
];

/// The letters without what an export may set another way: spaces, the kind of
/// quotes and dashes, an accent in one sign or in two. Backticks and stars
/// that the page shows can be read as code and italics.
fn bare(words: &str) -> String {
    let mut out = String::new();
    for c in words.nfc() {
        match c {
            c if c.is_whitespace() || "*`\u{200b}\u{feff}\u{ad}".contains(c) => {}
            '‘' | '’' | '‚' | 'ʼ' => out.push('\''),
            '“' | '”' | '„' => out.push('"'),
            '…' => out.push_str("..."),
            '-' | '–' | '—' | '‑' | '‐' | '―' => {
                if !out.ends_with('-') {
                    out.push('-');
                }
            }
            c => out.push(c),
        }
    }
    // Compose again at the end so `bare` is idempotent: dropping a star between a
    // letter and its accent (`o*̈`) leaves them side by side but still apart, and
    // a second pass would join them. The EPUB and Markdown text is bared once
    // here and once more inside `in_order`, so without this the two passes differ
    // and a clean round reads as a lost word (seed 942653).
    out.nfc().collect()
}

/// The same with the spaces between words, each as one. A dash goes out with
/// none around it.
fn spaced(words: &str) -> String {
    let words: Vec<String> = words.split_whitespace().map(bare).collect();
    let words: Vec<&str> = (words.iter().map(String::as_str))
        .filter(|word| !word.is_empty())
        .collect();
    let joined = words.join(" ").replace(" -", "-").replace("- ", "-");
    // Stripping the spaces around a spaced dash can leave two dashes (`- -` ->
    // `--`) where the page and `bare` show one, so a clean round reads as words
    // running together (seed 805482). Collapse a run of dashes to a single one.
    let mut out = String::new();
    for c in joined.chars() {
        if c == '-' && out.ends_with('-') {
            continue;
        }
        out.push(c);
    }
    out
}

/// No two words of `want` became one, and none became one with what's before
/// or behind it. The number of a note may stand right behind a word.
fn apart(there: &str, want: &[String], at: &str) -> Result<(), Fault> {
    let there = spaced(there);
    // Every start where `words` sits, overlapping ones included: a word equal to
    // the end of the one before it (". . ." -> "solid d d o") puts an earlier,
    // rejected match over the clean one, and non-overlapping scanning would miss
    // that the phrase really is there whole.
    let alone = |words: &String| {
        let words = spaced(words);
        if words.is_empty() {
            return true;
        }
        if words.len() > there.len() {
            return false;
        }
        let joins = |c: Option<char>, edge: char| {
            c.is_some_and(|c| c.is_alphabetic() || (edge.is_numeric() && c.is_numeric()))
        };
        (0..=there.len() - words.len())
            .filter(|&k| there.is_char_boundary(k) && there[k..].starts_with(&words))
            .any(|k| {
                let (before, after) = (&there[..k], &there[k + words.len()..]);
                (words.starts_with('-')
                    || !joins(before.chars().next_back(), words.chars().next().unwrap()))
                    && (words.ends_with('-')
                        || !joins(after.chars().next(), words.chars().next_back().unwrap()))
            })
    };
    match want.iter().find(|words| !alone(words)) {
        Some(words) => fault(
            &format!("words run into each other in {at}"),
            format!("{}\nshould be in\n{there}\n", spaced(words)),
        ),
        None => Ok(()),
    }
}

#[test]
fn r13_short_paragraphs_count_once() {
    for (good, bad, want) in [
        ("a red lamp", "a a red lamp", ["a", "redlamp"]),
        ("red lamp ab", "red lamp ab ab", ["redlamp", "ab"]),
    ] {
        let want = want.map(String::from);
        assert!(in_order(good, &want, &[], "test").is_ok());
        assert!(in_order(bad, &want, &[], "test").is_err());
    }
}

#[test]
fn two_words_that_became_one_are_a_fault() {
    let want = ["the red lamp".to_string()];
    assert!(apart("So the red\nlamp went out.", &want, "a test").is_ok());
    assert!(apart("So the redlamp went out.", &want, "a test").is_err());
    let want = ["the red lamp".to_string(), "the blue sea".to_string()];
    assert!(apart("the red lamp1 the blue sea", &want, "a test").is_ok());
    assert!(apart("the red lampthe blue sea", &want, "a test").is_err());
}

/// The words of a scene, paragraph by paragraph, and those of its footnotes.
/// Comments stay at home. `signs`: with the number of an item before it.
fn prose(text: &Text, signs: bool) -> (Vec<String>, Vec<String>) {
    let (mut body, mut notes) = (Vec::new(), Vec::new());
    for p in text.iter().filter(|p| !is_break(p)) {
        let note = p.letters.first().is_some_and(|l| l.kind == Kind::Footnote)
            && p.letters.get(1).is_some_and(|l| l.c == ':');
        let mut words = String::new();
        if signs && matches!(p.block, Block::Number(_)) {
            words += &p.block.sign();
        }
        for l in p.letters.iter().skip(if note { 2 } else { 0 }) {
            if l.kind != Kind::Note && l.kind != Kind::Footnote {
                words.push(l.c);
            }
        }
        if !bare(&words).is_empty() {
            if note { &mut notes } else { &mut body }.push(words);
        }
    }
    (body, notes)
}

/// `want` in that order, and nothing between but `titles`, numbers and signs.
fn in_order(there: &str, want: &[String], titles: &[String], at: &str) -> Result<(), Fault> {
    let there = bare(there);
    // After the title page.
    let mut from = there.find("byNobody").map_or(0, |k| k + 8);
    let short = |w: &String| w.chars().count() < 3;
    // What's left of `gap` without the titles, and without the words just before
    // `i` that are too short to look for.
    let stray = |gap: &str, i: usize| {
        let first = want[..i]
            .iter()
            .rposition(|w| !short(w))
            .map_or(0, |k| k + 1);
        let shorts = &want[first..i];
        let mut gap = gap.to_string();
        for title in titles {
            // Don't strike out a title that sits inside the short paragraphs we
            // expect here: a chapter titled after its number ("3" inside "w3"),
            // a one-letter title ("é" inside "éà"), or a title that falls over
            // the end of two that stand one behind the other ("24." across "w2"
            // and "4.", seed 411116). Baring drops the spaces, so those short
            // paragraphs run together in the export; compare against them joined.
            // Taking the title out would break a word and leave its rest looking
            // like a word from nowhere. There it is part of the word, not a stray.
            if !title.is_empty() && shorts.concat().contains(title.as_str()) {
                continue;
            }
            gap = gap.replace(title.as_str(), " ");
        }
        let mut rest = gap.as_str();
        for words in &want[first..i] {
            if let Some((before, after)) = rest.split_once(words.as_str()) {
                if before.chars().any(char::is_alphanumeric) {
                    return Some(gap);
                }
                rest = after;
            }
        }
        rest.chars().any(char::is_alphanumeric).then_some(gap)
    };
    // The short ones before `i` have to be somewhere in `gap`.
    let lost = |gap: &str, i: usize| {
        let first = want[..i]
            .iter()
            .rposition(|w| !short(w))
            .map_or(0, |k| k + 1);
        let mut rest = gap;
        for words in &want[first..i] {
            let Some(k) = rest.find(words.as_str()) else {
                return fault(
                    &format!("a short paragraph is missing in {at}"),
                    format!("{words}\nshould be in\n{gap}\n"),
                );
            };
            rest = &rest[k + words.len()..];
        }
        Ok(())
    };
    for (i, words) in want.iter().enumerate() {
        // Too short to know it from a piece of a title.
        if short(words) {
            continue;
        }
        // "1." and "1.1" are "1.1.1" together: the second isn't where it is
        // first found, if the short one has no room before it then. A title
        // can stand between them too.
        let places = || there[from..].match_indices(words.as_str()).map(|(k, _)| k);
        let fits = |k: &usize| {
            lost(&there[from..from + k], i).is_ok() && stray(&there[from..from + k], i).is_none()
        };
        let later = there[from..]
            .char_indices()
            .map(|(k, _)| k)
            .filter(|k| there[from + k..].starts_with(words.as_str()))
            .take(20)
            .find(fits);
        let Some(k) = later.or_else(|| places().next()) else {
            let here: String = there[from..].chars().take(300).collect();
            return fault(
                &format!("words are missing or in the wrong place in {at}"),
                format!("{words}\nshould come next, and there is:\n{here}\n"),
            );
        };
        // Words that weren't there before come twice.
        if let Some(gap) = stray(&there[from..from + k], i) {
            return fault(
                &format!("words come twice or from nowhere in {at}"),
                format!("{gap}\nstands before\n{words}\n"),
            );
        }
        lost(&there[from..from + k], i)?;
        from += k + words.len();
    }
    // A project that goes out says where it ends.
    let rest = there[from..].trim_end();
    lost(rest, want.len())?;
    let rest = rest.strip_suffix("END").unwrap_or(rest);
    if let Some(gap) = stray(rest, want.len()).filter(|_| !want.is_empty()) {
        return fault(
            &format!("words come twice or from nowhere in {at}"),
            format!("{gap}\nstands at the end\n"),
        );
    }
    Ok(())
}

fn unzipped(path: &Path, name: &str) -> Option<String> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok()?;
    let mut out = String::new();
    zip.by_name(name).ok()?.read_to_string(&mut out).ok()?;
    Some(out)
}

/// All the text between tags, with a line for each of `ends`.
fn text_of(xml: &str, only: Option<&str>, ends: &[&str]) -> String {
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(xml, options).unwrap();
    let mut out = String::new();
    for node in doc.descendants() {
        if node.is_element() && ends.contains(&node.tag_name().name()) {
            out.push('\n');
        }
        if node.is_text() {
            let inside = node.parent_element().map(|p| p.tag_name().name());
            let head = node.ancestors().any(|a| {
                a.tag_name().name() == "head"
                    || matches!(a.attribute("role"), Some("doc-noteref" | "doc-backlink"))
            });
            if !head && only.is_none_or(|only| inside == Some(only)) {
                out.push_str(node.text().unwrap_or_default());
            }
        }
    }
    out
}

fn definition(n: &roxmltree::Node<'_, '_>) -> bool {
    n.has_tag_name("footnote")
        && !n.attributes().any(|a| {
            a.name() == "type" && matches!(a.value(), "separator" | "continuationSeparator")
        })
}

fn word_notes(xml: &str) -> Vec<String> {
    let doc = roxmltree::Document::parse(xml).unwrap();
    doc.descendants()
        .filter(definition)
        .map(|note| {
            let words: String = note
                .descendants()
                .filter(|n| n.has_tag_name("t"))
                .filter_map(|n| n.text())
                .collect();
            bare(&words)
        })
        .collect()
}

fn epub_text(path: &Path, linked: &mut Vec<String>) -> String {
    let container = unzipped(path, "META-INF/container.xml").unwrap();
    let doc = roxmltree::Document::parse(&container).unwrap();
    let opf = doc
        .descendants()
        .find_map(|n| n.attribute("full-path"))
        .unwrap();
    let dir = opf
        .rsplit_once('/')
        .map_or(String::new(), |(d, _)| format!("{d}/"));
    let xml = unzipped(path, opf).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let mut out = String::new();
    for item in doc
        .descendants()
        .filter(|n| n.tag_name().name() == "itemref")
    {
        let id = item.attribute("idref").unwrap();
        let of =
            |n: &roxmltree::Node| n.tag_name().name() == "item" && n.attribute("id") == Some(id);
        let file = doc
            .descendants()
            .find(of)
            .unwrap()
            .attribute("href")
            .unwrap();
        let page = unzipped(path, &format!("{dir}{file}")).unwrap();
        let chapter = roxmltree::Document::parse_with_options(
            &page,
            roxmltree::ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            },
        )
        .unwrap();
        for link in chapter
            .descendants()
            .filter(|n| n.attribute("role") == Some("doc-noteref"))
        {
            let id = link.attribute("href").unwrap().strip_prefix('#').unwrap();
            let note = chapter
                .descendants()
                .find(|n| n.attribute("id") == Some(id))
                .unwrap();
            let words: String = note
                .descendants()
                .filter(|n| {
                    n.is_text()
                        && !n
                            .ancestors()
                            .any(|a| a.attribute("role") == Some("doc-backlink"))
                })
                .filter_map(|n| n.text())
                .collect();
            linked.push(bare(&words));
        }
        out.push_str(&text_of(
            &page,
            None,
            &["p", "br", "li", "h1", "h2", "h3", "h4", "h5", "h6"],
        ));
        out.push('\n');
    }
    out
}

fn markdown_text(raw: &str) -> String {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
    let mut out = String::new();
    let raw = raw
        .strip_prefix("---\n")
        .and_then(|r| r.split_once("\n---\n"))
        .map_or(raw, |r| r.1);
    let mut lists = Vec::new();
    for event in Parser::new_ext(raw, Options::ENABLE_FOOTNOTES) {
        match event {
            // How a paragraph on the right is written in Markdown.
            Event::Html(t) if t.starts_with("<div align=") || t.starts_with("</div>") => {}
            Event::Start(Tag::List(first)) => lists.push(first),
            Event::End(TagEnd::List(_)) => drop(lists.pop()),
            Event::Start(Tag::Item) => {
                if let Some(Some(n)) = lists.last_mut() {
                    let _ = write!(out, "{n}. ");
                    *n += 1;
                } else {
                    out.push_str("- ");
                }
            }
            Event::Text(t) | Event::Code(t) | Event::Html(t) | Event::InlineHtml(t) => {
                out.push_str(&t)
            }
            Event::SoftBreak | Event::HardBreak => out.push('\n'),
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item) => out.push('\n'),
            _ => {}
        }
    }
    out
}

fn numbered(titles: &[(usize, bool, String, String)]) -> Vec<String> {
    let mut all: Vec<String> = titles.iter().map(|t| bare(&t.2)).collect();
    // The longest first, so none is cut by another.
    all.extend(["Contents".into(), "TheTest".into(), "Nobody".into()]);
    let signs = ["Chapter", "Part", "One", "Two", "Three", "Four"];
    all.extend(signs.iter().flat_map(|s| [s.to_string(), s.to_uppercase()]));
    all.extend(titles.iter().map(|t| bare(&t.2.to_uppercase())));
    all.sort_by_key(|t| std::cmp::Reverse(t.len()));
    all.retain(|t| !t.is_empty());
    all
}

/// The manuscript in order: how deep, whether it's a scene, title and words.
fn rows(p: &Project) -> Vec<(usize, bool, String, String)> {
    fn walk(p: &Project, i: usize, out: &mut Vec<(usize, bool, String, String)>) {
        for &c in &p.nodes[i].children {
            let n = &p.nodes[c];
            let scene = n.kind == project::Kind::Scene;
            out.push((n.depth, scene, n.title.clone(), n.body.clone()));
            walk(p, c, out);
        }
    }
    let mut out = Vec::new();
    for &r in p
        .roots
        .iter()
        .filter(|&&r| p.nodes[r].area == Area::Manuscript)
    {
        walk(p, r, &mut out);
    }
    out
}

/// Go round what's known to be wrong: each has a test in
/// `play_writer_faults.rs`.
fn known(text: &Text) -> bool {
    let sided = |p: &writer::model::Para| p.side != Side::Left;
    let below = |two: &[writer::model::Para]| {
        two[0].goes_on && (sided(&two[1]) || two[1].block != Block::Text)
    };
    let hollow =
        |p: &writer::model::Para| sided(p) && p.letters.iter().all(|l| l.c.is_whitespace());
    let dot = |p: &writer::model::Para| {
        p.words()
            .trim_start()
            .starts_with(['•', '*', '#', '>', '<', '-'])
    };
    let blank = |p: &writer::model::Para| {
        let seen = |l: &writer::model::Letter| l.kind != Kind::Note && !l.c.is_whitespace();
        !p.letters.iter().any(seen)
    };
    let inner = |p: &writer::model::Para| {
        let words = p.words();
        let heading = matches!(p.block, Block::Heading(_)) && words.trim_end().ends_with('#');
        heading || p.block != Block::Text && [". >", ". #", ". •"].iter().any(|s| words.contains(s))
    };
    // The same for a heading of more than one line.
    let long_heading = |at: usize| {
        let more = text[at..].iter().take_while(|p| p.goes_on).count();
        let last = text.get(at + more);
        matches!(text[at].block, Block::Heading(_))
            && last.is_some_and(|p| p.words().trim_end().ends_with('#'))
    };
    text.windows(2)
        .any(|two| below(two) || two[0].goes_on && blank(&two[1]))
        || (0..text.len()).any(long_heading)
        || text.iter().any(inner)
        || text.iter().any(|p| hollow(p) && p.block != Block::Text)
        || text.iter().any(|p| p.words().ends_with("  "))
        || text.iter().any(|p| dot(p) || p.words().starts_with("* *"))
}

/// A scene as a writer leaves it after some random work.
fn scene(dice: &mut Dice, words: &mut Words, round: &mut Round) -> String {
    let mut alone = Alone::new("");
    let mut scene = Scene::new("");
    let mut clip = Vec::new();
    for _ in 0..4 + dice.below(14) {
        let mut page = Page {
            hands: &mut alone,
            scene: &mut scene,
            clip: &mut clip,
            words: &mut *words,
            round: &mut *round,
        };
        // The page has a test of its own.
        if page.act(any(dice), dice).is_err() {
            break;
        }
    }
    let raw = alone.editor.text();
    let mut alone = Alone::new(&raw);
    for _ in 0..dice.below(5) {
        let y = dice.below(alone.editor.lines.len());
        let end = alone.editor.lines[y].chars().count();
        alone.editor.place(y, end);
        let word = dice.one(&HARD);
        for c in format!(" {word}").chars() {
            alone.press(Press::Char(c));
        }
    }
    if dice.often(20) {
        let y = dice.below(alone.editor.lines.len());
        let end = alone.editor.lines[y].chars().count();
        alone.editor.place(y, end);
        for c in " %%not for the reader%%".chars() {
            alone.press(Press::Char(c));
        }
    }
    let raw = alone.editor.text();
    // A scene with a list and a footnote isn't exported, and it says so.
    let list = |p: &writer::model::Para| matches!(p.block, Block::Bullet | Block::Number(_));
    if dice.often(35) && !read_afresh(&raw).iter().any(list) {
        let y = dice.below(alone.editor.lines.len());
        let line = &alone.editor.lines[y];
        // On a heading it comes back from Markdown as words.
        if detour() && line.contains("# ") {
            return raw;
        }
        let at: usize = alone.editor.lines[..y]
            .iter()
            .map(|l| l.len() + 1)
            .sum::<usize>()
            + line.len();
        if let Ok(new) = grimoire_core::footnotes::insert_footnote(&raw, at) {
            // Found again whatever stands beside it.
            let note = format!("{}n{}", words.next(dice).trim(), words.0);
            return new.markdown + &note;
        }
    }
    raw
}

fn plant(root: &Path, dice: &mut Dice, round: &mut Round) {
    let _ = std::fs::remove_dir_all(root);
    let mut words = Words::default();
    let parts = 1 + dice.below(2);
    for part in 1..=parts {
        for chapter in 1..=1 + dice.below(2) {
            let title = dice.one(&["Low-Tide", "The-Lamp", "Été", "灯"]);
            let dir = root.join(format!("manuscript/0{part}-Part-{part}/0{chapter}-{title}"));
            std::fs::create_dir_all(&dir).unwrap();
            for n in 1..=1 + dice.below(2) {
                let mut body = scene(dice, &mut words, round);
                while detour() && (known(&read_afresh(&body)) || body.contains("\\•")) {
                    body = scene(dice, &mut words, round);
                }
                let file = format!("---\ntitle: \"Scene {n}\"\n---\n\n{body}\n");
                std::fs::write(dir.join(format!("0{n}-Scene-{n}.md")), file).unwrap();
            }
        }
    }
    std::fs::write(
        root.join("project.toml"),
        "title = \"The Test\"\nauthor = \"Nobody\"\n",
    )
    .unwrap();
}

#[derive(Clone, Copy, Debug)]
struct Seed(u64);

fn play(thread: usize, seeds: &[Seed], round: &mut Round) {
    if let Err(f) = one(thread, seeds, round) {
        round.fault = Some(f);
    }
}

fn one(thread: usize, seeds: &[Seed], round: &mut Round) -> Result<(), Fault> {
    let Some(Seed(seed)) = seeds.first() else {
        return Ok(());
    };
    let base = std::env::temp_dir().join(format!("play-exports-{}-{thread}", std::process::id()));
    let root = base.join("book");
    let mut dice = Dice(*seed);
    plant(&root, &mut dice, round);
    round.log.clear();
    let p = Project::load(&root).unwrap();
    let all = rows(&p);
    let titles = numbered(&all);
    let (mut want, mut notes) = (Vec::new(), Vec::new());
    let mut said = String::new();
    for (_, _, title, body) in all.iter().filter(|r| r.1) {
        let page = read_afresh(body.trim_matches('\n'));
        let _ = writeln!(said, "{title}\n{}--\n{body}", say(&page));
        let (body, note) = prose(&page, true);
        want.extend(body);
        notes.extend(note);
    }
    round.log.push(said);
    let written = want;
    let want: Vec<String> = written.iter().map(|words| bare(words)).collect();
    notes = notes.iter().map(|words| bare(words)).collect();
    // scene() adds at most one definition per scene, in reference order.
    let linked = notes.clone();
    // The longest first, so none is found in another.
    notes.sort_by_key(|n| std::cmp::Reverse(n.len()));
    let about = |f: Fault| f;

    // Typst, one scene at a time, the way Source and the project file have it.
    for (_, _, _, body) in all.iter().filter(|r| r.1) {
        let typst = typst_text::to_typst(body);
        let back = typst_text::to_working(&typst);
        if back != *body {
            return fault(
                "Typst says something else",
                format!("{body}\nTypst:\n{typst}\nBack:\n{back}\n"),
            );
        }
        round.did("goes out as Typst and back", String::new());
    }

    let opts = ExportOptions {
        docx: true,
        epub: true,
        markdown: true,
        ..ExportOptions::default()
    };
    // Only a scene that has both is refused, or one with a typed `<i>`.
    let listed = all.iter().filter(|r| r.1).any(|(_, _, _, body)| {
        let page = read_afresh(body.trim_matches('\n'));
        let list = |p: &writer::model::Para| matches!(p.block, Block::Bullet | Block::Number(_));
        let note = |p: &writer::model::Para| p.letters.iter().any(|l| l.kind == Kind::Footnote);
        (page.iter().any(list) || body.contains("<i>")) && page.iter().any(note)
    });
    let out = match export(&p, &opts) {
        Ok(out) => out,
        Err(_) if want.is_empty() => return Ok(()),
        Err(e) if listed && e.to_string().contains("this footnoted scene contains") => {
            round.did("isn't exported, and it says why", String::new());
            return Ok(());
        }
        Err(e) => {
            return fault(&format!("it isn't exported: {e:#}"), String::new());
        }
    };
    let file = |ext: &str| -> PathBuf {
        let mut found = out
            .files
            .iter()
            .filter(|f| f.extension().is_some_and(|e| e == ext));
        found.next().unwrap().clone()
    };
    let path = file("docx");
    let document = unzipped(&path, "word/document.xml").unwrap();
    let word = text_of(&document, Some("t"), &["p", "br", "tab"]);
    in_order(&word, &want, &titles, "Word").map_err(about)?;
    apart(&word, &written, "Word")?;
    let below = unzipped(&path, "word/footnotes.xml").unwrap_or_else(|| "<notes/>".into());
    check_word_notes(&linked, &below, &document)?;
    round.did("goes out as Word", String::new());
    // A note stands at the end of its chapter there.
    let mut references = Vec::new();
    let epub = epub_text(&file("epub"), &mut references);
    check_links(&linked, &references, "EPUB")?;
    let mut plain = bare(&epub);
    for note in &notes {
        if !plain.contains(note.as_str()) {
            return fault("a footnote isn't in the EPUB", format!("{note}\n{epub}"));
        }
        if let Some(k) = plain.rfind(note.as_str()) {
            plain.replace_range(k..k + note.len(), "");
        }
    }
    in_order(&plain, &want, &titles, "the EPUB")?;
    apart(&epub, &written, "the EPUB")?;
    round.did("goes out as EPUB", String::new());
    let raw = std::fs::read_to_string(file("md")).unwrap();
    check_links(&linked, &resolved(&raw), "Markdown")?;
    let marked = markdown_text(&raw);
    let mut plain = bare(&marked);
    for note in &notes {
        if let Some(k) = plain.rfind(note.as_str()) {
            plain.replace_range(k..k + note.len(), "");
        } else {
            return fault("a footnote isn't in the Markdown", format!("{note}\n{raw}"));
        }
    }
    in_order(&plain, &want, &titles, "Markdown").map_err(|f| Fault {
        detail: format!("{}\n{raw}", f.detail),
        ..f
    })?;
    apart(&marked, &written, "Markdown")?;
    round.did("goes out as Markdown", String::new());

    for ext in ["docx", "md"] {
        let new = base.join("back");
        let _ = std::fs::remove_dir_all(&new);
        let what = if ext == "md" {
            "Markdown brought back in"
        } else {
            "Word brought back in"
        };
        let draft = match import::read(&file(ext)) {
            Ok(draft) => draft,
            Err(e) => {
                return fault(
                    &format!("it doesn't come back from {ext}"),
                    format!("{e:#}"),
                );
            }
        };
        import::make_book(&new, &draft).unwrap();
        let p = Project::load(&new).unwrap();
        let mut there = draft.before.clone();
        let mut below = Vec::new();
        let mut references = Vec::new();
        let back = rows(&p);
        for (_, scene, title, body) in &back {
            let _ = writeln!(there, "\n{title}");
            if *scene {
                let page = read_afresh(body.trim_matches('\n'));
                there += &prose(&page, true).0.join("\n");
                references.extend(resolved(body));
                below.extend(prose(&page, true).1.iter().map(|words| bare(words)));
            }
        }
        check_notes(&notes, &below, what)?;
        check_links(&linked, &references, what)?;
        let mut known = numbered(&back);
        known.extend(titles.iter().cloned());
        known.sort_by_key(|t| std::cmp::Reverse(t.len()));
        in_order(&there, &want, &known, what).map_err(|f| Fault {
            detail: format!("{}\nThe new project:\n{there}", f.detail),
            ..f
        })?;
        apart(&there, &written, what)?;
        round.did(what, String::new());
    }
    let _ = std::fs::remove_dir_all(&base);
    Ok(())
}

#[test]
fn every_word_goes_out_and_comes_back() {
    hunt(
        "exports",
        40,
        4,
        |seed| vec![Seed(seed.wrapping_mul(7919).wrapping_add(3))],
        play,
    );
}

fn check_notes(notes: &[String], below: &[String], what: &str) -> Result<(), Fault> {
    let sorted = |words: &[String]| {
        let mut words = words.to_vec();
        words.sort_unstable();
        words
    };
    if sorted(notes) != sorted(below) {
        return fault(
            &format!("the footnotes changed in {what}"),
            format!("expected {notes:?}, found {below:?}"),
        );
    }
    Ok(())
}

#[test]
fn r14_word_note_cannot_repeat_words() {
    let note = "<footnote><t>Ice</t></footnote>";
    let twice = "<footnote><t>Ice</t><t>Ice</t></footnote>";
    let read = |notes: &str| word_notes(&format!("<footnotes>{notes}</footnotes>"));
    let want = ["Ice".into()];
    assert!(check_notes(&want, &read(note), "Word").is_ok());
    assert!(check_notes(&want, &read(twice), "Word").is_err());
    assert!(check_notes(&want, &read(&note.repeat(2)), "Word").is_err());
}

#[test]
fn r14_imported_notes_keep_their_words_and_count() {
    let notes = ["Ice".into()];
    for back in [vec!["IceIce".into()], vec!["Ice".into(), "Ice".into()]] {
        assert!(check_notes(&notes, &back, "Word").is_err());
    }
    assert!(check_notes(&["Ice".into(), "Ice".into()], &notes, "Word").is_err());
}

fn resolved(raw: &str) -> Vec<String> {
    let notes = grimoire_core::footnotes::analyze_footnotes(raw);
    notes
        .references
        .iter()
        .map(|r| {
            let key = r
                .label
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            bare(&notes.definitions[&key].content)
        })
        .collect()
}

fn check_links(notes: &[String], linked: &[String], what: &str) -> Result<(), Fault> {
    if notes != linked {
        return fault(
            &format!("the references changed in {what}"),
            format!("expected {notes:?}, found {linked:?}"),
        );
    }
    Ok(())
}

fn check_word_notes(notes: &[String], below: &str, document: &str) -> Result<(), Fault> {
    let words = word_notes(below);
    check_notes(notes, &words, "Word")?;
    let defs = roxmltree::Document::parse(below).unwrap();
    let body = roxmltree::Document::parse(document).unwrap();
    let id = |n: roxmltree::Node<'_, '_>| {
        n.attributes()
            .find(|a| a.name() == "id")
            .unwrap()
            .value()
            .to_owned()
    };
    let ids = defs.descendants().filter(definition).map(id);
    let by_id: std::collections::HashMap<_, _> = ids.zip(words).collect();
    let linked: Vec<_> = body
        .descendants()
        .filter(|n| n.has_tag_name("footnoteReference"))
        .map(|n| by_id[&id(n)].clone())
        .collect();
    check_links(notes, &linked, "Word")
}

#[test]
fn r15_swapped_references_change_the_notes() {
    let notes = ["wind".into(), "rain".into()];
    let xml = r#"<p>First<footnoteReference id="2"/>Next<footnoteReference id="1"/></p>"#;
    let defs = r#"<notes><footnote id="1"><t>wind</t></footnote><footnote id="2"><t>rain</t></footnote></notes>"#;
    assert!(check_word_notes(&notes, defs, xml).is_err());
    let mut reversed = notes.clone();
    reversed.reverse();
    assert!(check_word_notes(&reversed, defs, xml).is_ok());
}

#[test]
fn r15_an_extra_zero_changes_the_amount() {
    for text in ["$5", "cost $5"] {
        let want = [bare(text)];
        let extra = format!("{text}0");
        assert!(in_order(&extra, &want, &[], "test").is_err());
        assert!(apart(&extra, &[text.into()], "test").is_err());
    }
}
