//! The whole desk, played by a writer who does everything in random order.
//! After every step the page, the files, a book that's opened afresh and the
//! search all have to say what the model says: every word is there, once,
//! and where it was put. `crates/grimoire-core/tests/play_writer.rs` plays the
//! page alone, much faster. How to play more of it is in `writer/hunt.rs`.

#[path = "../../crates/grimoire-core/tests/writer/scenes.rs"]
mod scenes;
#[path = "../../crates/grimoire-core/tests/writer/mod.rs"]
mod writer;

use super::*;
use crate::app::HistoryItem;
use crate::app::page::Format;
use crate::palette::Action;
use grimoire_core::clean::{Block, Side};
use grimoire_core::editor::Editor;
use grimoire_core::project::{Area, Kind};
use grimoire_core::search;
use std::collections::{BTreeMap, HashSet};
use writer::hunt::{Dice, Round, hunt};
use writer::model::{Fault, Text, fault, say, seen};
use writer::page::{Act, Hands, Page, Press, Scene, Words, any, detour};

/// One line of the outline.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    id: usize,
    depth: usize,
    scene: bool,
    title: String,
}

/// The outline as the model has it, without a word of what's in the scenes.
#[derive(Clone, Debug, PartialEq, Default)]
struct Shape {
    book: Vec<Row>,
    trash: Vec<Row>,
}

struct Leaf {
    scene: Scene,
    /// Every text it was ever saved as, for its history.
    ever: HashSet<String>,
}

#[derive(Clone)]
struct Replacement {
    id: usize,
    before: String,
    after: String,
    written_since: bool,
}

/// One thing the outline can undo.
#[derive(Clone)]
enum Change {
    Shape(Shape, Shape),
    /// A word replaced everywhere: each scene's text before and after.
    Words(Vec<Replacement>),
    /// A folder was made again for what came back, and undo leaves it there.
    Made,
}

/// One project, as it should be.
struct Book {
    root: PathBuf,
    shape: Shape,
    leaves: BTreeMap<usize, Leaf>,
    /// Where each row's file is now. Only to find a row on the desk.
    paths: BTreeMap<usize, PathBuf>,
    /// What the outline can undo: before and after.
    undo: Vec<Change>,
    redo: Vec<Change>,
    /// The folders that something in the Trash was in, from the inside out.
    homes: BTreeMap<usize, Vec<(Row, PathBuf)>>,
    ids: usize,
    /// Where each scene stood in its own history when a word was replaced in it,
    /// or that was undone. Anywhere else, and it was written in since.
    stood: BTreeMap<usize, (usize, usize)>,
}

impl Book {
    fn written_since(&mut self, id: usize) -> bool {
        let scene = &self.leaves[&id].scene;
        let now = (scene.past.len(), scene.at);
        if self.stood.get(&id).is_none_or(|was| *was == now) {
            return false;
        }
        // This edit counts for every outstanding step on either stack,
        // but never for a replacement about to be made.
        for change in self.undo.iter_mut().chain(&mut self.redo) {
            if let Change::Words(scenes) = change {
                for scene in scenes.iter_mut().filter(|s| s.id == id) {
                    scene.written_since = true;
                }
            }
        }
        true
    }

    fn stands_here(&mut self, id: usize) {
        let scene = &self.leaves[&id].scene;
        self.stood.insert(id, (scene.past.len(), scene.at));
    }
}

/// A line of the outline as it really is.
struct Real {
    depth: usize,
    scene: bool,
    title: String,
    body: String,
    path: PathBuf,
}

