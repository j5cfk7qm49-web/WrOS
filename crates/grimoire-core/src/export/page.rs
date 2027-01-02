//! A chapter as Typst for the page you can type on, and where each of its
//! letters stands in the scenes. The looks are the manuscript's, or the MLA
//! paper's for an essay.
//!
//! The writer's words only ever go in as strings, so nothing half typed can
//! stop the page from being laid out.
use super::*;
use crate::clean::{self, Cell, Kind as Thing, Line};
use crate::footnotes::{analyze_footnotes, normalize};
use crate::pictures;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

/// How much of a line is under its letters, in ems.
const FEET: f64 = 0.3;
/// Words on a page of a manuscript, to guess the numbers of the pages before.
const PAGE_WORDS: usize = 270;
/// What stands where there is no letter, so the cursor has a place to be.
const NOTHING: char = '\u{a0}';

/// One letter of a string: where it starts there, and the chars of the scene's
/// line that it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Letter {
    pub byte: u32,
    pub c: char,
    pub from: usize,
    pub to: usize,
}

/// A string in the Typst source that is some of a scene's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    /// Where its first quote mark stands.
    pub at: usize,
    pub scene: usize,
    pub line: usize,
    pub letters: Vec<Letter>,
    /// The page can't change it: a table, a formula, code.
    pub locked: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Chapter {
    pub typst: String,
    /// In the order they stand in the source.
    pub pieces: Vec<Piece>,
    pub scenes: Vec<usize>,
    /// Set like a typewriter's page.
    pub typewriter: bool,
    /// The pictures on it, by the names [`Held`] gave them.
    pub pictures: Vec<String>,
}

/// A picture that can be put on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    /// What the Typst source calls it.
    pub name: String,
    pub facts: pictures::Facts,
}

/// The scene that is open: what it says now, and the line the cursor is in.
pub struct Open<'a> {
    pub scene: usize,
    pub lines: &'a [String],
    pub line: usize,
}

/// The saved text and arrangement the page depends on, including the earlier
/// manuscript scenes that affect its chapter, page and figure numbers.
pub fn layout_revision(p: &Project, open: usize) -> u64 {
    let mut revision = std::collections::hash_map::DefaultHasher::new();
    p.roots.hash(&mut revision);
    p.nodes[open].path.hash(&mut revision);
    for (index, node) in p.nodes.iter().enumerate().filter(|(_, n)| n.in_manuscript) {
        index.hash(&mut revision);
        node.path.hash(&mut revision);
        node.title.hash(&mut revision);
        node.children.hash(&mut revision);
        std::mem::discriminant(&node.kind).hash(&mut revision);
        node.compile.hash(&mut revision);
        if node.kind == Kind::Scene {
            // Saved nodes already carry a fingerprint. Unsaved text in
            // another editor has no matching file yet.
            if let Some(seen) = node.seen.filter(|_| !node.dirty) {
                (seen.len, seen.hash).hash(&mut revision);
            } else {
                node.body.hash(&mut revision);
            }
        }
    }
    revision.finish()
}

/// The chapter the open scene is in, as it will print. `held` finds the picture
/// a scene names. One it doesn't find shows as its words.
pub fn chapter(
    p: &Project,
    open: &Open,
    names: &dyn Fn(&str) -> Option<String>,
    held: &dyn Fn(&str) -> Option<Held>,
) -> Option<Chapter> {
    let node = p.nodes.get(open.scene)?;
    let folder = p
        .nodes
        .iter()
        .position(|n| n.children.contains(&open.scene))
        .filter(|&f| node.in_manuscript && section_of(p, f) == Section::Chapter);
    let scenes: Vec<usize> = match folder {
        Some(f) => (p.nodes[f].children.iter().copied())
            .filter(|&c| {
                let s = &p.nodes[c];
                let written = s.compile && !s.body.trim().is_empty();
                s.kind == Kind::Scene && (c == open.scene || written)
            })
            .collect(),
        None => vec![open.scene],
    };
    let mla = node.in_manuscript && p.meta.is_essay();
    let look = Look::of(&if mla {
        Manuscript::default()
    } else {
        p.meta.manuscript.clone()
    });
    let mut w = Writer {
        out: Chapter {
            scenes: scenes.clone(),
            typewriter: look.classic,
            ..Chapter::default()
        },
        look: &look,
        typeset: !mla && !look.classic,
        names,
        held,
        figure: None,
    };
    w.paper(p, mla, folder);
    if mla {
        let mut before = crate::revision::scenes_in_order(p)
            .into_iter()
            .take_while(|s| !scenes.contains(s))
            .map(|s| &p.nodes[s])
            .filter(|n| n.in_manuscript && n.compile && !n.body.trim().is_empty())
            .peekable();
        if before.peek().is_none() {
            w.mla_front(p);
        }
        // MLA numbers its figures through the whole paper.
        w.figure = Some(
            before
                .filter(|n| n.body.contains("!["))
                .map(|n| {
                    let lines: Vec<_> = n.body.lines().map(str::to_string).collect();
                    let notes = Notes::of(&lines);
                    let ends = clean::fence_ends(&lines);
                    let mut y = 0;
                    let mut count = 0usize;
                    while y < lines.len() {
                        if !notes.lines.contains(&y) {
                            if let Some(end) = ends[y] {
                                y = end;
                            } else if w.picture(&lines[y]).is_some() {
                                count += 1;
                            }
                        }
                        y += 1;
                    }
                    count
                })
                .sum(),
        );
    } else if let Some(f) = folder {
        w.heading(p, f);
    }
    for (i, &scene) in scenes.iter().enumerate() {
        if i > 0 && !mla {
            w.out.typst.push_str("#mark[\\#]\n");
        }
        let read: Vec<String>;
        let (lines, line) = if scene == open.scene {
            (open.lines, Some(open.line))
        } else {
            read = p.nodes[scene].body.lines().map(str::to_string).collect();
            (&read[..], None)
        };
        let first = !mla && look.flush_first && (i > 0 || folder.is_some());
        w.scene(scene, lines, line, first);
    }
    Some(w.out)
}