fn real(p: &Project, area: Area) -> Vec<Real> {
    fn walk(p: &Project, i: usize, depth: usize, out: &mut Vec<Real>) {
        for &c in &p.nodes[i].children {
            let n = &p.nodes[c];
            out.push(Real {
                depth,
                scene: n.kind == Kind::Scene,
                title: n.title.clone(),
                body: n.body.clone(),
                path: n.path.clone(),
            });
            walk(p, c, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    for &r in p.roots.iter().filter(|&&r| p.nodes[r].area == area) {
        walk(p, r, 0, &mut out);
    }
    out
}

/// A file ends with a line break of its own, and empty lines at the start of a
/// scene are read as the ones under its details.
fn words_of(body: &str) -> &str {
    body.trim_matches('\n')
}

/// The row at `i` and all that's in it.
fn whole(rows: &[Row], i: usize) -> std::ops::Range<usize> {
    let inside = rows[i + 1..].iter().take_while(|r| r.depth > rows[i].depth);
    i..i + 1 + inside.count()
}

fn pulled_out(rows: &mut Vec<Row>, i: usize) -> Vec<Row> {
    let mut out: Vec<Row> = rows.drain(whole(rows, i)).collect();
    let depth = out[0].depth;
    out.iter_mut().for_each(|r| r.depth -= depth);
    out
}

/// The row that `i` is in.
fn holder(rows: &[Row], i: usize) -> Option<usize> {
    (0..i).rev().find(|&j| rows[j].depth < rows[i].depth)
}

impl Book {
    /// Remember what it was in, before it goes to the Trash.
    fn was_in(&mut self, rows: &[Row], i: usize) {
        let mut homes = Vec::new();
        let mut at = i;
        while let Some(up) = holder(rows, at) {
            homes.push((rows[up].clone(), self.paths[&rows[up].id].clone()));
            at = up;
        }
        self.homes.insert(rows[i].id, homes);
    }

    fn says(&self, rows: &[Row]) -> String {
        rows.iter()
            .map(|r| {
                let what = if r.scene { "" } else { "/" };
                format!("    {}{}{what}\n", "  ".repeat(r.depth), r.title)
            })
            .collect()
    }

    fn same(&self, row: &Row, there: &Real) -> bool {
        row.scene == there.scene
            && row.title == there.title
            && (!row.scene || words_of(self.leaves[&row.id].scene.raw()) == words_of(&there.body))
    }

    /// Those rows, in that order, with those words. The paths, if so.
    fn follows(&self, rows: &[Row], there: &[Real]) -> Option<Vec<(usize, PathBuf)>> {
        let base = there.first()?.depth - rows.first()?.depth;
        let fits = rows.len() == there.len()
            && rows
                .iter()
                .zip(there)
                .all(|(r, t)| r.depth + base == t.depth && self.same(r, t));
        let paths = rows.iter().zip(there);
        fits.then(|| paths.map(|(r, t)| (r.id, t.path.clone())).collect())
    }

    /// The same outline with the same words, on the desk or on the disk.
    fn stands(&self, shape: &Shape, p: &Project, at: &str) -> Result<Vec<(usize, PathBuf)>, Fault> {
        let (book, trash) = (real(p, Area::Manuscript), real(p, Area::Trash));
        let show = |there: &[Real]| -> String {
            there
                .iter()
                .map(|t| {
                    let words = if t.scene {
                        format!(": {:?}", t.body)
                    } else {
                        "/".into()
                    };
                    format!("    {}{}{words}\n", "  ".repeat(t.depth), t.title)
                })
                .collect()
        };
        let mut paths = Vec::new();
        if !(book.is_empty() && shape.book.is_empty()) {
            let Some(found) = self.follows(&shape.book, &book) else {
                for (r, t) in shape.book.iter().zip(&book) {
                    if r.scene && t.scene && r.title == t.title && !self.same(r, t) {
                        return fault(
                            &format!("a scene has other words {at}"),
                            format!(
                                "{} should say:\n{}\nIt says:\n{}\nIt should be:\n{}It is:\n{}",
                                r.title,
                                self.leaves[&r.id].scene.raw(),
                                t.body,
                                self.says(&shape.book),
                                show(&book)
                            ),
                        );
                    }
                }
                return fault(
                    &format!("the outline is another one {at}"),
                    format!(
                        "It should be:\n{}It is:\n{}",
                        self.says(&shape.book),
                        show(&book)
                    ),
                );
            };
            paths.extend(found);
        }
        // The Trash has an order of its own.
        let parts = |depths: Vec<usize>| {
            let starts: Vec<usize> = (0..depths.len()).filter(|&i| depths[i] == 0).collect();
            let ends = starts.iter().skip(1).copied().chain([depths.len()]);
            starts.iter().copied().zip(ends).collect::<Vec<_>>()
        };
        let mut left = parts(trash.iter().map(|t| t.depth).collect());
        for (a, b) in parts(shape.trash.iter().map(|t| t.depth).collect()) {
            let rows = &shape.trash[a..b];
            let found = left
                .iter()
                .find_map(|&(c, d)| Some((c, self.follows(rows, &trash[c..d])?)));
            let Some((c, found)) = found else {
                return fault(
                    &format!("the Trash is another one {at}"),
                    format!(
                        "It should have:\n{}It has:\n{}",
                        self.says(&shape.trash),
                        show(&trash)
                    ),
                );
            };
            left.retain(|l| l.0 != c);
            paths.extend(found);
        }
        if !left.is_empty() {
            return fault(
                &format!("the Trash has something more {at}"),
                format!(
                    "It should have:\n{}It has:\n{}",
                    self.says(&shape.trash),
                    show(&trash)
                ),
            );
        }
        Ok(paths)
    }
}

/// It's the text now, by something else than the keys.
fn push(scene: &mut Scene, raw: &str) {
    let since = match &scene.given {
        Some(given) => scene.past.iter().position(|p| p.0 == *given).unwrap_or(0),
        None => 0,
    };
    let since = since.min(scene.at);
    let was = words_of(&scene.past[since].0);
    if scene.past[since..=scene.at]
        .iter()
        .all(|p| words_of(&p.0) == was)
    {
        scene.given = Some(raw.to_string());
    }
    scene.now = writer::model::read_afresh(raw);
    scene.past.truncate(scene.at + 1);
    scene.past.push((raw.to_string(), scene.now.clone()));
    scene.at += 1;
}

/// Where a word stands on a line, as a word of its own.
fn places(p: &writer::model::Para, word: &str) -> Vec<(usize, usize)> {
    let part = |l: &writer::model::Letter| {
        !l.kind.whole() && (l.c.is_alphanumeric() || "’'\u{301}\u{308}".contains(l.c))
    };
    // With a letter on both sides `_` is one of the word, as in `one_two`.
    let joins = |i: usize| {
        p.letters[i].c == '_'
            && i > 0
            && part(&p.letters[i - 1])
            && p.letters.get(i + 1).is_some_and(part)
    };
    let mut out = Vec::new();
    let mut a = 0;
    while a < p.letters.len() {
        // A comment has its signs around it, though the page hides them.
        let kind = p.letters[a].kind;
        let same = |i: &usize| (part(&p.letters[*i]) || joins(*i)) && p.letters[*i].kind == kind;
        let end = (a..p.letters.len()).take_while(same).count() + a;
        let there: String = p.letters[a..end].iter().map(|l| l.c).collect();
        if there == word {
            out.push((a, end));
        }
        a = end.max(a + 1);
    }
    out
}

impl Hands for Desk {
    fn editor(&self) -> &Editor {
        &self.app.editor
    }
    fn editor_mut(&mut self) -> &mut Editor {
        &mut self.app.editor
    }
    fn press(&mut self, key: Press) {
        const SHIFT: KeyModifiers = KeyModifiers::SHIFT;
        const CTRL: KeyModifiers = KeyModifiers::CONTROL;
        const NONE: KeyModifiers = KeyModifiers::NONE;
        let (code, with) = match key {
            Press::Char(c) => (KeyCode::Char(c), NONE),
            Press::Enter => (KeyCode::Enter, NONE),
            Press::ShiftEnter => (KeyCode::Enter, SHIFT),
            Press::Backspace => (KeyCode::Backspace, NONE),
            Press::Delete => (KeyCode::Delete, NONE),
            Press::WordBack => (KeyCode::Backspace, CTRL),
            Press::WordOn => (KeyCode::Delete, CTRL),
            Press::Copy => (KeyCode::Char('c'), CTRL),
            Press::Cut => (KeyCode::Char('x'), CTRL),
            Press::Paste => (KeyCode::Char('v'), CTRL),
            Press::Undo => (KeyCode::Char('z'), CTRL),
            Press::Redo => (KeyCode::Char('y'), CTRL),
            Press::Italic => return self.run(Action::Italic),
            Press::Bold => return self.run(Action::Bold),
            Press::SelectAll => (KeyCode::Char('a'), CTRL),
            Press::Right => (KeyCode::Right, NONE),
            Press::ShiftRight => (KeyCode::Right, SHIFT),
            Press::Top => (KeyCode::Home, CTRL),
            Press::ParagraphDown => (KeyCode::Down, CTRL),
            Press::ShiftParagraphDown => (KeyCode::Down, CTRL | SHIFT),
            Press::Format(side, block) => {
                return self.run(Action::Format(match (side, block) {
                    (_, Some(Block::Heading(n))) => Format::Heading(n),
                    (_, Some(Block::Text)) => Format::Plain,
                    (_, Some(Block::Quote)) => Format::Quote,
                    (_, Some(Block::Bullet)) => Format::Bullets,
                    (_, Some(Block::Number(_))) => Format::Numbers,
                    (Some(Side::Right), None) => Format::Right,
                    _ => Format::Centre,
                }));
            }
        };
        Desk::press(self, KeyEvent::new(code, with));
    }
    fn paste_outside(&mut self, text: &str) {
        dispatch_event(&mut self.app, Event::Paste(text.into()), &mut self.armed);
        self.draw();
    }
    fn clip(&self) -> String {
        self.app.clipboard_text()
    }
}

impl Desk {
    pub(super) fn run(&mut self, action: Action) {
        self.app.run_action(action);
        self.draw();
    }
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Page(Act),
    Go,
    New,
    NewChapter,
    NewPart,
    Rename,
    Move,
    Trash,
    Restore,
    TreeUndo,
    TreeRedo,
    Split,
    Join,
    Save,
    Reopen,
    Version,
    Source,
    Footnote,
    Comment,
    Second,
    Beside,
    Replace,
    Switch,
    Note,
}

const STEPS: [(Step, usize); 23] = [
    (Step::Go, 8),
    (Step::New, 4),
    (Step::NewChapter, 2),
    (Step::NewPart, 1),
    (Step::Rename, 3),
    (Step::Move, 6),
    (Step::Trash, 3),
    (Step::Restore, 3),
    (Step::TreeUndo, 4),
    (Step::TreeRedo, 3),
    (Step::Split, 4),
    (Step::Join, 3),
    (Step::Save, 3),
    (Step::Reopen, 2),
    (Step::Version, 3),
    (Step::Source, 3),
    (Step::Footnote, 2),
    (Step::Comment, 2),
    (Step::Second, 2),
    (Step::Beside, 2),
    (Step::Replace, 3),
    (Step::Switch, 2),
    (Step::Note, 1),
];

fn script(seed: u64) -> Vec<(Step, u64)> {
    let mut dice = Dice(seed.wrapping_mul(7919).wrapping_add(1));
    let all: usize = STEPS.iter().map(|s| s.1).sum();
    (0..40)
        .map(|_| {
            let step = if dice.often(50) {
                Step::Page(any(&mut dice))
            } else {
                let mut n = dice.below(all);
                let found = STEPS.iter().find(|s| {
                    let here = n < s.1;
                    n = n.saturating_sub(s.1);
                    here
                });
                found.map_or(Step::Save, |s| s.0)
            };
            (step, dice.next())
        })
        .collect()
}

const UNSURE: &str = "a comment that isn't whole";

type Done = Result<(), Fault>;

struct Player<'a> {
    desk: Desk,
    book: Book,
    clip: Text,
    words: Words,
    round: &'a mut Round,
    /// Whether it's saved after every step, or only now and then.
    careful: bool,
    /// Whether the project file is kept up as well.
    with_book: bool,
    /// The project that's put away.
    other: Book,
    /// The open scene's text since a word was replaced everywhere, or that was
    /// undone. Until it changes, Ctrl-Z on the page is about all of that, or
    /// Ctrl-Y if it was undone.
    replaced: Option<BTreeMap<usize, String>>,
    /// It was undone.
    taken_back: bool,
    /// What was written in Brain.
    notes: Vec<String>,
}

impl Player<'_> {
    fn act(&mut self, step: Step, dice: &mut Dice) -> Done {
        let name = match step {
            Step::Page(act) => format!("{act:?}"),
            step => format!("{step:?}"),
        };
        // What a comment in a comment is, or half of one, isn't said anywhere.
        let halves = |l: &String| l.matches("%%").count() % 2 == 1 || l.matches("%%").count() > 2;
        let half = self.desk.app.editor.lines.iter().any(halves);
        let done = self.one(step, dice).and_then(|()| self.look(dice));
        // The help: from the page if you haven't typed since. In any scene.
        let same = |all: &BTreeMap<usize, String>| {
            all.iter().all(|(id, raw)| {
                let leaf = self.book.leaves.get(id);
                leaf.is_none_or(|leaf| words_of(raw) == words_of(leaf.scene.raw()))
            })
        };
        if !self.replaced.as_ref().is_some_and(same) {
            self.replaced = None;
        }
        let half = half || self.desk.app.editor.lines.iter().any(halves);
        let sure = |f: &Fault| f.kind == "a comment isn't one";
        if done.as_ref().is_err_and(|f| !sure(f)) && detour() && half {
            return Err(Fault {
                kind: UNSURE.into(),
                detail: String::new(),
            });
        }
        done.map_err(|f| Fault {
            kind: if f.kind.contains(" · ") {
                f.kind
            } else {
                format!("{} · {name}", f.kind)
            },
            detail: format!("{}\nThe status line: {}\n", f.detail, self.desk.app.msg),
        })
    }

    /// Everything agrees with the model.
    fn look(&mut self, dice: &mut Dice) -> Done {
        if self.desk.app.overlay != Overlay::None {
            return fault("a box stays open", self.desk.screen());
        }
        let shape = self.book.shape.clone();
        self.settle_tree(shape)?;
        if let Some(id) = self.open_id() {
            let leaf = &self.book.leaves[&id];
            let page = seen(&self.desk.app.editor);
            if page != leaf.scene.now {
                return fault(
                    "the page isn't what was written",
                    format!(
                        "It should be:\n{}It is:\n{}",
                        say(&leaf.scene.now),
                        say(&page)
                    ),
                );
            }
        }
        self.drawn()?;
        // It can be saved at any step, and a version is kept.
        for leaf in self.book.leaves.values_mut() {
            leaf.ever.insert(leaf.scene.raw().to_string());
        }
        if self.careful {
            self.save()?;
        }
        self.search(dice)
    }

    /// What's on the screen, letter by letter.
    fn drawn(&mut self) -> Done {
        // All of it again: a cell under a wide sign keeps what it had before.
        self.desk.term.clear().unwrap();
        self.desk.draw();
        let app = &self.desk.app;
        let e = &app.editor;
        let whole = |c: &grimoire_core::clean::Cell| c.kind.whole();
        if app.open.is_none() || (0..e.lines.len()).any(|y| e.face(y).cells.iter().any(whole)) {
            return Ok(());
        }
        // An accent that's kept as a sign of its own, and italics end before it:
        // it's in the text, and has no letter to stand on.
        let adrift = |l: &String| l.contains("*\u{301}") || l.contains("*\u{308}");
        if e.lines.iter().any(adrift) {
            return Ok(());
        }
        let mut want = String::new();
        for (y, p) in seen(e).iter().enumerate() {
            if writer::model::is_break(p) {
                return Ok(());
            }
            if matches!(p.block, Block::Bullet | Block::Number(_)) {
                want.push_str(&p.block.sign());
            }
            want.extend(e.face(y).cells.iter().map(|c| c.c));
        }
        let bare = |s: String| -> String {
            // A quotation has a line beside it.
            s.chars()
                .filter(|c| !c.is_whitespace() && *c != '│')
                .collect()
        };
        let want = bare(want);
        let r = app
            .view_rect(app.views.active)
            .inner(ratatui::layout::Margin::new(1, 1));
        let buf = self.desk.term.backend().buffer();
        let mut there = String::new();
        let mut blank = 0;
        for y in r.y..r.bottom() {
            let before = there.trim_end().len();
            let mut x = r.x;
            while x < r.right() {
                there.push_str(buf[(x, y)].symbol());
                // A wide sign covers the next cell, whatever is left in it.
                x += crate::text::width(buf[(x, y)].symbol()).max(1) as u16;
            }
            let empty = there.trim_end().len() == before;
            blank = if empty { blank + 1 } else { 0 };
        }
        let there = bare(there);
        // More empty rows at the end than the text has: that's all of it.
        let empty = |l: &&String| l.trim().is_empty();
        let ends = blank > e.lines.iter().filter(empty).count();
        let right = match (e.scroll == 0, ends) {
            (true, true) => want == there,
            (true, false) => want.starts_with(&there),
            (false, true) => want.ends_with(&there),
            (false, false) => want.contains(&there),
        };
        if !want.is_empty() && (there.is_empty() || !right) {
            return fault(
                "the screen doesn't show the words",
                format!(
                    "{there}\nand it should be\n{want}\nThe text from row {}: {:?}\n{}",
                    e.scroll,
                    e.lines,
                    self.desk.screen()
                ),
            );
        }
        Ok(())
    }

    /// The outline is that one now, with every scene's words.
    fn settle_tree(&mut self, shape: Shape) -> Done {
        self.desk.app.flush();
        let paths = (self.book).stands(&shape, &self.desk.app.project, "on the desk")?;
        self.book.paths = paths.into_iter().collect();
        self.book.shape = shape;
        if let Some(id) = self.open_id() {
            self.came_back(id);
        }
        Ok(())
    }

    /// The outline changed, and its own undo knows how to go back.
    fn tree_step(&mut self, before: Shape, after: Shape) -> Done {
        self.settle_tree(after.clone())?;
        self.book.undo.push(Change::Shape(before, after));
        self.book.redo.clear();
        self.replaced = None;
        Ok(())
    }

    fn save(&mut self) -> Done {
        self.desk.ctrl('s');
        let there = Project::load(&self.book.root).unwrap();
        self.book.stands(&self.book.shape, &there, "on the disk")?;
        Ok(())
    }

    /// The lines with that word, as they stand in the files.
    fn lines_with(&self, word: &str) -> String {
        let raws = self.book.leaves.values().map(|leaf| leaf.scene.raw());
        let lines = raws.flat_map(str::lines).filter(|l| l.contains(word));
        lines.collect::<Vec<_>>().join("\n")
    }

    /// A few words are found where they are, and nowhere else.
    fn search(&mut self, dice: &mut Dice) -> Done {
        let app = &self.desk.app;
        for _ in 0..2 {
            let word = format!("w{}", 1 + dice.below(self.words.0.max(1)));
            let mut want = BTreeMap::new();
            let mut skip = false;
            for row in self.book.shape.book.iter().filter(|r| r.scene) {
                let text = &self.book.leaves[&row.id].scene.now;
                // Nor is it said what a comment in a comment is, or that one
                // ends where the next begins, in the middle of a word.
                let raw = self.book.leaves[&row.id].scene.raw();
                let there = raw.contains(&word) || text.iter().any(|p| p.words().contains(&word));
                let nested = there && raw.lines().any(|l| l.matches("%%").count() > 2);
                // Apostrophes follow Find's contraction and possessive rules.
                let beside = |c: char| "’'".contains(c);
                let odd = text.iter().any(|p| {
                    let words = p.words();
                    let mut at = words.match_indices(&word);
                    at.any(|(i, _)| {
                        words[..i].ends_with(beside) || words[i + word.len()..].starts_with(beside)
                    })
                });
                if nested || odd {
                    skip = true;
                    break;
                }
                let count = |p: &writer::model::Para| places(p, &word).len();
                let n: usize = text.iter().map(count).sum();
                if n > 0 {
                    want.insert(self.book.paths[&row.id].clone(), n);
                }
            }
            if skip {
                continue;
            }
            let mut found = BTreeMap::new();
            for hit in search::book(&app.project, &app.parents, &word, search::Opts::default()) {
                *found.entry(hit.path).or_insert(0) += 1;
            }
            if found != want {
                return fault(
                    "the search doesn't find what's there",
                    format!(
                        "{word} is in {want:?}\nand it finds {found:?}\nThe scenes:\n{}",
                        self.lines_with(&word)
                    ),
                );
            }
        }
        Ok(())
    }

    fn open_id(&self) -> Option<usize> {
        let open = self.desk.app.open?;
        let path = &self.desk.app.project.nodes[open].path;
        let mut found = self.book.paths.iter().filter(|p| p.1 == path);
        found.next().map(|p| *p.0)
    }

    fn focus(&mut self, on: Focus) -> bool {
        for _ in 0..8 {
            if self.desk.app.focus == on {
                return true;
            }
            self.desk.key(KeyCode::Tab);
        }
        false
    }

    /// The outline has the keys, and that row is selected.
    fn pick(&mut self, id: usize) -> Done {
        if !self.focus(Focus::Tree) {
            return fault("Tab doesn't get to the outline", self.desk.screen());
        }
        let app = &mut self.desk.app;
        let path = &self.book.paths[&id];
        let mut at = app.project.nodes.iter().position(|n| n.path == *path);
        let row = at;
        while let Some(i) = at {
            at = app.parents[i];
            if let Some(up) = at {
                app.project.nodes[up].expanded = true;
            }
        }
        app.refresh_visible();
        let Some(sel) = app.visible.iter().position(|&v| Some(v) == row) else {
            return fault("a row isn't in the outline", format!("{path:?}"));
        };
        app.sel = sel;
        self.desk.draw();
        Ok(())
    }

    fn any_row(&self, dice: &mut Dice, fits: impl Fn(&Row) -> bool) -> Option<usize> {
        let rows = &self.book.shape.book;
        let some: Vec<usize> = (0..rows.len()).filter(|&i| fits(&rows[i])).collect();
        (!some.is_empty()).then(|| *dice.one(&some))
    }

    /// The page has the keys, with a scene of the book on it.
    fn at_the_page(&mut self, dice: &mut Dice) -> Result<Option<usize>, Fault> {
        let in_book = |id: usize| self.book.shape.book.iter().any(|r| r.id == id);
        if self.open_id().is_none_or(|id| !in_book(id)) {
            let Some(i) = self.any_row(dice, |r| r.scene) else {
                return Ok(None);
            };
            self.go(self.book.shape.book[i].id)?;
        }
        for _ in 0..8 {
            if !self.desk.app.focus.is_editor() {
                self.desk.key(KeyCode::Tab);
            }
        }
        if !self.desk.app.focus.is_editor() {
            return fault("Tab doesn't get to the page", self.desk.screen());
        }
        let id = self.open_id();
        if let Some(id) = id {
            self.came_back(id);
        }
        Ok(id)
    }

    fn go(&mut self, id: usize) -> Done {
        self.pick(id)?;
        self.desk.key(KeyCode::Enter);
        if self.open_id() != Some(id) {
            return fault("Enter doesn't open the scene", self.desk.screen());
        }
        self.came_back(id);
        Ok(())
    }

    /// A scene that was read again ends with the line break of its file.
    fn came_back(&mut self, id: usize) {
        let raw = self.desk.app.editor.text();
        if let Some(leaf) = self.book.leaves.get_mut(&id)
            && raw != leaf.scene.raw()
            && words_of(&raw) == words_of(leaf.scene.raw())
        {
            let scene = &mut leaf.scene;
            let was = (scene.past.len(), scene.at);
            scene.now = seen(&self.desk.app.editor);
            scene.at += 1;
            scene.past.insert(scene.at, (raw, scene.now.clone()));
            // Nobody wrote in it.
            if let Some(stood) = self.book.stood.get_mut(&id).filter(|stood| **stood == was) {
                *stood = (scene.past.len(), scene.at);
            }
        }
    }

    fn title(&self, id: usize) -> String {
        let rows = self.book.shape.book.iter().chain(&self.book.shape.trash);
        let row = rows.into_iter().find(|r| r.id == id);
        row.map_or("nothing".into(), |r| r.title.clone())
    }

    fn page<T>(
        &mut self,
        id: usize,
        act: impl FnOnce(&mut Page<'_, Desk>) -> Result<T, Fault>,
    ) -> Result<T, Fault> {
        let Some(leaf) = self.book.leaves.get_mut(&id) else {
            return fault("a scene without words", id.to_string());
        };
        act(&mut Page {
            hands: &mut self.desk,
            scene: &mut leaf.scene,
            clip: &mut self.clip,
            words: &mut self.words,
            round: self.round,
        })
    }

    fn one(&mut self, step: Step, dice: &mut Dice) -> Done {
        match step {
            Step::Page(act) => {
                let Some(id) = self.at_the_page(dice)? else {
                    return Ok(());
                };
                let raw = self.book.leaves[&id].scene.raw();
                let fresh = (self.replaced.as_ref()).is_some_and(|all| {
                    all.get(&id).map(|raw| words_of(raw)) == Some(words_of(raw))
                });
                let is_ours = match act {
                    Act::Undo | Act::UndoAll => !self.taken_back,
                    Act::Redo => self.taken_back,
                    _ => false,
                };
                if fresh && is_ours {
                    return self.tree_undo(!matches!(act, Act::Redo), false);
                }
                let was = raw.to_string();
                self.page(id, |page| page.act(act, dice))?;
                // An empty line at the end is something written, too.
                if self.book.leaves[&id].scene.raw() != was {
                    self.replaced = None;
                }
                Ok(())
            }
            Step::Go => {
                let Some(i) = self.any_row(dice, |r| r.scene) else {
                    return Ok(());
                };
                let id = self.book.shape.book[i].id;
                let said = format!("opens {}", self.title(id));
                self.round.did("opens another scene", said);
                self.go(id)
            }
            Step::New => {
                // Beside a scene, or into a chapter.
                let chapter = |i: usize| {
                    let rows = &self.book.shape.book;
                    let inside = &rows[whole(rows, i)];
                    rows[i].scene || inside[1..].iter().all(|r| r.scene) && rows[i].depth == 1
                };
                let rows = 0..self.book.shape.book.len();
                let some: Vec<usize> = rows.filter(|&i| chapter(i)).collect();
                if some.is_empty() {
                    return Ok(());
                }
                let i = *dice.one(&some);
                self.create(i, 'n', dice).map(drop)
            }
            Step::NewChapter | Step::NewPart => {
                let Some(i) = self.any_row(dice, |_| true) else {
                    return Ok(());
                };
                let key = if matches!(step, Step::NewPart) {
                    'p'
                } else {
                    'c'
                };
                self.create(i, key, dice).map(drop)
            }
            Step::Rename => {
                let Some(i) = self.any_row(dice, |_| true) else {
                    return Ok(());
                };
                let before = self.book.shape.clone();
                let row = before.book[i].clone();
                let title = self.a_title(row.scene, dice);
                let said = format!("renames {} to {title}", row.title);
                self.round.did("renames", said);
                self.pick(row.id)?;
                self.desk.key(KeyCode::Char('r'));
                self.desk.typed(&title);
                self.desk.key(KeyCode::Enter);
                let mut after = before.clone();
                after.book[i].title = title;
                self.tree_step(before, after)
            }
            Step::Move => self.shift(dice),
            Step::Trash => {
                let Some(i) = self.any_row(dice, |_| true) else {
                    return Ok(());
                };
                self.throw(i)
            }
            Step::Restore => {
                let before = self.book.shape.clone();
                if before.trash.is_empty() {
                    return Ok(());
                }
                let i = dice.below(before.trash.len());
                self.bring_back(before, i)
            }
            Step::TreeUndo | Step::TreeRedo => self.tree_undo(matches!(step, Step::TreeUndo), true),
            Step::Split => {
                let Some(id) = self.at_the_page(dice)? else {
                    return Ok(());
                };
                let said = format!("splits {}", self.title(id));
                self.round.log.push(said);
                if !self.page(id, |page| page.cut_rest(dice))? {
                    return Ok(());
                }
                let at = self.book.shape.book.iter().position(|r| r.id == id);
                let Some(new) = self.create(at.unwrap_or(0), 'n', dice)? else {
                    return Ok(());
                };
                self.focus(Focus::Editor);
                self.round.did("splits a scene", "and pastes it there");
                self.page(new, |page| page.paste_at_the_end(dice)).map(drop)
            }
            Step::Join => {
                let Some(id) = self.at_the_page(dice)? else {
                    return Ok(());
                };
                let other = |r: &Row| r.scene && r.id != id;
                let Some(to) = self.any_row(dice, other) else {
                    return Ok(());
                };
                let to = self.book.shape.book[to].id;
                let said = format!("joins {} to {}", self.title(id), self.title(to));
                self.round.log.push(said);
                if !self.page(id, |page| page.cut_all(dice))? {
                    return Ok(());
                }
                self.go(to)?;
                self.round.did("joins two scenes", "and pastes it there");
                self.page(to, |page| page.paste_at_the_end(dice))?;
                let gone = self.book.shape.book.iter().position(|r| r.id == id);
                gone.map_or(Ok(()), |i| self.throw(i))
            }
            Step::Version => self.version(dice),
            Step::Source => self.source(dice),
            Step::Footnote => self.footnote(dice),
            Step::Comment => self.comment(dice),
            Step::Replace => self.replace(dice),
            Step::Switch => self.switch(),
            Step::Note => self.note(dice),
            Step::Second => {
                let Some(i) = self.any_row(dice, |r| r.scene) else {
                    return Ok(());
                };
                let id = self.book.shape.book[i].id;
                let said = format!("opens {} in the second pane", self.title(id));
                self.round.did("opens a scene in the second pane", said);
                let path = self.book.paths[&id].clone();
                self.desk.run(Action::EditSecondary(path));
                if self.open_id() == Some(id) {
                    self.came_back(id);
                }
                Ok(())
            }
            Step::Beside => {
                let Some(i) = self.any_row(dice, |r| r.scene) else {
                    return Ok(());
                };
                let id = self.book.shape.book[i].id;
                let said = format!("shows {} beside the page", self.title(id));
                self.round.did("shows a scene beside the page", said);
                self.pick(id)?;
                self.desk.key(KeyCode::Char('v'));
                Ok(())
            }
            Step::Save => {
                self.round.did("saves", "saves");
                self.save()
            }
            Step::Reopen => {
                self.round.did(
                    "closes and opens the app",
                    "closes the app and opens it again",
                );
                self.reopen()
            }
        }
    }

    /// A chapter is called like its folder, and that can't end with a dot.
    fn a_title(&mut self, scene: bool, dice: &mut Dice) -> String {
        if dice.often(15) {
            // Two can have the same name.
            let same = ["The Lamp", "Été", "灯", "Rain."];
            return dice.one(if scene { &same } else { &same[..3] }).to_string();
        }
        self.words.0 += 1;
        format!("Title {}", self.words.0)
    }

    /// `n`, `c` or `p` on that row.
    fn create(&mut self, i: usize, key: char, dice: &mut Dice) -> Result<Option<usize>, Fault> {
        let before = self.book.shape.clone();
        let title = self.a_title(key == 'n', dice);
        let from = before.book[i].clone();
        let what = match key {
            'n' => "makes a scene",
            'c' => "makes a chapter",
            _ => "makes a part",
        };
        self.round
            .did(what, format!("{what} at {}, called {title}", from.title));
        self.pick(from.id)?;
        self.desk.key(KeyCode::Char(key));
        let asks = matches!(self.desk.app.overlay, Overlay::Create { .. });
        let bare = key == 'n' && before.book.get(i + 1).is_none_or(|r| r.depth <= from.depth);
        if !asks && bare && self.desk.app.msg.contains("has no chapters yet") {
            return Ok(None);
        }
        if !matches!(self.desk.app.overlay, Overlay::Create { .. }) {
            return fault("nothing asks for a name", self.desk.screen());
        }
        self.desk.typed(&title);
        self.desk.key(KeyCode::Enter);
        self.book.ids += 1;
        let id = self.book.ids;
        if key == 'n' {
            let leaf = Leaf {
                scene: Scene::new(""),
                ever: HashSet::from([String::new()]),
            };
            self.book.leaves.insert(id, leaf);
        }
        let new = Row {
            id,
            depth: 0,
            scene: key == 'n',
            title,
        };
        let after = self.landed(before.clone(), vec![new])?;
        if key == 'n' {
            // Last in its chapter.
            let at = |id: usize| after.book.iter().position(|r| r.id == id);
            let (Some(new), Some(home)) = (at(id), at(from.id)) else {
                return fault("it's gone", "");
            };
            let home = if from.scene {
                holder(&after.book, home)
            } else {
                Some(home)
            };
            // Beside chapters a scene would be loose, so it goes in one of them.
            let into = holder(&after.book, new);
            let beside = from.scene && into.is_some_and(|f| holder(&after.book, f) == home);
            let home = if beside { into } else { home };
            let last = home.map_or(after.book.len(), |h| whole(&after.book, h).end);
            if new + 1 != last || into != home {
                return fault(
                    "a new scene isn't last in its chapter",
                    self.book.says(&after.book),
                );
            }
        }
        self.tree_step(before, after)?;
        Ok(Some(id))
    }

    /// Rows that came into the book are somewhere in it, and the rest is as it
    /// was: the outline with them.
    fn landed(&mut self, without: Shape, new: Vec<Row>) -> Result<Shape, Fault> {
        self.desk.app.flush();
        let there = real(&self.desk.app.project, Area::Manuscript);
        let mut best: Option<(usize, Vec<Row>)> = None;
        for at in 0..there.len() {
            let end = at + new.len();
            if end > there.len() || self.book.follows(&new, &there[at..end]).is_none() {
                continue;
            }
            let mut book = without.book.clone();
            if at > book.len() {
                continue;
            }
            let rows = new.iter().cloned().map(|mut r| {
                r.depth += there[at].depth;
                r
            });
            book.splice(at..at, rows);
            let Some(paths) = self.book.follows(&book, &there) else {
                continue;
            };
            // Two empty scenes with one name fit in each other's place. The
            // files of the others say which is which.
            let stay = |(id, path): &&(usize, PathBuf)| self.book.paths.get(id) == Some(path);
            let kept = paths.iter().filter(stay).count();
            if best.as_ref().is_none_or(|b| b.0 < kept) {
                best = Some((kept, book));
            }
        }
        if let Some((_, book)) = best {
            let trash = without.trash;
            return Ok(Shape { book, trash });
        }
        // Say what's wrong.
        self.book
            .stands(&without, &self.desk.app.project, "after that")?;
        fault("it didn't come", self.book.says(&without.book))
    }

    /// Is there another scene with the same name and the same words?
    fn twin(&self, row: &Row, rows: &[Row]) -> bool {
        let words = |r: &Row| Some(words_of(self.book.leaves.get(&r.id)?.scene.raw()).to_string());
        let twin = |r: &Row| r.id != row.id && r.title == row.title && words(r) == words(row);
        rows.iter().any(twin)
    }

    fn shift(&mut self, dice: &mut Dice) -> Done {
        let Some(i) = self.any_row(dice, |_| true) else {
            return Ok(());
        };
        let before = self.book.shape.clone();
        let up = dice.often(50);
        let row = before.book[i].clone();
        if self.twin(&row, &before.book) {
            return Ok(());
        }
        let said = if up { "up" } else { "down" };
        self.round.did(
            "moves in the outline",
            format!("moves {} {said}", row.title),
        );
        self.pick(row.id)?;
        self.desk.key(KeyCode::Char(if up { 'K' } else { 'J' }));
        if self.desk.app.msg.contains("it's already") {
            let said = self.desk.app.msg.clone();
            let edge = if up {
                before.book[..i].iter().all(|r| r.depth < row.depth)
            } else {
                let rest = &before.book[whole(&before.book, i).end..];
                rest.iter().all(|r| r.depth < row.depth)
            };
            // Between chapters without a part and parts it can stop earlier.
            let chapter = |two: &[Row]| two[0].depth == 0 && !two[0].scene && two[1].scene;
            let mixed = before.book.iter().any(|r| r.depth == 0 && r.scene)
                || before.book.windows(2).any(chapter);
            if !edge && !mixed {
                return fault("it says it's first or last, and it isn't", said);
            }
            return Ok(());
        }
        let mut after = before.clone();
        let moved = pulled_out(&mut after.book, i);
        let after = self.landed(after, moved)?;
        if after.book == before.book {
            return fault("it stays where it is, and nothing says why", row.title);
        }
        let now = after.book.iter().position(|r| r.id == row.id).unwrap_or(i);
        if up && now >= i && after.book[now].depth == row.depth || !up && now < i {
            return fault(
                "it moved the other way",
                format!(
                    "Before:\n{}After:\n{}",
                    self.book.says(&before.book),
                    self.book.says(&after.book)
                ),
            );
        }
        self.tree_step(before, after)
    }

    fn bring_back(&mut self, before: Shape, i: usize) -> Done {
        let row = before.trash[i].clone();
        // Two that are the same to the letter can't be told apart here.
        if self.twin(&row, &before.trash) {
            return Ok(());
        }
        // A folder gets a number after its name when that is taken.
        let taken = |r: &Row| !r.scene && !row.scene && r.title == row.title;
        if before.book.iter().any(taken) {
            return Ok(());
        }
        // The way out of the Trash, for something in a folder there: that
        // folder, and what it was in.
        let mut homes = Vec::new();
        let mut at = i;
        while let Some(up) = holder(&before.trash, at) {
            homes.push((before.trash[up].clone(), PathBuf::new()));
            at = up;
        }
        let inside = !homes.is_empty();
        homes.extend(
            self.book
                .homes
                .get(&before.trash[at].id)
                .cloned()
                .unwrap_or_default(),
        );
        let said = format!("brings back {}", row.title);
        self.round.did("brings back from the Trash", said);
        self.pick(row.id)?;
        self.desk.key(KeyCode::Char('u'));
        let mut after = before.clone();
        let back = pulled_out(&mut after.trash, i);
        // A chapter that moved since is in another part, and that one can be in
        // the Trash with it.
        let mut gone: Vec<Row> = Vec::new();
        let mut homes = homes.into_iter().map(|h| h.0).collect::<Vec<_>>();
        while !homes.is_empty() {
            let mut home = homes.remove(0);
            if before.book.iter().any(|b| b.id == home.id) {
                break;
            }
            if let Some(mut at) = before.trash.iter().position(|t| t.id == home.id) {
                // It can have another name by now.
                home = before.trash[at].clone();
                homes.clear();
                while let Some(up) = holder(&before.trash, at) {
                    homes.push(before.trash[up].clone());
                    at = up;
                }
                let more = self.book.homes.get(&before.trash[at].id);
                homes.extend(more.into_iter().flatten().map(|h| h.0.clone()));
            }
            gone.push(home);
        }
        if gone.is_empty() || inside {
            let after = self.landed(after, back)?;
            return self.tree_step(before, after);
        }
        // Its folder is in the Trash too: one is made again for it.
        let mut wrapped = back;
        for home in gone {
            self.book.ids += 1;
            wrapped.iter_mut().for_each(|r| r.depth += 1);
            let id = self.book.ids;
            // What else was in it comes back to the new one.
            let homes = self.book.homes.values_mut().flatten();
            let same = homes.filter(|h| h.0.id == home.id);
            same.for_each(|h| h.0.id = id);
            wrapped.insert(
                0,
                Row {
                    id,
                    depth: 0,
                    ..home
                },
            );
        }
        let after = self.landed(after, wrapped)?;
        self.settle_tree(after)?;
        self.book.undo.push(Change::Made);
        self.book.redo.clear();
        self.replaced = None;
        Ok(())
    }

    fn throw(&mut self, i: usize) -> Done {
        let before = self.book.shape.clone();
        let row = before.book[i].clone();
        self.round.did(
            "moves to the Trash",
            format!("moves {} to the Trash", row.title),
        );
        self.pick(row.id)?;
        self.desk.key(KeyCode::Char('d'));
        if !matches!(self.desk.app.overlay, Overlay::Confirm { .. }) {
            return fault("nothing asks before it deletes", self.desk.screen());
        }
        self.desk.key(KeyCode::Char('y'));
        self.book.was_in(&before.book, i);
        let mut after = before.clone();
        let gone = pulled_out(&mut after.book, i);
        after.trash.extend(gone);
        self.tree_step(before, after)
    }

    fn tree_undo(&mut self, back: bool, there: bool) -> Done {
        let steps = if back {
            &mut self.book.undo
        } else {
            &mut self.book.redo
        };
        let Some(mut change) = steps.pop() else {
            return Ok(());
        };
        if matches!(change, Change::Made) {
            self.book.undo.clear();
            return Ok(());
        }
        let what = if back {
            "undoes in the outline"
        } else {
            "redoes in the outline"
        };
        self.round.did(what, what);
        if there && !self.focus(Focus::Tree) {
            return fault("Tab doesn't get to the outline", self.desk.screen());
        }
        self.desk.ctrl(if back { 'z' } else { 'y' });
        self.replaced = None;
        match &mut change {
            Change::Shape(before, after) => {
                let mut to = if back { before.clone() } else { after.clone() };
                // What was made since goes to the Trash, or stays there.
                let known: Vec<usize> = to.book.iter().chain(&to.trash).map(|r| r.id).collect();
                let now = self.book.shape.clone();
                for rows in [&now.book, &now.trash] {
                    let mut i = 0;
                    while i < rows.len() {
                        let all = whole(rows, i);
                        if known.contains(&rows[i].id) {
                            i += 1;
                            continue;
                        }
                        if rows == &now.book {
                            self.book.was_in(rows, i);
                        }
                        to.trash.extend(pulled_out(&mut rows.clone(), i));
                        i = all.end;
                    }
                }
                self.settle_tree(to)?;
            }
            Change::Made => {}
            Change::Words(scenes) => {
                for Replacement {
                    id,
                    before,
                    after,
                    written_since,
                } in scenes
                {
                    let (from, to) = if back {
                        (after, before)
                    } else {
                        (before, after)
                    };
                    // One that was written in since stays as it is, also when
                    // it says the same again. Done again, the word is replaced
                    // wherever the scene reads as it did before.
                    *written_since |= self.book.written_since(*id);
                    let scene = &mut self.book.leaves.get_mut(id).unwrap().scene;
                    if words_of(scene.raw()) == words_of(from) && !(back && *written_since) {
                        push(scene, to);
                    }
                    self.book.stands_here(*id);
                }
                let shape = self.book.shape.clone();
                self.settle_tree(shape)?;
                self.fresh(back);
            }
        }
        if back {
            self.book.redo.push(change);
        } else {
            self.book.undo.push(change);
        }
        Ok(())
    }

    fn fresh(&mut self, taken_back: bool) {
        self.taken_back = taken_back;
        let raw = |(id, leaf): (&usize, &Leaf)| (*id, leaf.scene.raw().to_string());
        self.replaced = Some(self.book.leaves.iter().map(raw).collect());
    }

    /// Keys that change the page on the way to what's meant: every state can be
    /// undone to, and only the last one is looked at.
    fn on_the_way(&mut self, id: usize) {
        let raw = self.desk.app.editor.text();
        if let Some(leaf) = self.book.leaves.get_mut(&id)
            && raw != leaf.scene.raw()
        {
            let page = seen(&self.desk.app.editor);
            let scene = &mut leaf.scene;
            scene.past.truncate(scene.at + 1);
            scene.past.push((raw, page.clone()));
            scene.at += 1;
            scene.now = page;
        }
    }

    fn version(&mut self, dice: &mut Dice) -> Done {
        let Some(id) = self.at_the_page(dice)? else {
            return Ok(());
        };
        self.desk.run(Action::History);
        // It's saved first, so what's there now is kept too.
        let leaf = self.book.leaves.get_mut(&id).unwrap();
        leaf.ever.insert(leaf.scene.raw().to_string());
        let Overlay::History { versions, .. } = &self.desk.app.overlay else {
            return Ok(());
        };
        let which = dice.below(versions.len());
        let Some(HistoryItem::Version { text, .. }) = versions.get(which) else {
            return fault("no version there", self.desk.screen());
        };
        let (front, body) = project::split_frontmatter(text);
        if !leaf.ever.iter().any(|e| words_of(e) == words_of(&body)) {
            return fault(
                "a version that never was",
                format!("{body}\nIt was:\n{:#?}", leaf.ever),
            );
        }
        let title = front.as_deref().unwrap_or_default().lines();
        let title = title.filter_map(|l| l.strip_prefix("title:")).next();
        let title = title
            .unwrap_or_default()
            .trim()
            .trim_matches('"')
            .to_string();
        if title != self.title(id) {
            // It would get its old name back as well.
            self.desk.key(KeyCode::Esc);
            return Ok(());
        }
        let said = format!("brings back version {which} of {}", self.title(id));
        self.round.did("restores an older version", said);
        for _ in 0..which {
            self.desk.key(KeyCode::Down);
        }
        self.desk.key(KeyCode::Enter);
        let raw = self.desk.app.editor.text();
        if words_of(&raw) != words_of(&body) {
            return fault(
                "the version that came back is another one",
                format!("It should be:\n{body}\nIt is:\n{raw}"),
            );
        }
        let page = seen(&self.desk.app.editor);
        self.book.leaves.get_mut(&id).unwrap().scene.took(page, raw)
    }

    fn source(&mut self, dice: &mut Dice) -> Done {
        let Some(id) = self.at_the_page(dice)? else {
            return Ok(());
        };
        let was = self.book.leaves[&id].scene.now.clone();
        self.desk.run(Action::Source);
        if self.desk.app.overlay != Overlay::Source {
            return fault("the source doesn't open", self.desk.screen());
        }
        let text = |p: &writer::model::Para| p.block == Block::Text && !p.letters.is_empty();
        let what = dice.below(3);
        let words = self.words.next(dice).replace(['.', ','], "");
        let words = words.trim().to_string();
        let ctrl = |code| KeyEvent::new(code, KeyModifiers::CONTROL);
        let mut want = was.clone();
        match what {
            1 => {
                let said = format!("writes the paragraph {words:?} at the end of the source");
                self.round.did("writes in Source", said);
                self.desk.press(ctrl(KeyCode::End));
                for _ in 0..2 {
                    self.desk.key(KeyCode::Enter);
                    self.on_the_way(id);
                }
                for c in words.chars() {
                    self.desk.key(KeyCode::Char(c));
                    self.on_the_way(id);
                }
                want.push(writer::model::Para::plain(&words));
            }
            2 if text(&was[0])
                && was[0].letters[0].c.is_alphanumeric()
                && was[0].side == Side::Left =>
            {
                let words = format!("{words} ");
                self.round.did(
                    "writes in Source",
                    format!("writes {words:?} at the start of the source"),
                );
                self.desk.press(ctrl(KeyCode::Home));
                for c in words.chars() {
                    self.desk.key(KeyCode::Char(c));
                    self.on_the_way(id);
                }
                let new = writer::model::Para::plain(&words).letters;
                want[0].letters.splice(0..0, new);
            }
            _ => self.round.did("opens Source", "opens Source and closes it"),
        }
        self.desk.key(KeyCode::Esc);
        self.on_the_way(id);
        let now = &self.book.leaves[&id].scene.now;
        let rows = |t: &Text| -> Vec<String> {
            let said = t.iter().filter(|p| !p.letters.is_empty());
            said.map(|p| p.say()).collect()
        };
        if rows(now) != rows(&want) {
            return fault(
                "the page isn't what the source says",
                format!(
                    "It should be:\n{}It is:\n{}Before:\n{}The text:\n{}\n",
                    say(&want),
                    say(now),
                    say(&was),
                    self.desk.app.editor.text()
                ),
            );
        }
        Ok(())
    }

    fn footnote(&mut self, dice: &mut Dice) -> Done {
        let Some(id) = self.at_the_page(dice)? else {
            return Ok(());
        };
        let Some((y, k)) = self.page(id, |page| page.stand_somewhere(dice))? else {
            return Ok(());
        };
        let was = self.book.leaves[&id].scene.now.clone();
        // With a footnote in it, a scene break is one no more.
        if writer::model::is_break(&was[y]) {
            return Ok(());
        }
        self.desk.run(Action::InsertFootnote);
        let said = &self.desk.app.msg;
        if said.starts_with("Footnote not inserted") {
            // There's no place for one in a note or a link, and with a colon
            // behind it, it would say what the footnote is.
            let defines = k == 0 && was[y].letters.first().is_some_and(|l| l.c == ':');
            let beside = [k.checked_sub(1), Some(k)].into_iter().flatten();
            let mut beside = beside.filter_map(|k| was[y].letters.get(k));
            use grimoire_core::clean::Kind;
            if said.contains("inside markup")
                && (defines || beside.any(|l| matches!(l.kind, Kind::Note | Kind::Link)))
            {
                return Ok(());
            }
            let text = self.desk.app.editor.text();
            return fault(
                "a footnote is refused",
                format!(
                    "{said}\nline {y}, after {k} letters:\n{}{text}\n",
                    say(&was)
                ),
            );
        }
        let words = self.words.next(dice).trim().to_string();
        let said = format!("adds a footnote at line {y}, after {k} letters: {words:?}");
        self.round.did("adds a footnote", said);
        self.on_the_way(id);
        self.desk.typed(&words);
        let e = &self.desk.app.editor;
        let (page, raw) = (seen(e), e.text());
        let mut want = was.clone();
        let sign = page[y].letters.get(k).cloned();
        let sign = sign.filter(|l| l.kind == grimoire_core::clean::Kind::Footnote);
        want[y].letters.splice(k..k, sign);
        let shown = |t: &Text| -> Vec<String> { t.iter().map(|p| p.say()).collect() };
        let (mut want, now) = (shown(&want), shown(&page));
        while want.last().is_some_and(|l| l.is_empty()) {
            want.pop();
        }
        let end = now.last().is_some_and(|l| l.ends_with(&words));
        let there = want[y] != was[y].say();
        if !there || now.len() <= want.len() || now[..want.len()] != want || !end {
            return fault(
                "a footnote changed something else",
                format!("Before:\n{}After:\n{}{raw}\n", say(&was), say(&page)),
            );
        }
        self.on_the_way(id);
        Ok(())
    }

    fn comment(&mut self, dice: &mut Dice) -> Done {
        let Some(id) = self.at_the_page(dice)? else {
            return Ok(());
        };
        let Some((y, k)) = self.page(id, |page| page.stand_somewhere(dice))? else {
            return Ok(());
        };
        let was = self.book.leaves[&id].scene.now.clone();
        // There are no comments in a piece of Typst.
        let fences = was[..=y].iter().filter(|p| p.words().starts_with("```"));
        if fences.count() % 2 == 1 {
            return Ok(());
        }
        let words = format!(
            "{} {}",
            self.words.next(dice).trim(),
            self.words.next(dice).trim()
        );
        let editor = &self.desk.app.editor;
        // The first half of one above, as an undo can leave it, ends where
        // this one begins.
        let half = |l: &String| l.matches("%%").count() % 2 == 1;
        let above = editor.lines[..editor.cy].iter().filter(|l| half(l)).count();
        let odd = editor.lines[editor.cy].contains('%') || above % 2 == 1;
        let said = format!("types the comment {words:?} at line {y}, after {k} letters");
        self.round.did("types a comment", said);
        for c in format!("%%{words}%%").chars() {
            self.desk.key(KeyCode::Char(c));
            self.on_the_way(id);
        }
        let now = self.book.leaves[&id].scene.now.clone();
        let mut want = was.clone();
        let new = writer::model::Para::plain(&words).letters;
        want[y].letters.splice(k..k, new);
        let plain = |t: &Text| -> Vec<String> {
            t.iter()
                .map(|p| p.words().replace(['%', '*', '\\'], ""))
                .collect()
        };
        let hidden = now[y]
            .letters
            .iter()
            .filter(|l| l.kind == grimoire_core::clean::Kind::Note);
        let raw = self.desk.app.editor.lines[self.desk.app.editor.cy].clone();
        let open = raw.matches("%%").count() % 2 == 1;
        if !odd && (open || hidden.count() < words.chars().count()) {
            return fault("a comment isn't one", say(&now));
        }
        if plain(&now) != plain(&want) {
            return fault(
                "a comment changed something else",
                format!("Before:\n{}After:\n{}", say(&was), say(&now)),
            );
        }
        Ok(())
    }

    /// A word becomes another one in the whole project.
    fn replace(&mut self, dice: &mut Dice) -> Done {
        let old = format!("w{}", 1 + dice.below(self.words.0.max(1)));
        // Where one comment ends and the next begins isn't seen on the page.
        let mut leaves = self.book.leaves.values().map(|leaf| leaf.scene.raw());
        if leaves.any(|raw| raw.contains(&old) && raw.lines().any(|l| l.matches("%%").count() > 2))
        {
            return Ok(());
        }
        // Of "n’w6" the app takes "w6" for a word, as "homme" in "l’homme", and
        // of "w6’t2" too, as "Don" in "Don’s".
        let mut pages = self.book.leaves.values().flat_map(|leaf| &leaf.scene.now);
        if pages.any(|p| {
            let words = p.words();
            ['\'', '’'].iter().any(|a| {
                words.contains(&format!("{a}{old}")) || words.contains(&format!("{old}{a}"))
            })
        }) {
            return Ok(());
        }
        self.words.0 += 1;
        let new = format!("w{}", self.words.0);
        let mut scenes = Vec::new();
        let mut pages = Vec::new();
        for row in self.book.shape.book.iter().filter(|r| r.scene) {
            let leaf = &self.book.leaves[&row.id];
            let mut now = leaf.scene.now.clone();
            let mut found = false;
            for p in &mut now {
                if places(p, &old).is_empty() {
                    continue;
                }
                found = true;
                while let Some(&(a, b)) = places(p, &old).first() {
                    let like = p.letters[a].clone();
                    let word = new
                        .chars()
                        .map(|c| writer::model::Letter { c, ..like.clone() });
                    p.letters.splice(a..b, word);
                }
            }
            if found {
                pages.push((row.id, now));
            }
        }
        let said = format!("replaces {old} with {new} in the whole project");
        self.round.did("replaces a word everywhere", said);
        self.desk.run(Action::FindInBook);
        // It can begin with the last thing looked for.
        self.desk.ctrl('a');
        if let Overlay::FindBook { query, .. } = &self.desk.app.overlay {
            for _ in 0..query.chars().count() {
                self.desk.key(KeyCode::Backspace);
            }
        }
        self.desk.typed(&old);
        self.desk.key(KeyCode::Tab);
        self.desk.typed(&new);
        self.desk.ctrl('r');
        self.desk.key(KeyCode::Char('y'));
        self.desk.key(KeyCode::Esc);
        if self.desk.app.overlay != Overlay::None {
            self.desk.key(KeyCode::Esc);
        }
        if pages.is_empty() {
            return Ok(());
        }
        self.desk.app.flush();
        for (id, now) in pages {
            let path = &self.book.paths[&id];
            let nodes = &self.desk.app.project.nodes;
            let body = nodes
                .iter()
                .find(|n| n.path == *path)
                .map(|n| n.body.clone());
            let raw = body.unwrap_or_default();
            self.book.written_since(id);
            let scene = &mut self.book.leaves.get_mut(&id).unwrap().scene;
            let before = scene.raw().to_string();
            let page = writer::model::read_afresh(&raw);
            let rows = |t: &Text| -> Vec<String> {
                let all: Vec<_> = t.iter().map(|p| p.say()).collect();
                let last = all.iter().rposition(|p| !p.is_empty()).map_or(0, |i| i + 1);
                all.into_iter()
                    .take(last)
                    .skip_while(|p| p.is_empty())
                    .collect()
            };
            if rows(&page) != rows(&now) {
                return fault(
                    "replacing a word changed something else",
                    format!("It should be:\n{}It is:\n{}", say(&now), say(&page)),
                );
            }
            // A file has no empty line at its top, so the scene as it was read
            // from it, before the word was replaced, is a state of its own.
            let read = raw.replace(&new, &old);
            let ends = |t: &str| t.trim_end_matches('\n').to_string();
            if ends(&read) != ends(&before) && ends(&read) == ends(before.trim_start_matches('\n'))
            {
                push(scene, &read);
            }
            push(scene, &raw);
            self.book.stands_here(id);
            scenes.push(Replacement {
                id,
                before,
                after: raw,
                written_since: false,
            });
        }
        self.book.undo.push(Change::Words(scenes));
        self.book.redo.clear();
        self.fresh(false);
        Ok(())
    }

    /// The project that was put away comes in this one's place.
    fn switch(&mut self) -> Done {
        self.round.did(
            "switches to another project",
            "switches to the other project",
        );
        let root = self.other.root.clone();
        self.desk.run(Action::OpenBookAt(root.clone()));
        let here = fs::canonicalize(&self.desk.app.project.root).unwrap();
        if here != fs::canonicalize(&root).unwrap() {
            return fault("the other project doesn't open", self.desk.app.msg.clone());
        }
        std::mem::swap(&mut self.book, &mut self.other);
        for book in [&mut self.book, &mut self.other] {
            book.begin_again();
        }
        self.replaced = None;
        self.clip.clear();
        let there = Project::load(&self.other.root).unwrap();
        self.other.stands(
            &self.other.shape,
            &there,
            "in the project that was put away",
        )?;
        // The app's paths are the long ones.
        self.book.root = here;
        self.start_book();
        Ok(())
    }

    /// A note in Brain's Today, and back to the page.
    fn note(&mut self, dice: &mut Dice) -> Done {
        let words = format!("n{} {}", self.notes.len(), self.words.next(dice).trim());
        self.round.did(
            "writes a note in Brain",
            format!("writes the note {words:?} in Brain"),
        );
        let to = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::SUPER);
        self.desk.press(to('3'));
        self.desk.key(KeyCode::Char('n'));
        self.desk.typed(&words);
        self.desk.ctrl('s');
        self.notes.push(words);
        self.desk.press(to('1'));
        Ok(())
    }

    /// Every note is in Brain, once, whatever project is open.
    fn brain(&mut self) -> Done {
        if self.notes.is_empty() {
            return Ok(());
        }
        let home = self.desk.root.join(".grimoire/desk-fixture");
        let library = grimoire_brain::bounded_store::PagedBrain::open_library(
            &home.join("library"),
            &home.join("cache"),
        );
        let brain = library.unwrap().project().unwrap();
        let mut found = Vec::new();
        let mut left = brain.children(None);
        while let Some(note) = left.pop() {
            found.extend(brain.body(note));
            left.extend(brain.children(Some(note)));
        }
        for note in &self.notes {
            let n = found.iter().filter(|f| f.trim() == note.trim()).count();
            if n != 1 {
                return fault(
                    "a note isn't once in Brain",
                    format!("{note:?} is there {n} times:\n{found:#?}"),
                );
            }
        }
        Ok(())
    }

    /// The project file takes in what's written, as when WrOS runs.
    fn start_book(&mut self) {
        if self.with_book {
            let root = &self.desk.app.project.root;
            self.desk.app.book_file = crate::book_file::BookFile::start(root);
        }
    }

    /// The app is closed: every word of every scene is in the project file.
    fn in_the_book(&mut self) -> Done {
        let Some(book) = self.desk.app.book_file.take() else {
            if self.with_book {
                return fault("nobody keeps the project file", "");
            }
            return Ok(());
        };
        if !book.finish(crate::book_file::WAIT) {
            return fault("the project file doesn't close", "");
        }
        // One that was put away a moment ago may still be finishing there.
        let mut tries = 0;
        let store = loop {
            match grimoire_book::store::Store::open(&self.book.root) {
                Ok(store) => break store,
                Err(e) if e.is::<grimoire_book::store::Busy>() && tries < 600 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(e) => return fault("the project file doesn't open", format!("{e:#}")),
            }
        };
        let book = store.book.working();
        let mut there = book.prose();
        there.retain(|at, _| !book.pages.contains_key(at));
        for row in self.book.shape.book.iter().filter(|r| r.scene) {
            let raw = self.book.leaves[&row.id].scene.raw();
            let at = self.book.paths[&row.id]
                .strip_prefix(&self.book.root)
                .unwrap();
            let at = at.to_str().unwrap();
            let Some(page) = there.remove(at) else {
                return fault("a scene isn't in the project file", at);
            };
            let text = grimoire_core::typst_text::to_working(&page.typst);
            if !text.split_whitespace().eq(raw.split_whitespace()) {
                return fault(
                    "a scene is different in the project file",
                    format!("{at}:\n{raw}\nthere:\n{text}"),
                );
            }
        }
        if let Some(at) = there.keys().next() {
            return fault("a scene too many is in the project file", at.clone());
        }
        Ok(())
    }

    fn reopen(&mut self) -> Done {
        if !self.desk.app.try_quit() {
            return fault("it can't be closed", self.desk.app.msg.clone());
        }
        self.in_the_book()?;
        let first = std::mem::take(&mut self.desk.root);
        self.desk = Desk::open(self.book.root.clone(), WIDE, HIGH);
        isolate_desk_storage(&mut self.desk.app, &first);
        self.desk.root = first;
        self.start_book();
        self.book.begin_again();
        self.replaced = None;
        // No clipboard of a computer holds it for the tests.
        self.clip.clear();
        Ok(())
    }
}

impl Book {
    /// It's opened, and there's nothing to undo yet.
    fn begin_again(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.stood.clear();
        for leaf in self.leaves.values_mut() {
            let raw = leaf.scene.raw().to_string();
            leaf.scene = Scene::new(&raw);
            leaf.ever.insert(raw);
        }
    }
}

const WIDE: u16 = 100;
const HIGH: u16 = 40;

/// The model of a new project, taken from what's there.
fn first_look(root: &Path) -> Book {
    let p = Project::load(root).unwrap();
    let mut book = Book {
        root: root.to_path_buf(),
        shape: Shape::default(),
        leaves: BTreeMap::new(),
        paths: BTreeMap::new(),
        undo: Vec::new(),
        redo: Vec::new(),
        homes: BTreeMap::new(),
        ids: 0,
        stood: BTreeMap::new(),
    };
    for there in real(&p, Area::Manuscript) {
        book.ids += 1;
        let id = book.ids;
        if there.scene {
            let scene = Scene::new(&there.body);
            let ever = HashSet::from([there.body]);
            book.leaves.insert(id, Leaf { scene, ever });
        }
        book.paths.insert(id, there.path);
        book.shape.book.push(Row {
            id,
            depth: there.depth,
            scene: there.scene,
            title: there.title,
        });
    }
    book
}

/// Two parts, three chapters and five scenes with nothing in them.
fn small_book(tag: &str) -> PathBuf {
    let root = book(tag, true);
    let sorted = |dir: &Path| {
        let mut all: Vec<PathBuf> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        all.sort();
        all
    };
    let mut scenes = [2, 1, 2].into_iter();
    for (part, chapters) in sorted(&root.join("manuscript")).iter().zip([2, 1, 0]) {
        for (i, chapter) in sorted(part).iter().enumerate() {
            let keep = if i < chapters {
                scenes.next().unwrap_or(0)
            } else {
                0
            };
            sorted(chapter)
                .iter()
                .skip(keep)
                .for_each(|s| fs::remove_file(s).unwrap());
            if keep == 0 {
                fs::remove_dir(chapter).unwrap();
            }
        }
        if chapters == 0 {
            fs::remove_dir(part).unwrap();
        }
    }
    root
}

fn play(thread: usize, steps: &[(Step, u64)], round: &mut Round) {
    let root = small_book(&format!("player-{thread}"));
    let other = small_book(&format!("player-{thread}-other"));
    let careful = steps.first().is_some_and(|s| s.1 % 2 == 0);
    let with_book = steps.first().is_some_and(|s| s.1 % 5 == 0);
    if with_book {
        crate::book_file::give(&root).unwrap();
        crate::book_file::give(&other).unwrap();
    }
    let mut player = Player {
        book: first_look(&root),
        desk: Desk::open(root, WIDE, HIGH),
        clip: Vec::new(),
        words: Words::default(),
        round,
        careful,
        with_book,
        other: first_look(&other),
        replaced: None,
        taken_back: false,
        notes: Vec::new(),
    };
    player.start_book();
    let mut done = Ok(());
    for &(step, seed) in steps {
        done = done.and_then(|()| player.act(step, &mut Dice(seed)));
    }
    let done = done
        .and_then(|()| player.save())
        .and_then(|()| player.reopen())
        .and_then(|()| player.look(&mut Dice(1)))
        .and_then(|()| player.in_the_book())
        .and_then(|()| player.brain());
    if let Err(fault) = done {
        if fault.kind == UNSURE {
            player.round.did("ends early at half a comment", "");
        } else {
            player.round.fault = Some(fault);
        }
    }
    let _ = fs::remove_dir_all(&player.book.root);
    let _ = fs::remove_dir_all(&player.other.root);
}

#[test]
fn a_project_keeps_every_word_whatever_a_writer_does() {
    hunt("the whole desk", 12, 4, script, play);
}

#[test]
fn r13_each_replacement_checks_for_edits_since_its_own_step() {
    if !shelf_home("player::r13_each_replacement_checks_for_edits_since_its_own_step") {
        return;
    }
    let root = small_book("replace-again");
    let mut book = first_look(&root);
    fs::remove_dir_all(root).unwrap();
    let id = *book.leaves.keys().next().unwrap();
    let put = |book: &mut Book, raw| push(&mut book.leaves.get_mut(&id).unwrap().scene, raw);

    put(&mut book, "blue");
    book.stands_here(id);
    book.undo.push(Change::Words(vec![Replacement {
        id,
        before: "green".into(),
        after: "blue".into(),
        written_since: false,
    }]));
    put(&mut book, "blue sky");
    assert!(book.written_since(id));

    put(&mut book, "grey sky");
    book.stands_here(id);
    assert!(!book.written_since(id), "Undo must take back grey");
    assert!(matches!(&book.undo[0], Change::Words(s) if s[0].written_since));
    put(&mut book, "grey sky today");
    put(&mut book, "grey sky");
    assert!(book.written_since(id), "the same words can be typed again");
}