/// Its number, if it takes one, and about how many pages come before it.
fn counted(p: &Project, chapter: usize) -> (Option<usize>, usize) {
    fn walk(p: &Project, at: usize, chapter: usize, number: &mut usize, pages: &mut usize) -> bool {
        let n = &p.nodes[at];
        match section_of(p, at) {
            Section::Part => n
                .children
                .iter()
                .any(|&c| walk(p, c, chapter, number, pages)),
            Section::Chapter => {
                let words: usize = (n.children.iter())
                    .map(|&c| &p.nodes[c])
                    .filter(|s| s.kind == Kind::Scene && s.compile)
                    .map(|s| s.words())
                    .sum();
                let here = at == chapter;
                if (here
                    || n.children.iter().any(|&c| {
                        let s = &p.nodes[c];
                        s.kind == Kind::Scene
                            && s.compile
                            && !super::printable(p, &s.body).is_empty()
                    }))
                    && !is_unnumbered(&n.title)
                {
                    *number += 1;
                }
                if !here {
                    *pages += words.div_ceil(PAGE_WORDS);
                }
                here
            }
            Section::Scene => {
                if n.compile {
                    *pages += n.words().div_ceil(PAGE_WORDS);
                }
                false
            }
        }
    }
    let (mut number, mut pages) = (0, 0);
    let _ = manuscript_roots(p).any(|r| walk(p, r, chapter, &mut number, &mut pages));
    let takes_one = !is_unnumbered(&p.nodes[chapter].title);
    (takes_one.then_some(number), pages)
}

struct Writer<'a> {
    out: Chapter,
    look: &'a Look,
    typeset: bool,
    names: &'a dyn Fn(&str) -> Option<String>,
    held: &'a dyn Fn(&str) -> Option<Held>,
    /// How many figures there are so far, where they have numbers.
    figure: Option<usize>,
}

/// The notes of a scene, and the lines they're written in.
struct Notes {
    /// By label: the lines, and where the words start in the first of them.
    said: HashMap<String, (std::ops::Range<usize>, usize)>,
    lines: HashSet<usize>,
}

impl Notes {
    fn of(lines: &[String]) -> Notes {
        let mut notes = Notes {
            said: HashMap::new(),
            lines: HashSet::new(),
        };
        if !lines.iter().any(|l| l.contains("[^")) {
            return notes;
        }
        let text = lines.join("\n");
        for (label, range) in analyze_footnotes(&text).definition_ranges {
            let first = text[..range.start].matches('\n').count();
            let said = text[range.clone()].trim_end();
            let last = first + said.matches('\n').count();
            let Some(words) = lines[first].find("]:") else {
                continue;
            };
            let words = lines[first][..words].chars().count() + 2;
            let spaces = (lines[first].chars().skip(words))
                .take_while(|c| *c == ' ')
                .count();
            notes.lines.extend(first..=last);
            notes
                .said
                .entry(normalize(&label))
                .or_insert((first..last + 1, words + spaces));
        }
        notes
    }
}

impl Writer<'_> {
    fn paper(&mut self, p: &Project, mla: bool, chapter: Option<usize>) {
        let pt = |twips: u32| f64::from(twips) / 20.0;
        let line = pt(self.look.leading());
        let head = if mla {
            format!("{} ", p.meta.mla.surname.trim())
        } else {
            header_text(&title_only(p))
        };
        let before = chapter.map_or(0, |c| counted(p, c).1);
        let _ = write!(
            self.out.typst,
            "#let head = align(top + right, pad(top: 36pt, text(fill: luma(120))[#{}#context (here().page() + {before})]))\n\
             #set page(width: {}pt, height: {}pt, margin: {}pt, header-ascent: 0pt, header: head)\n\
             #set text(font: \"{}\", size: 12pt, lang: \"en\", hyphenate: false, top-edge: {:.3}em, bottom-edge: -{FEET}em)\n\
             #set par(justify: false, leading: 0pt, spacing: 0pt)\n\
             #set block(spacing: 0pt)\n\
             #set footnote.entry(gap: 0pt)\n\
             #show footnote.entry: set text(size: 10pt, top-edge: 0.85em)\n\
             {}#let quoted(it, breaks: true) = block(width: 100%, inset: (x: 0.5in), breakable: breaks, alone(par(it)))\n\
             #let noted-quoted(it) = context quoted(it, breaks: measure(width: {:.2}pt, par(it)).height > {:.2}pt)\n\
             #let noted-mark(it) = kept(0pt, {:.2}pt, align(center, it))\n\
             #let mark(it) = block(width: 100%, sticky: true, align(center, it))\n\
             #let words(it) = par(first-line-indent: (amount: 0.5in, all: true), it)\n\
             #let flush(it) = par(it)\n\
             #let centred(it) = align(center, par(it))\n\
             #let right(it) = align(std.right, par(it))\n\
             #let item(dot, it) = par(first-line-indent: (amount: 0.5in, all: true), hanging-indent: 0.75in, box(width: 0.25in, dot) + it)\n\
             #let noted-words(it) = alone(words(it))\n\
             #let noted-flush(it) = alone(flush(it))\n\
             #let noted-centred(it) = alone(centred(it))\n\
             #let noted-right(it) = alone(right(it))\n\
             #let noted-item(dot, it) = alone(item(dot, it))\n\
             #let shown(file, w, h, it) = block(width: 100%, breakable: false, align(center, block(image(file, width: w, height: h)) + block(par(it))))
             #let locked(it) = block(width: 100%, above: 6pt, below: 6pt, inset: 8pt, fill: luma(240), stroke: (thickness: 0.6pt, paint: luma(120), dash: \"dashed\"), text(font: \"DejaVu Sans Mono\", size: 9pt, top-edge: 0.9em, it))\n",
            typst_string(&head),
            pt(self.look.width),
            pt(self.look.height),
            pt(self.look.margin),
            if self.look.classic {
                "Liberation Mono"
            } else {
                "Liberation Serif"
            },
            line / 12.0 - FEET,
            noted::HELPERS,
            pt(self.look.width) - 2.0 * pt(self.look.margin) - 72.0,
            pt(self.look.height) / 2.0 - pt(self.look.margin),
            line * 3.0,
        );
    }

    fn line_pt(&self) -> f64 {
        f64::from(self.look.leading()) / 20.0
    }

    fn mla_front(&mut self, p: &Project) {
        for (i, (_, value)) in p.meta.mla.fields().into_iter().enumerate() {
            if i != 1 && !value.trim().is_empty() {
                let _ = writeln!(self.out.typst, "#flush[#{}]", typst_string(value.trim()));
            }
        }
        let title = typst_string(p.meta.title.trim());
        let _ = writeln!(self.out.typst, "#centred[#{title}]");
    }

    fn heading(&mut self, p: &Project, folder: usize) {
        let title = &p.nodes[folder].title;
        let (heading, name) = chapter_heading(counted(p, folder).0, title, self.look.heading);
        let high = self.look.third as f64 * self.line_pt();
        let _ = writeln!(self.out.typst, "#v({high:.2}pt)");
        for said in std::iter::once(heading).chain(name) {
            let _ = writeln!(self.out.typst, "#mark[#{}]", typst_string(&said));
        }
        let _ = writeln!(self.out.typst, "#v({:.2}pt)", self.line_pt());
    }

    fn scene(&mut self, scene: usize, lines: &[String], caret: Option<usize>, mut first: bool) {
        let notes = Notes::of(lines);
        let mut told = HashSet::new();
        let mut y = 0;
        // An empty scene still has a place to start.
        let empty = [String::new()];
        let lines = if lines.is_empty() { &empty[..] } else { lines };
        let paragraphs = clean::paragraphs(lines);
        let ends = clean::fence_ends(lines);
        while y < lines.len() {
            let text = &lines[y];
            if notes.lines.contains(&y) {
                y += 1;
                continue;
            }
            if let Some(end) = ends[y] {
                self.locked(scene, y, lines, end);
                first = false;
                y = end + 1;
                continue;
            }
            if text.trim().is_empty() {
                // The page shows the empty line you're in, and no other.
                if caret == Some(y) {
                    self.out.typst.push_str("#words[");
                    self.empty(scene, y, text.chars().count());
                    self.out.typst.push_str("]\n");
                }
                y += 1;
                continue;
            }
            if is_scene_break(text) {
                self.out.typst.push_str("#mark[");
                let len = text.chars().count();
                self.piece(
                    scene,
                    y,
                    PLAIN_TEXT,
                    vec![Letter {
                        byte: 0,
                        c: '#',
                        from: 0,
                        to: len,
                    }],
                );
                self.out.typst.push_str("]\n");
                first = self.look.flush_first;
                y += 1;
                continue;
            }
            if let Some((found, held)) = self.picture(text) {
                self.shown((scene, y, 0), text, found, &held, false);
                first = self.look.flush_first;
                y += 1;
                continue;
            }
            let mut line = Line::read(text, paragraphs[y]);
            let how = match (line.side, line.block) {
                (clean::Side::Centre, _) => "centred[".to_string(),
                (clean::Side::Right, _) => "right[".to_string(),
                (_, clean::Block::Heading(_)) => "mark[".to_string(),
                (_, clean::Block::Quote) => "quoted[".to_string(),
                (_, clean::Block::Bullet) => "item(\"•\")[".to_string(),
                (_, clean::Block::Number(n)) => format!("item(\"{n}.\")["),
                _ if first => "flush[".to_string(),
                _ => "words[".to_string(),
            };
            // Its note has to start on the page of its number.
            let said = &lines[y..=self.last(lines, &notes, &paragraphs, y)];
            let noted = said.iter().any(|l| {
                let cells = Line::read(l, clean::At::for_block(clean::Block::Text)).cells;
                cells.iter().any(|c| c.kind == Thing::Footnote)
            });
            let mut open = format!("#{}{how}", if noted { "noted-" } else { "" });
            // As in the book, where only a paragraph makes the next one step in.
            let plain = line.side == clean::Side::Left && line.block == clean::Block::Text;
            first = self.look.flush_first && !plain;
            if line.side != clean::Side::Left
                && let clean::Block::Number(n) = line.block
            {
                let _ = write!(open, "#text(\"{n}. \")");
            }
            loop {
                self.out.typst.push_str(&std::mem::take(&mut open));
                self.line(scene, y, &lines[y], &line, lines, &notes, &mut told);
                if !self.goes_on(&line, lines, &notes, y) {
                    break;
                }
                self.out.typst.push_str("#linebreak()");
                y += 1;
                line = Line::read(&lines[y], paragraphs[y]);
            }
            self.out.typst.push_str("]\n");
            y += 1;
        }
    }

    /// Is the line after `y`, which is `line`, in the same paragraph?
    fn goes_on(&self, line: &Line, lines: &[String], notes: &Notes, y: usize) -> bool {
        let next = lines.get(y + 1).filter(|n| !n.trim().is_empty());
        let next = next.filter(|n| self.picture(n).is_none());
        line.goes_on && next.is_some() && !notes.lines.contains(&(y + 1))
    }

    /// The last line of the paragraph that `y` is in.
    fn last(
        &self,
        lines: &[String],
        notes: &Notes,
        paragraphs: &[clean::At],
        mut y: usize,
    ) -> usize {
        while self.goes_on(&Line::read(&lines[y], paragraphs[y]), lines, notes, y) {
            y += 1;
        }
        y
    }

    /// The picture that has this line to itself.
    fn picture<'l>(&self, line: &'l str) -> Option<(Alone<'l>, Held)> {
        let found = alone(Side::of(line).1)?;
        Some((found, (self.held)(found.file)?))
    }

    /// A picture with its words under it. They stand for the whole line: the
    /// cursor is before it or after it.
    fn shown(
        &mut self,
        (scene, y, origin): (usize, usize, usize),
        line: &str,
        found: Alone,
        held: &Held,
        note: bool,
    ) {
        let (width, height) = self.look.picture_room();
        let (w, h) = held.facts.fit(width, height);
        let name = typst_string(&format!("/{}", held.name));
        let _ = write!(self.out.typst, "#shown({name}, {w:.2}pt, {h:.2}pt)[");
        if !self.out.pictures.contains(&held.name) {
            self.out.pictures.push(held.name.clone());
        }
        if !note && let Some(n) = &mut self.figure {
            *n += 1;
            let _ = write!(self.out.typst, "#\"Fig. {n}. \"");
        }
        let words = found.words.trim();
        let words = if self.typeset {
            typeset::line(words, self.look.hyphen)
        } else {
            self.look.text(words)
        };
        let words = if words.is_empty() {
            Cow::Owned(NOTHING.to_string())
        } else {
            words
        };
        let whole = Line::read(line, clean::At::for_block(clean::Block::Text));
        let whole = whole.cells.first().map(|cell| (cell.from, cell.to));
        let (from, to) = whole.unwrap_or((0, line.chars().count()));
        let letters = (words.char_indices())
            .map(|(byte, c)| Letter {
                byte: byte as u32,
                c,
                from: origin + from,
                to: origin + to,
            })
            .collect();
        self.piece(scene, y, PLAIN_TEXT, letters);
        self.out.typst.push_str(
            "]
",
        );
    }

    fn locked(&mut self, scene: usize, y: usize, lines: &[String], end: usize) {
        let first = lines.get(y + 1).filter(|_| end > y + 1);
        let what = first.map_or("", |l| l.trim());
        let mut said: String = what.chars().take(48).collect();
        if said.len() < what.len() {
            said.push('…');
        }
        said.push_str("  ·  can't be changed on the page. Enter opens it in Source.");
        let mut byte = 0;
        let letters = said
            .chars()
            .map(|c| {
                let at = byte;
                byte += c.len_utf8() as u32;
                Letter {
                    byte: at,
                    c,
                    from: 0,
                    to: 0,
                }
            })
            .collect();
        self.out.typst.push_str("#locked[");
        self.piece(scene, y, PLAIN_TEXT, letters);
        if let Some(piece) = self.out.pieces.last_mut() {
            piece.locked = true;
        }
        self.out.typst.push_str("]\n");
    }

    fn empty(&mut self, scene: usize, y: usize, len: usize) {
        self.piece(
            scene,
            y,
            PLAIN_TEXT,
            vec![Letter {
                byte: 0,
                c: NOTHING,
                from: len,
                to: len,
            }],
        );
    }

    fn piece(&mut self, scene: usize, line: usize, how: How, letters: Vec<Letter>) {
        let words: String = letters.iter().map(|l| l.c).collect();
        let s = &mut self.out.typst;
        let mut close = 0;
        if how.note {
            s.push_str("#text(fill: luma(130), style: \"italic\")[");
            close += 1;
        }
        if how.look[clean::ITALIC] {
            // Shunn Classic underlines what would be italic.
            s.push_str(if self.look.classic {
                "#underline["
            } else {
                "#text(style: \"italic\")["
            });
            close += 1;
        }
        if how.look[clean::BOLD] {
            s.push_str("#text(weight: \"bold\")[");
            close += 1;
        }
        s.push('#');
        let at = s.len();
        s.push_str(&typst_string(&words));
        for _ in 0..close {
            s.push(']');
        }
        self.out.pieces.push(Piece {
            at,
            scene,
            line,
            letters,
            locked: false,
        });
    }

    #[allow(clippy::too_many_arguments)] // One line and what it is in.
    fn line(
        &mut self,
        scene: usize,
        y: usize,
        text: &str,
        line: &Line,
        lines: &[String],
        notes: &Notes,
        told: &mut HashSet<String>,
    ) {
        if line.cells.is_empty() {
            self.empty(scene, y, line.end());
            return;
        }
        let chars: Vec<char> = text.chars().collect();
        let printed = self.printed(&line.cells);
        let mut run: Vec<Letter> = Vec::new();
        let mut how = PLAIN_TEXT;
        let mut byte = 0;
        for (i, cell) in line.cells.iter().enumerate() {
            let this = How {
                look: cell.look,
                note: cell.kind == Thing::Note,
            };
            if this != how || cell.kind == Thing::Footnote {
                if !run.is_empty() {
                    self.piece(scene, y, how, std::mem::take(&mut run));
                }
                (how, byte) = (this, 0);
            }
            if cell.kind == Thing::Footnote {
                self.note(scene, cell, &chars, lines, notes, told);
                continue;
            }
            let said = clean::shown(cell, &chars, self.names);
            let c = printed[i];
            let to = if said.is_none() && !self.look.classic && c.is_some() {
                let suppressed = printed[i + 1..].iter().take_while(|c| c.is_none()).count();
                line.cells[i + suppressed].to
            } else {
                cell.to
            };
            let mut push = |c: char| {
                run.push(Letter {
                    byte,
                    c,
                    from: cell.from,
                    to,
                });
                byte += c.len_utf8() as u32;
            };
            match said {
                Some(said) => said.chars().for_each(&mut push),
                None if self.look.classic => {
                    self.look
                        .text(&cell.c.to_string())
                        .chars()
                        .for_each(&mut push);
                }
                None => {
                    if let Some(c) = c {
                        push(c);
                    }
                }
            }
        }
        if !run.is_empty() {
            self.piece(scene, y, how, run);
        }
    }

    /// What prints for each cell: curly quotes, and one dash or one ellipsis
    /// for the signs that stand for it. None: the sign before it has it.
    fn printed(&self, cells: &[Cell]) -> Vec<Option<char>> {
        let mut out: Vec<Option<char>> = cells.iter().map(|c| Some(c.c)).collect();
        if !self.typeset {
            return out;
        }
        let letters: Vec<char> = cells.iter().map(|c| c.c).collect();
        let mut before = String::new();
        let last = letters.iter().rposition(|c| !c.is_whitespace());
        let mut i = 0;
        while i < letters.len() {
            let c = letters[i];
            let more = if matches!(c, '-' | '.') {
                letters[i..].iter().take_while(|&&d| d == c).count()
            } else {
                1
            };
            match c {
                '"' | '\'' => out[i] = Some(typeset::curly(c, &before, &letters[i + 1..])),
                '-' if i > 0
                    && letters[i - 1] == ' '
                    && letters.get(i + 1) == Some(&' ')
                    && !before.trim_end().is_empty()
                    && last.is_some_and(|n| n > i) =>
                {
                    match self.look.hyphen {
                        typeset::SpacedHyphen::En => out[i] = Some('–'),
                        typeset::SpacedHyphen::Em => {
                            let mut first = i;
                            while before.ends_with(' ') {
                                first -= 1;
                                before.pop();
                            }
                            i += 1;
                            while letters.get(i) == Some(&' ') {
                                i += 1;
                            }
                            out[first] = Some('—');
                            out[first + 1..i].fill(None);
                            before.push('—');
                            continue;
                        }
                    }
                }
                '-' if more > 1 => {
                    out[i] = Some('—');
                    out[i + 1..i + more].fill(None);
                }
                '.' if more == 3 => {
                    out[i] = Some('…');
                    out[i + 1..i + 3].fill(None);
                }
                _ => {}
            }
            before.extend(out[i]);
            i += more;
        }
        out
    }

    fn note(
        &mut self,
        scene: usize,
        cell: &Cell,
        chars: &[char],
        lines: &[String],
        notes: &Notes,
        told: &mut HashSet<String>,
    ) {
        let label: String = chars[cell.from..cell.to].iter().collect();
        let label = normalize(label.trim_start_matches("[^").trim_end_matches(']'));
        let Some((range, start)) = notes.said.get(&label) else {
            self.out.typst.push_str("#super[\\*]");
            return;
        };
        // Print tells it again under each of its numbers.
        let again = !told.insert(label);
        if again && self.out.typst.len() > MOST_AGAIN {
            self.out.typst.push_str("#super[\\*]");
            return;
        }
        let pieces = self.out.pieces.len();
        self.out.typst.push_str("#footnote[");
        for y in range.clone() {
            let first = y == range.start;
            if !first {
                self.out.typst.push_str("#parbreak()");
            }
            let from = if first { *start } else { 0 };
            let raw = &lines[y];
            let at = raw.char_indices().nth(from).map_or(raw.len(), |(i, _)| i);
            let content = raw[at..].trim_start();
            if let Some((found, held)) = self.picture(content) {
                let origin = from + raw[at..raw.len() - content.len()].chars().count();
                self.shown((scene, y, origin), content, found, &held, true);
                continue;
            }
            let line = Line::read(raw, clean::At::for_block(clean::Block::Text));
            // A note has no notes of its own on the page.
            let cells: Vec<Cell> = (line.cells.iter())
                .filter(|c| c.from >= from && c.kind != Thing::Footnote)
                .cloned()
                .collect();
            let mut shorter = line;
            shorter.cells = cells;
            let none = Notes {
                said: HashMap::new(),
                lines: HashSet::new(),
            };
            self.line(
                scene,
                y,
                &lines[y],
                &shorter,
                lines,
                &none,
                &mut HashSet::new(),
            );
        }
        self.out.typst.push(']');
        if again {
            // The scene has these words once, and the cursor is where they
            // are told first.
            self.out.pieces.truncate(pieces);
        }
    }
}

/// How long a chapter can get before notes are told only once.
const MOST_AGAIN: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct How {
    look: clean::Look,
    note: bool,
}

const PLAIN_TEXT: How = How {
    look: clean::PLAIN,
    note: false,
};

/// Enough of the book for its running head.
fn title_only(p: &Project) -> Book<'_> {
    let m = &p.meta;
    let title = m.title.trim();
    let name = if title.is_empty() { "Untitled" } else { title };
    Book {
        title: typeset::line(name, m.manuscript.spaced_hyphen),
        name,
        author: m.author.trim(),
        contact: &m.contact,
        look: &m.manuscript,
        front: Vec::new(),
        total: 0,
        pieces: Vec::new(),
        source_indices: Vec::new(),
        words: 0,
        chapters: 0,
        scenes: 0,
        skipped: 0,
        empty: 0,
        tks: Vec::new(),
        to_the_end: true,
        pictures: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(tag: &str, scenes: &[&str]) -> (PathBuf, Project) {
        let root = std::env::temp_dir().join(format!("grimoire-leaf-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let chapter = root.join("manuscript/01-Low Tide");
        std::fs::create_dir_all(&chapter).unwrap();
        let about = "title = \"The Lantern\"\nauthor = \"Ada Quill\"\n";
        std::fs::write(root.join("novel.toml"), about).unwrap();
        for (i, text) in scenes.iter().enumerate() {
            std::fs::write(chapter.join(format!("{:02}-Scene.md", i + 1)), text).unwrap();
        }
        let p = Project::load(&root).unwrap();
        (root, p)
    }

    fn scene(p: &Project, n: usize) -> usize {
        let scenes = |i: &usize| p.nodes[*i].kind == Kind::Scene && p.nodes[*i].in_manuscript;
        (0..p.nodes.len()).filter(scenes).nth(n).unwrap()
    }

    fn laid(p: &Project, n: usize, text: &str, line: usize) -> Chapter {
        let lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        let open = Open {
            scene: scene(p, n),
            lines: &lines,
            line,
        };
        let name = |key: &str| (key == "rao").then(|| "Rao 42".to_string());
        let held = |file: &str| {
            let facts = pictures::Facts {
                kind: pictures::Kind::Png,
                width: 300,
                height: 150,
                turn: 0,
            };
            let there = file == "pictures/mill.png";
            there.then(|| Held {
                name: "a1.png".into(),
                facts,
            })
        };
        chapter(p, &open, &name, &held).unwrap()
    }

    fn words(piece: &Piece) -> String {
        piece.letters.iter().map(|l| l.c).collect()
    }

    #[test]
    fn numbered_lists_show_the_same_words_and_numbers_on_the_page() {
        let text = "24. December\n1. First\nPlain words\n24. January\n2. Second\n# Stop\n3. March";
        let (root, p) = book("numbered-lists", &[text]);
        let c = laid(&p, 0, text, 0);
        std::fs::remove_dir_all(root).unwrap();
        let words_at = |y| {
            c.pieces
                .iter()
                .filter(|p| p.line == y)
                .map(words)
                .collect::<String>()
        };
        assert_eq!(words_at(0), "24. December");
        assert_eq!(words_at(3), "24. January");
        assert_eq!(words_at(4), "Second");
        assert_eq!(words_at(6), "3. March");
        assert!(c.typst.contains("item(\"2.\")["));
        assert!(!c.typst.contains("item(\"24.\")["));
    }

    /// As in the book: after a quotation, an item, a line set to a side and a
    /// picture too, the next paragraph begins at the margin.
    #[test]
    fn a_paragraph_after_anything_else_begins_at_the_margin() {
        let text = "> A quotation.\nNext.\n• An item\nNext.\n{.center} The End\nNext.\n\
                    ![Mill](pictures/mill.png)\nNext.\n# Stop\nNext.\nLast.\n\
                    # Stop\n```\ncode\n```\nLast.";
        for flush in [false, true] {
            let (root, mut p) = book("margins", &[text]);
            if flush {
                p.meta.manuscript.first_paragraph = FirstParagraph::Flush;
            }
            let c = laid(&p, 0, text, 0);
            std::fs::remove_dir_all(root).unwrap();
            let how = |words: &str| -> Vec<String> {
                let all = c.typst.lines().filter(|l| l.contains(words));
                all.map(|l| l.split('[').next().unwrap().to_string())
                    .collect()
            };
            let next = if flush { "#flush" } else { "#words" };
            assert_eq!(how("Next."), [next; 5], "{}", c.typst);
            assert_eq!(how("Last."), ["#words"; 2]);
        }
    }

    /// Any of them could have its end further on.
    #[test]
    fn thousands_of_open_fences_do_not_stop_the_page_view() {
        let lines = 1000;
        let text = "```a\n".repeat(lines);
        let (root, p) = book("open-fences", &[&text]);
        clean::PARAGRAPH_READS.set(0);
        laid(&p, 0, &text, 0);
        let reads = clean::PARAGRAPH_READS.get();
        std::fs::remove_dir_all(root).unwrap();
        assert!(reads < 60 * lines, "{reads}");
    }

    /// Every piece is a string of the source, at the place it says.
    fn holds(c: &Chapter) {
        for piece in &c.pieces {
            let said = typst_string(&words(piece));
            assert!(c.typst[piece.at..].starts_with(&said), "{said}");
            assert_eq!(&c.typst[piece.at - 1..piece.at], "#");
            for l in &piece.letters {
                assert!(words(piece)[l.byte as usize..].starts_with(l.c));
            }
        }
    }

    #[test]
    fn r4_text_front_matter_starts_the_paper_once() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        std::fs::write(
            root.join("project.toml"),
            "title = 'Sun on Stone'\ntemplate = 'essay'",
        )
        .unwrap();
        for (chapter, text) in [("01-Bank", "First."), ("02-Island", "Second.")] {
            let dir = root.join("manuscript").join(chapter);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("01-Scene.md"), text).unwrap();
        }
        let p = Project::load(root).unwrap();
        assert!(
            laid(&p, 0, "First.", 0)
                .typst
                .contains("#centred[#\"Sun on Stone\"]")
        );
        assert!(
            !laid(&p, 1, "Second.", 0)
                .typst
                .contains("#centred[#\"Sun on Stone\"]")
        );
    }

    #[test]
    fn a_chapter_that_is_still_to_come_has_its_number_on_the_page_too() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        std::fs::write(root.join("novel.toml"), "title = 'The Lantern'\n").unwrap();
        for (chapter, text) in [
            ("01-Harbour", "First."),
            ("02-Mill", "TK"),
            ("03-Hill", "Third."),
        ] {
            let dir = root.join("manuscript").join(chapter);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("01-Scene.md"), text).unwrap();
        }
        let p = Project::load(root).unwrap();
        let printed = crate::export::book(&p, None, Scope::Whole).unwrap();
        let numbers: Vec<_> = (printed.pieces.iter())
            .filter_map(|piece| match piece {
                crate::export::Piece::Chapter { number, .. } => Some(*number),
                _ => None,
            })
            .collect();
        let on_the_page: Vec<_> = (0..p.nodes.len())
            .filter(|&i| p.nodes[i].in_manuscript && section_of(&p, i) == Section::Chapter)
            .map(|i| counted(&p, i).0)
            .collect();
        assert_eq!(on_the_page, numbers);
    }

    /// A prologue can stand in front of the chapters as a scene of its own.
    #[test]
    fn a_scene_before_the_chapters_counts_for_the_page_number() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        std::fs::write(root.join("novel.toml"), "title = 'The Lantern'\n").unwrap();
        let chapter = root.join("manuscript/02-Harbour");
        std::fs::create_dir_all(&chapter).unwrap();
        std::fs::write(chapter.join("01-Scene.md"), "First.").unwrap();
        let prologue = root.join("manuscript/01-Prologue.md");
        let words = "word ".repeat(PAGE_WORDS * 2 + 1);
        let before = |text: &str| {
            std::fs::write(&prologue, text).unwrap();
            let p = Project::load(root).unwrap();
            let at = (0..p.nodes.len())
                .find(|&i| p.nodes[i].in_manuscript && section_of(&p, i) == Section::Chapter);
            counted(&p, at.unwrap())
        };
        assert_eq!(before(&words), (Some(1), 3));
        assert_eq!(
            before(&format!("---\ncompile: false\n---\n{words}")),
            (Some(1), 0)
        );
    }

    #[test]
    fn r6_text_typeset_punctuation_covers_all_its_source_across_a_style_boundary() {
        let (root, p) = book("collapsed-punctuation", &["x"]);
        let cases = [(r"*a-*\-b", '—', (2, 6)), ("*a.*..b", '…', (2, 6))];
        let found = cases.map(|(text, sign, _)| {
            laid(&p, 0, text, 0)
                .pieces
                .into_iter()
                .flat_map(|piece| piece.letters)
                .find(|letter| letter.c == sign)
                .map(|letter| (letter.from, letter.to))
        });
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(found, [Some(cases[0].2), Some(cases[1].2)]);
    }

    #[test]
    fn r3_text_spaced_dash() {
        let (root, mut p) = book("spaced-dash", &["x"]);
        p.meta.manuscript.spaced_hyphen = typeset::SpacedHyphen::Em;
        let c = laid(&p, 0, "Wait - here", 0);
        std::fs::remove_dir_all(root).unwrap();
        holds(&c);
        assert_eq!(words(&c.pieces[0]), "Wait—here");
        let dash = &c.pieces[0].letters[4];
        assert_eq!((dash.from, dash.to), (4, 7));
    }

    #[test]
    fn r3_text_plain_dash() {
        let (root, mut p) = book("plain-dash", &["x"]);
        p.meta.manuscript.format = Format::Classic;
        let c = laid(&p, 0, "“Go—”", 0);
        std::fs::remove_dir_all(root).unwrap();
        holds(&c);
        assert_eq!(words(&c.pieces[0]), "\"Go--\"");
        for dash in &c.pieces[0].letters[3..5] {
            assert_eq!((dash.from, dash.to), (3, 4));
        }
    }

    #[test]
    fn each_letter_knows_the_letter_of_the_scene_it_is() {
        let (root, p) = book("letters", &["x", "The second scene."]);
        let text = "# Dawn\n\n\"She *was* early--very,\" he said...\n\n• salt\n";
        let c = laid(&p, 0, text, 0);
        holds(&c);
        assert_eq!(c.scenes, [scene(&p, 0), scene(&p, 1)]);
        let all: Vec<String> = c.pieces.iter().map(words).collect();
        assert_eq!(
            all,
            [
                "Dawn",
                "“She ",
                "was",
                " early—very,” he said…",
                "salt",
                "The second scene."
            ]
        );
        assert!(c.typst.contains("#text(style: \"italic\")[#\"was\"]"));
        assert!(c.typst.contains("#item(\"•\")["));
        assert!(c.typst.contains("#mark[\\#]"), "a break between the scenes");
        // `was` is three chars into its line, after the quote mark and star.
        let was = &c.pieces[2].letters[0];
        assert_eq!((c.pieces[2].line, was.from, was.to), (2, 6, 7));
        // One dash is both hyphens, and one ellipsis all three dots.
        let dash = c.pieces[3].letters.iter().find(|l| l.c == '—').unwrap();
        assert_eq!(dash.to - dash.from, 2);
        let dots = c.pieces[3].letters.last().unwrap();
        assert_eq!((dots.to - dots.from, dots.to), (3, 35));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_picture_stands_there_with_its_words_and_one_that_is_gone_in_words() {
        let (root, p) = book("pictures", &["x"]);
        let text = "See:
![The \"old\" mill](pictures/mill.png)
{.right} ![](pictures/mill.png)

![Gone](pictures/gone.png)
";
        let c = laid(&p, 0, text, 0);
        holds(&c);
        assert_eq!(c.pictures, ["a1.png"]);
        // 300 dots at 150 an inch are two inches.
        let shown = "#shown(\"/a1.png\", 144.00pt, 72.00pt)[#\"The “old” mill\"]
";
        assert!(c.typst.contains(shown), "{}", c.typst);
        let all: Vec<String> = c.pieces.iter().map(words).collect();
        let nothing = NOTHING.to_string();
        assert_eq!(all, ["See:", "The “old” mill", &nothing, "▣ Gone"]);
        // The words are the whole line: the cursor is before it or after it.
        let line = text.lines().nth(1).unwrap().chars().count();
        assert!((c.pieces[1].letters.iter()).all(|l| (l.from, l.to) == (0, line)));
        let side = c.pieces[2].letters[0];
        assert_eq!(
            (side.from, side.to),
            (9, "{.right} ![](pictures/mill.png)".len())
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn r5_text_a_picture_in_a_page_footnote_keeps_its_source_place() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let chapter = root.join("manuscript/01-Water");
        std::fs::create_dir_all(&chapter).unwrap();
        std::fs::write(root.join("project.toml"), "template = 'essay'").unwrap();
        let text = "First[^é].\n\n[^é]: ![Foot](pictures/mill.png)\n\n    ![Next](pictures/mill.png)\n\n![Main](pictures/mill.png)";
        std::fs::write(chapter.join("01-Lamp.md"), text).unwrap();
        let p = Project::load(root).unwrap();
        let c = laid(&p, 0, text, 0);
        assert_eq!(c.pictures, ["a1.png"]);
        assert_eq!(
            c.typst.matches("#shown(\"/a1.png\"").count(),
            3,
            "{}",
            c.typst
        );
        assert_eq!(c.typst.matches("Fig. 1. ").count(), 1);
        assert!(!c.typst.contains("Fig. 2. "));
        for (line, from, caption) in [(2, 6, "Foot"), (4, 4, "Next")] {
            let piece = c.pieces.iter().find(|p| p.line == line).unwrap();
            assert_eq!(words(piece), caption);
            let to = text.lines().nth(line).unwrap().chars().count();
            assert!(piece.letters.iter().all(|l| (l.from, l.to) == (from, to)));
        }
    }

    #[test]
    fn a_paper_numbers_its_figures_from_the_start() {
        let root = std::env::temp_dir().join(format!("grimoire-leaf-fig-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let made = crate::project::Template::Essay.scaffold(&root, Some("Mills"));
        made.unwrap();
        let mill = "![A mill](pictures/mill.png)
";
        std::fs::write(root.join("manuscript/01-Introduction.md"), mill).unwrap();
        let p = Project::load(&root).unwrap();
        assert!(p.meta.is_essay());
        let c = laid(&p, 1, mill, 0);
        assert!(
            c.typst.contains("[#\"Fig. 2. \"#\"A mill\"]"),
            "{}",
            c.typst
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_paper_numbers_only_the_figures_it_shows() {
        let root = tempfile::tempdir().unwrap();
        // Flat essay sections are laid out together. Use two chapters so
        // the page must count figures outside the chapter being rendered.
        std::fs::write(root.path().join("novel.toml"), "template = \"essay\"\n").unwrap();
        for folder in ["01-First", "02-Next"] {
            let dir = root.path().join("manuscript").join(folder);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("01-Scene.md"), "Words.").unwrap();
        }
        let mut p = Project::load(root.path()).unwrap();
        let first = scene(&p, 0);
        let mill = "![A mill](pictures/mill.png)\n";
        for example in [
            format!("```\n{mill}```\n"),
            format!("As they say.[^1]\n\n[^1]: All day.\n\n    {mill}"),
        ] {
            p.nodes[first].body = format!("{mill}\n{example}");
            let c = laid(&p, 1, mill, 0);
            assert_eq!(c.scenes, [scene(&p, 1)]);
            assert!(
                c.typst.contains("[#\"Fig. 2. \"#\"A mill\"]"),
                "{example}: {}",
                c.typst
            );
        }
    }

    #[test]
    fn nothing_a_writer_types_is_read_as_typst() {
        let (root, p) = book("strings", &["x"]);
        let text = "#panic() \\ \"half [a call $x$ `code` // *so* ]\n";
        let c = laid(&p, 0, text, 0);
        holds(&c);
        assert!(!c.typst.contains("\n#panic") && !c.typst.contains("[#panic"));
        let _ = std::fs::remove_dir_all(root);
    }

    /// Word and the paperback print it again for each of its numbers.
    #[test]
    fn a_note_with_two_numbers_is_told_under_both() {
        let (root, p) = book("note-twice", &["x"]);
        let text = "A[^n]. B[^N].\n\n[^n]: Said *so*.";
        let c = laid(&p, 0, text, 0);
        holds(&c);
        assert_eq!(c.typst.matches("#footnote[").count(), 2, "{}", c.typst);
        assert!(!c.typst.contains("#super[\\*]"), "{}", c.typst);
        // The cursor is in one place, so only the first is the scene's.
        let said = c.pieces.iter().filter(|p| p.line == 2);
        assert_eq!(said.map(words).collect::<Vec<_>>(), ["Said ", "so", "."]);

        // A page can't grow without an end.
        let text = format!(
            "{}\n\n[^n]: {}",
            "A[^n]. ".repeat(60),
            "word ".repeat(40_000)
        );
        let c = laid(&p, 0, &text, 0);
        assert!(c.typst.len() < 6 * 1024 * 1024, "{}", c.typst.len());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn notes_citations_tables_and_empty_lines_have_their_place() {
        let (root, p) = book("blocks", &["x"]);
        let text = "It rained [@rao].[^1]\n\n```typst\n#table()\n```\n\n\n[^1]: All *day*.\n";
        let c = laid(&p, 0, text, 5);
        holds(&c);
        let all: Vec<(String, usize)> = c.pieces.iter().map(|p| (words(p), p.line)).collect();
        assert_eq!(all[0], ("It rained (Rao 42).".to_string(), 0));
        // Every letter of a citation is the whole of it.
        let cite = &c.pieces[0].letters[12];
        assert_eq!((cite.from, cite.to), (10, 16));
        assert_eq!(
            all[1..4],
            [
                ("All ".to_string(), 7),
                ("day".to_string(), 7),
                (".".to_string(), 7)
            ]
        );
        assert!(c.typst.contains("#footnote[#\"All \""));
        assert!(c.pieces[4].locked && c.pieces[4].line == 2);
        // The empty line the cursor is in, and not the others.
        assert_eq!(all[5], (NOTHING.to_string(), 5));
        assert_eq!(all.len(), 6);
        let _ = std::fs::remove_dir_all(root);
    }
}
