//! What a writer does on the page, key by key, and what has to be true after
//! each of them.

use super::hunt::{Dice, Round};
use super::model::{
    Edit, Fault, Para, Place, Text, Touch, agree, fault, half, is_hashes, read_afresh, say, seen,
    signs_alone, starless,
};
use grimoire_core::clean::{Block, Kind, Side};
use grimoire_core::editor::Editor;
use grimoire_core::letters;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Press {
    Char(char),
    Enter,
    ShiftEnter,
    Backspace,
    Delete,
    WordBack,
    WordOn,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
    Italic,
    Bold,
    SelectAll,
    Right,
    ShiftRight,
    Top,
    ParagraphDown,
    ShiftParagraphDown,
    Format(Option<Side>, Option<Block>),
}

/// Go round what's known to be wrong, to find what isn't known yet. With
/// `WROS_PLAY_STRAIGHT=1` the writer walks into it.
pub fn detour() -> bool {
    static SAID: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SAID.get_or_init(|| std::env::var_os("WROS_PLAY_STRAIGHT").is_none())
}

/// Whoever types: a page alone, or the whole desk.
pub trait Hands {
    fn editor(&self) -> &Editor;
    fn editor_mut(&mut self) -> &mut Editor;
    fn press(&mut self, key: Press);
    /// The terminal's own paste.
    fn paste_outside(&mut self, text: &str);
    fn clip(&self) -> String;
}

/// One scene, and every state it has been in since its undo began.
#[derive(Clone, Debug)]
pub struct Scene {
    pub now: Text,
    pub past: Vec<(String, Text)>,
    pub at: usize,
}

impl Scene {
    pub fn new(raw: &str) -> Scene {
        let now = read_afresh(raw);
        Scene {
            past: vec![(raw.to_string(), now.clone())],
            now,
            at: 0,
        }
    }

    pub fn raw(&self) -> &str {
        &self.past[self.at].0
    }

    /// After one press: the page agrees with the model, and a page that's
    /// opened afresh says the same.
    pub fn settle(&mut self, e: &Editor, want: Edit) -> Result<(), Fault> {
        let page = seen(e);
        let raw = e.text();
        agree(&page, &want.text, &want.touch, &self.now)
            .map_err(|f| with(f, &format!("The text:\n{raw}\n")))?;
        self.took(page, raw)
    }

    /// The page is as the model wants it.
    pub fn took(&mut self, page: Text, raw: String) -> Result<(), Fault> {
        let again = read_afresh(&raw);
        if again != page {
            return fault(
                "opened again it's another page",
                format!(
                    "On the page:\n{}Opened again:\n{}The text:\n{raw}\n",
                    say(&page),
                    say(&again)
                ),
            );
        }
        self.now = page.clone();
        if raw != self.past[self.at].0 {
            self.past.truncate(self.at + 1);
            self.past.push((raw, page));
            self.at += 1;
        }
        Ok(())
    }
}

fn with(f: Fault, more: &str) -> Fault {
    Fault {
        detail: format!("{}\n{more}", f.detail),
        ..f
    }
}

/// Words nobody wrote before.
#[derive(Clone, Default)]
pub struct Words(pub usize);

impl Words {
    pub fn next(&mut self, dice: &mut Dice) -> String {
        self.0 += 1;
        let n = self.0;
        match dice.below(16) {
            0 => format!("é{n}à"),
            1 => format!("e\u{301}{n}o\u{308}"),
            2 => format!("👩\u{200d}🚀{n}"),
            3 => format!("{n}🇫🇷"),
            4 | 5 => {
                let sign = |n: usize| char::from_u32(0x4e00 + n as u32).unwrap_or('中');
                format!("{}{}{}", sign(n / 100), sign(200 + n % 100), sign(400))
            }
            6 => format!("don’t{n}"),
            7 => format!("“w{n}”"),
            8 => format!("w{n}, "),
            9 => format!("{n}"),
            10 => format!("{n}."),
            11 => format!("❤\u{fe0f}{n}"),
            _ => format!("w{n}"),
        }
    }
}

/// A line as it comes from another program.
fn foreign(dice: &mut Dice, words: &mut Words) -> String {
    let mut said: Vec<String> = Vec::new();
    match dice.below(12) {
        0 | 1 => said.push("1.".into()),
        2 | 3 => said.push(format!("{}.", 2 + dice.below(4))),
        4 => said.push("24.".into()),
        5 => said.push("#".repeat(1 + dice.below(3))),
        6 => said.push(">".into()),
        7 => said.push("•".into()),
        8 => said.push("-".into()),
        9 => return ["", "***", "", "* * *", "#"][dice.below(5)].into(),
        _ => {}
    }
    for _ in 0..=dice.below(3) {
        said.push(words.next(dice).trim().to_string());
    }
    said.join(" ")
}

#[derive(Clone, Copy, Debug)]
pub enum Act {
    Type,
    Sign,
    Enter,
    LineBreak,
    Rub,
    RubWord,
    Over,
    Copy,
    Cut,
    Paste,
    Outside,
    Format,
    Look,
    Undo,
    Redo,
    UndoAll,
}

pub const ACTS: [(Act, usize); 16] = [
    (Act::Type, 22),
    (Act::Sign, 9),
    (Act::Enter, 12),
    (Act::LineBreak, 3),
    (Act::Rub, 9),
    (Act::RubWord, 3),
    (Act::Over, 4),
    (Act::Copy, 4),
    (Act::Cut, 5),
    (Act::Paste, 9),
    (Act::Outside, 5),
    (Act::Format, 10),
    (Act::Look, 6),
    (Act::Undo, 7),
    (Act::Redo, 4),
    (Act::UndoAll, 1),
];

pub fn any(dice: &mut Dice) -> Act {
    let all: usize = ACTS.iter().map(|a| a.1).sum();
    let mut n = dice.below(all);
    for (act, often) in ACTS {
        if n < often {
            return act;
        }
        n -= often;
    }
    Act::Type
}

fn slot(e: &Editor, y: usize, x: usize) -> usize {
    e.face(y).slot(x)
}

pub struct Page<'a, H: Hands> {
    pub hands: &'a mut H,
    pub scene: &'a mut Scene,
    /// What was cut or copied last, as lines.
    pub clip: &'a mut Text,
    pub words: &'a mut Words,
    pub round: &'a mut Round,
}

type Done = Result<(), Fault>;

impl<H: Hands> Page<'_, H> {
    /// Somewhere between two letters.
    fn somewhere(&self, dice: &mut Dice) -> Option<Place> {
        let text = &self.scene.now;
        let y = (0..9)
            .map(|_| dice.below(text.len()))
            .find(|&y| !(detour() && is_hashes(&text[y].words())))?;
        let chars: Vec<char> = text[y].letters.iter().map(|l| l.c).collect();
        let k = match dice.below(10) {
            0..=3 => chars.len(),
            4..=6 => 0,
            _ => letters::start_of(&chars, dice.below(chars.len() + 1)),
        };
        Some((y, k))
    }

    fn here(&self) -> Place {
        let e = self.hands.editor();
        (e.cy, slot(e, e.cy, e.cx))
    }

    /// What's selected goes first, and that can be a step of its own to undo.
    fn half_way(&mut self, want: Edit) -> Result<Edit, Fault> {
        let mut trial = self.hands.editor().clone();
        trial.delete_selection();
        self.scene.settle(&trial, want)?;
        Ok(self.edit((trial.cy, slot(&trial, trial.cy, trial.cx))))
    }

    /// Go there, by the keys or with a click.
    fn go(&mut self, to: Place, dice: &mut Dice) -> Done {
        if dice.often(25) {
            self.hands.press(Press::Top);
            for _ in 0..to.0 {
                self.hands.press(Press::ParagraphDown);
            }
            for _ in 0..to.1 * 3 {
                if self.here().1 >= to.1 {
                    break;
                }
                self.hands.press(Press::Right);
            }
            if self.here() != to {
                let said = format!(
                    "to {to:?}, and it's at {:?}\n{}",
                    self.here(),
                    say(&self.scene.now)
                );
                return fault("the keys don't get there", said);
            }
        } else {
            let e = self.hands.editor_mut();
            let x = e.face(to.0).place(to.1);
            e.place(to.0, x);
        }
        Ok(())
    }

    /// Select from one place to another, never nothing.
    fn choose(&mut self, dice: &mut Dice) -> Result<Option<(Place, Place)>, Fault> {
        let (Some(a), Some(b)) = (self.somewhere(dice), self.somewhere(dice)) else {
            return Ok(None);
        };
        let near = dice.often(60);
        let b = if near { (a.0, b.1) } else { b };
        let len = self.scene.now[b.0].letters.len();
        let chars: Vec<char> = self.scene.now[b.0].letters.iter().map(|l| l.c).collect();
        let b = (b.0, letters::start_of(&chars, b.1.min(len)));
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        if a == b {
            return Ok(None);
        }
        let last = self.scene.now.len() - 1;
        let end = (last, self.scene.now[last].letters.len());
        let all = a == (0, 0) && b.0 == last && dice.often(50);
        let b = if all { end } else { b };
        self.select(a, b, dice)
    }

    /// Select that, unless it's on the way to something known.
    fn select(
        &mut self,
        a: Place,
        b: Place,
        dice: &mut Dice,
    ) -> Result<Option<(Place, Place)>, Fault> {
        let last = self.scene.now.len() - 1;
        let end = (last, self.scene.now[last].letters.len());
        let all = a == (0, 0) && b == end;
        // A heading that loses its words shows its signs, and what's typed next
        // stands before them (`a_heading_can_be_written_again`).
        let heading = |y: usize| matches!(self.scene.now[y].block, Block::Heading(_));
        let mut after = self.edit(a);
        after.cut(a, b);
        let rest = &self.scene.now[b.0].letters[b.1..];
        let blank = rest.iter().all(|l| l.c.is_whitespace());
        let left_over = b.0 > a.0 && blank && heading(b.0);
        let before = &self.scene.now[a.0].letters[..a.1];
        let hanging = !before.is_empty() && before.iter().all(|l| l.c.is_whitespace());
        let left_over = left_over || b.0 > a.0 && hanging && heading(a.0);
        let (first, last) = (&self.scene.now[a.0].letters, &self.scene.now[b.0].letters);
        let middle = &first[a.1..if a.0 == b.0 { b.1 } else { first.len() }];
        let pieces = [
            &first[..a.1],
            &last[..b.1],
            &last[b.1..],
            &first[a.1..],
            middle,
        ];
        let signs = pieces.into_iter().any(signs_alone);
        // `a_cut_that_ends_inside_a_number_keeps_the_rest_of_it`.
        let left_over = left_over
            || b.0 > a.0 && {
                let rest: String = rest.iter().map(|l| l.c).collect();
                rest.starts_with("1. ")
            };
        if detour() && (after.hollow() || left_over || signs) {
            return Ok(None);
        }
        if all {
            self.hands.press(Press::SelectAll);
            return Ok(Some((a, b)));
        }
        if dice.often(25) {
            self.go(a, dice)?;
            for _ in a.0..b.0 {
                self.hands.press(Press::ShiftParagraphDown);
            }
            for _ in 0..b.1 * 3 {
                if self.here().1 >= b.1 {
                    break;
                }
                self.hands.press(Press::ShiftRight);
            }
            if self.here() != b {
                return fault("the keys don't select that far", format!("{a:?} to {b:?}"));
            }
        } else {
            let e = self.hands.editor_mut();
            let at = |e: &Editor, p: Place| (p.0, e.face(p.0).place(p.1));
            let (from, to) = (at(e, a), at(e, b));
            if dice.often(50) {
                e.select(from, to);
            } else {
                e.select(to, from);
            }
        }
        Ok(Some((a, b)))
    }

    fn edit(&self, at: Place) -> Edit {
        Edit::new(&self.scene.now, at)
    }

    fn settle(&mut self, want: Edit) -> Done {
        self.scene.settle(self.hands.editor(), want)
    }

    fn at(&self, p: Place) -> String {
        format!("line {}, after {} letters", p.0, p.1)
    }

    fn type_words(&mut self, words: &str) -> Done {
        for c in words.chars() {
            let e = self.hands.editor();
            if e.cx < e.face(e.cy).front {
                // A digit typed before `. ` made an item, and the cursor is
                // inside its sign.
                return Ok(());
            }
            let mut want = self.edit(self.here());
            want.insert(&c.to_string());
            self.hands.press(Press::Char(c));
            self.settle(want)?;
        }
        Ok(())
    }

    pub fn act(&mut self, act: Act, dice: &mut Dice) -> Done {
        let name = format!("{act:?}");
        self.one(act, dice).map_err(|f| Fault {
            kind: format!("{} · {name}", f.kind),
            ..f
        })
    }

    fn one(&mut self, act: Act, dice: &mut Dice) -> Done {
        match act {
            Act::Type => {
                let Some(at) = self.somewhere(dice) else {
                    return Ok(());
                };
                self.go(at, dice)?;
                let words = self.words.next(dice);
                let words = match dice.below(4) {
                    0 => format!("{words} "),
                    1 => format!(" {words}"),
                    _ => words,
                };
                self.round
                    .did("types", format!("types {words:?} at {}", self.at(at)));
                self.type_words(&words)
            }
            Act::Sign => {
                let Some((y, _)) = self.somewhere(dice) else {
                    return Ok(());
                };
                self.go((y, 0), dice)?;
                let sign = match dice.below(9) {
                    0..=2 => "1. ".to_string(),
                    3..=5 => format!("{}. ", 2 + dice.below(4)),
                    6 => "24. ".into(),
                    7 => "# ".into(),
                    _ => "• ".into(),
                };
                let look = self.scene.now[y].letters.first().and_then(|l| l.look);
                let line = &self.scene.now[y];
                if line.goes_on && line.letters.iter().all(|l| l.c.is_whitespace()) {
                    return Ok(());
                }
                if sign == "• " && look.is_some_and(|look| look != [false; 2]) {
                    return Ok(());
                }
                self.round.did(
                    "types a sign at the start of a line",
                    format!("types {sign:?} at {}", self.at((y, 0))),
                );
                self.type_words(&sign)
            }
            Act::Enter | Act::LineBreak => {
                let Some(at) = self.somewhere(dice) else {
                    return Ok(());
                };
                self.go(at, dice)?;
                let mut want = self.edit(at);
                // It shows its backslash (`a_scene_break_shows_no_backslash`).
                let (one, two) = self.scene.now[at.0].letters.split_at(at.1);
                if detour() && (signs_alone(one) || signs_alone(two)) {
                    return Ok(());
                }
                let mut after = want.clone();
                if act.is_enter() {
                    after.newline();
                } else {
                    after.line_break();
                }
                if detour() && after.hollow() {
                    return Ok(());
                }
                if act.is_enter() {
                    want.newline();
                    let said = format!("presses Enter at {}", self.at(at));
                    self.round.did("presses Enter", said);
                    self.hands.press(Press::Enter);
                } else {
                    want.line_break();
                    let said = format!("presses Shift-Enter at {}", self.at(at));
                    self.round.did("presses Shift-Enter", said);
                    self.hands.press(Press::ShiftEnter);
                }
                self.settle(want)
            }
            Act::Rub => {
                let Some(at) = self.somewhere(dice) else {
                    return Ok(());
                };
                self.go(at, dice)?;
                let back = dice.often(60);
                let times = 1 + dice.below(3);
                let (what, key) = if back {
                    ("presses Backspace", Press::Backspace)
                } else {
                    ("presses Delete", Press::Delete)
                };
                self.round
                    .did(what, format!("{what} {times} times at {}", self.at(at)));
                for _ in 0..times {
                    let mut want = self.edit(self.here());
                    let empty = |y: usize| {
                        let line = self.scene.now.get(y);
                        line.is_some_and(|p| p.letters.is_empty())
                    };
                    let (y, k) = want.caret;
                    let y = if back { y.wrapping_sub(1) } else { y };
                    let item = |y: usize| matches!(self.scene.now[y].block, Block::Number(_));
                    // Its number becomes words (`an_empty_item_stays_one`).
                    if detour() && (back && k == 0 || !back) && empty(y) && empty(y + 1) && item(y)
                    {
                        return Ok(());
                    }
                    let gone = if back {
                        want.backspace()
                    } else {
                        want.delete()
                    };
                    if detour() && want.hollow() {
                        return Ok(());
                    }
                    self.hands.press(key);
                    if !gone {
                        // It's only selected now.
                        let (y, k) = self.here();
                        let k = if back { k - 1 } else { k - 1 };
                        want = self.edit((y, k));
                        want.cut((y, k), (y, k + 1));
                        self.hands.press(key);
                    }
                    self.settle(want)?;
                }
                Ok(())
            }
            Act::RubWord => {
                let Some(at) = self.somewhere(dice) else {
                    return Ok(());
                };
                self.go(at, dice)?;
                let back = dice.often(50);
                // The signs around a comment go first, and nobody sees them.
                let line = &self.scene.now[at.0].letters;
                let beside = [
                    at.1.checked_sub(1).and_then(|k| line.get(k)),
                    line.get(at.1),
                ];
                if beside.into_iter().flatten().any(|l| l.kind == Kind::Note) {
                    return Ok(());
                }
                let to = self.word_from(at, back);
                let mut want = self.edit(at);
                let (a, b) = if back { (to, at) } else { (at, to) };
                if a != b {
                    want.cut(a, b);
                }
                if detour() && want.hollow() {
                    return Ok(());
                }
                let what = if back {
                    "deletes the word before"
                } else {
                    "deletes the word after"
                };
                self.round.did(what, format!("{what}, at {}", self.at(at)));
                self.hands
                    .press(if back { Press::WordBack } else { Press::WordOn });
                self.settle(want)
            }
            Act::Over => {
                let Some((a, b)) = self.choose(dice)? else {
                    return Ok(());
                };
                let mut want = self.edit(a);
                want.cut(a, b);
                let said = format!("from {} to {}", self.at(a), self.at(b));
                match dice.below(3) {
                    0 => {
                        self.round
                            .did("deletes what's selected", format!("deletes {said}"));
                        self.hands.press(Press::Backspace);
                        self.settle(want)
                    }
                    1 => {
                        self.round.did(
                            "presses Enter over a selection",
                            format!("presses Enter over what's selected, {said}"),
                        );
                        want = self.half_way(want)?;
                        want.newline();
                        self.hands.press(Press::Enter);
                        self.settle(want)
                    }
                    _ => {
                        let words = self.words.next(dice);
                        let first: String = words.chars().take(1).collect();
                        self.round.did(
                            "types over a selection",
                            format!("types {words:?} over what's selected, {said}"),
                        );
                        want = self.half_way(want)?;
                        want.insert(&first);
                        self.hands
                            .press(Press::Char(first.chars().next().unwrap_or('x')));
                        self.settle(want)?;
                        self.type_words(&words[first.len()..])
                    }
                }
            }
            Act::Copy | Act::Cut => {
                let Some((a, b)) = self.choose(dice)? else {
                    return Ok(());
                };
                self.take(a, b, !act.is_copy())
            }
            Act::Paste => {
                if self.clip.is_empty() {
                    return Ok(());
                }
                let Some((at, mut want)) = self.over_or_at(dice)? else {
                    return Ok(());
                };
                self.put(&at, &mut want)
            }
            Act::Outside => {
                let Some((at, mut want)) = self.over_or_at(dice)? else {
                    return Ok(());
                };
                let mut lines: Vec<String> = (0..=dice.below(5))
                    .map(|_| foreign(dice, self.words))
                    .collect();
                if dice.often(30) {
                    lines.push(String::new());
                }
                let new: Vec<_> = lines
                    .iter()
                    .map(|l| (Para::plain(l), Touch::Fresh))
                    .collect();
                want.paste(&new);
                let text = lines.join(dice.one(&["\n", "\r\n", "\u{2029}", "\r"]));
                let said = format!("pastes {text:?} from another program{at}");
                self.round.did("pastes from another program", said);
                self.hands.paste_outside(&text);
                self.settle(want)
            }
            Act::Format => {
                let chosen = if dice.often(40) {
                    self.choose(dice)?
                } else {
                    None
                };
                let (a, b, said) = match chosen {
                    // It ends before the first letter of a line, so that one
                    // isn't in it.
                    Some((a, b)) if b.0 > a.0 && b.1 == 0 => (a.0, b.0 - 1, "selected lines"),
                    Some((a, b)) => (a.0, b.0, "selected lines"),
                    None => {
                        let Some(at) = self.somewhere(dice) else {
                            return Ok(());
                        };
                        self.go(at, dice)?;
                        (at.0, at.0, "line")
                    }
                };
                let (what, side, block) = *dice.one(&[
                    ("Large heading", None, Some(Block::Heading(1))),
                    ("Heading", None, Some(Block::Heading(2))),
                    ("Small heading", None, Some(Block::Heading(3))),
                    ("Ordinary text", Some(Side::Left), Some(Block::Text)),
                    ("Quotation or poem", None, Some(Block::Quote)),
                    ("List", None, Some(Block::Bullet)),
                    ("Numbered list", None, Some(Block::Number(1))),
                    ("Numbered list", None, Some(Block::Number(1))),
                    ("In the middle", Some(Side::Centre), None),
                    ("On the right", Some(Side::Right), None),
                ]);
                // A scene break is no paragraph.
                if (a..=b).any(|y| super::model::is_break(&self.scene.now[y])) {
                    return Ok(());
                }
                let mut want = self.edit((a, 0));
                want.format(a, b, side, block);
                if detour() && want.hollow() {
                    return Ok(());
                }
                self.round
                    .did(what, format!("{what} for {said} {a} to {b}"));
                self.hands.press(Press::Format(side, block));
                self.settle(want)
            }
            Act::Look => self.look(dice),
            Act::Undo | Act::Redo => {
                let back = matches!(act, Act::Undo);
                let times = 1 + dice.below(4);
                let what = if back { "undoes" } else { "redoes" };
                self.round.did(what, format!("{what} {times} times"));
                for _ in 0..times {
                    self.step(back)?;
                }
                Ok(())
            }
            Act::UndoAll => {
                self.round
                    .did("undoes everything", "undoes everything, and redoes it");
                let was = self.hands.editor().text();
                let mut n = 0;
                loop {
                    let mut trial = self.hands.editor().clone();
                    if !trial.undo() {
                        break;
                    }
                    self.step(true)?;
                    n += 1;
                }
                let first = &self.scene.past[0].0;
                // A file read again ends with a line break of its own.
                let now = self.hands.editor().text();
                if n < 300 && now.trim_matches('\n') != first.trim_matches('\n') {
                    let said = format!(
                        "It began as:\n{first}\nIt is:\n{}\n",
                        self.hands.editor().text()
                    );
                    return fault("undoing everything doesn't give back what was there", said);
                }
                for _ in 0..n {
                    self.step(false)?;
                }
                if self.hands.editor().text() != was {
                    return fault("redoing everything doesn't give back what was there", was);
                }
                Ok(())
            }
        }
    }

    /// Cut or copy what's selected.
    fn take(&mut self, a: Place, b: Place, cuts: bool) -> Done {
        // What comes after it would get the sign of the line it stops
        // before (`what_is_copied_stops_before_the_next_heading`).
        let next = &self.scene.now[b.0];
        let signed = next.block != Block::Text || next.side != Side::Left;
        if detour() && b.0 > a.0 && b.1 == 0 && signed {
            return Ok(());
        }
        let copied = Edit::copy(&self.scene.now, a, b);
        let mut want = self.edit(a);
        if cuts {
            want.cut(a, b);
        }
        let what = if cuts { "cuts" } else { "copies" };
        self.round.did(
            what,
            format!("{what} from {} to {}", self.at(a), self.at(b)),
        );
        self.hands
            .press(if cuts { Press::Cut } else { Press::Copy });
        self.settle(want)?;
        let clip = self.hands.clip();
        let lines = read_afresh(&clip);
        let same =
            lines.len() == copied.len() && lines.iter().zip(&copied).all(|(a, b)| same_words(a, b));
        // Percent signs that a writer typed can be read as a comment or not.
        let letters = |text: &Text| -> String {
            let all = text.iter().flat_map(|p| p.letters.iter().map(|l| l.c));
            all.collect()
        };
        let percent = clip.contains('%') && letters(&lines) == letters(&copied);
        if !same && !percent {
            return fault(
                "what was copied isn't what was selected",
                format!(
                    "Selected:\n{}Copied:\n{}The text:\n{clip:?}\n",
                    say(&copied),
                    say(&lines)
                ),
            );
        }
        *self.clip = lines;
        Ok(())
    }

    /// Paste what was cut or copied last.
    fn put(&mut self, at: &str, want: &mut Edit) -> Done {
        // A heading, a quotation or an item brings its signs along as
        // words (`a_heading_that_is_pasted_alone_is_one`).
        let first = &self.clip[0];
        let signed = first.block != Block::Text || first.side != Side::Left;
        let (y, k) = want.caret;
        let there = &want.text[y];
        let free = k == 0 && there.block == Block::Text && there.side == Side::Left;
        let whole = self.clip.len() > 1 || matches!(first.block, Block::Number(_));
        let look = there.letters.first().and_then(|l| l.look);
        let free = free && look.is_none_or(|look| look == [false; 2]);
        if detour() && signed && !(free && whole && first.side == Side::Left) {
            return Ok(());
        }
        let lines: Vec<(Para, Touch)> =
            self.clip.iter().map(|p| (p.clone(), Touch::Kept)).collect();
        want.paste(&lines);
        let said = format!("pastes that{at}");
        self.round.did("pastes what was cut or copied", said);
        self.hands.press(Press::Paste);
        self.settle(want.clone())
    }

    /// The cursor goes somewhere, and stays there.
    pub fn stand_somewhere(&mut self, dice: &mut Dice) -> Result<Option<Place>, Fault> {
        let Some(at) = self.somewhere(dice) else {
            return Ok(None);
        };
        self.go(at, dice)?;
        Ok(Some(at))
    }

    /// Everything after the cursor's place is cut, for a scene of its own.
    pub fn cut_rest(&mut self, dice: &mut Dice) -> Result<bool, Fault> {
        let Some(a) = self.somewhere(dice) else {
            return Ok(false);
        };
        self.cut_from(a, dice)
    }

    pub fn cut_all(&mut self, dice: &mut Dice) -> Result<bool, Fault> {
        self.cut_from((0, 0), dice)
    }

    fn cut_from(&mut self, a: Place, dice: &mut Dice) -> Result<bool, Fault> {
        let last = self.scene.now.len() - 1;
        let end = (last, self.scene.now[last].letters.len());
        if a == end {
            return Ok(false);
        }
        let Some((a, b)) = self.select(a, end, dice)? else {
            return Ok(false);
        };
        let was = self.scene.now.clone();
        self.take(a, b, true)?;
        Ok(self.scene.now != was)
    }

    /// What was cut goes after everything that's here.
    pub fn paste_at_the_end(&mut self, dice: &mut Dice) -> Result<bool, Fault> {
        let last = self.scene.now.len() - 1;
        let end = (last, self.scene.now[last].letters.len());
        if self.clip.is_empty() {
            return Ok(false);
        }
        self.go(end, dice)?;
        let mut want = self.edit(end);
        let was = self.scene.now.clone();
        self.put(" after everything", &mut want)?;
        Ok(self.scene.now != was)
    }

    /// One Ctrl-Z or Ctrl-Y: a state that was there before, or nothing.
    pub fn step(&mut self, back: bool) -> Done {
        self.hands
            .press(if back { Press::Undo } else { Press::Redo });
        let raw = self.hands.editor().text();
        if raw == self.scene.raw() {
            return Ok(());
        }
        let past = &self.scene.past;
        let at = self.scene.at;
        let found = if back {
            (0..at).rev().find(|&i| past[i].0 == raw)
        } else {
            (at + 1..past.len()).find(|&i| past[i].0 == raw)
        };
        let Some(found) = found else {
            let kind = if back {
                "undo gives a page that never was"
            } else {
                "redo gives a page that never was"
            };
            return fault(kind, format!("{raw}\nBefore it:\n{}", self.scene.raw()));
        };
        let page = seen(self.hands.editor());
        if page != past[found].1 {
            return fault(
                "the same text is another page after undo",
                format!("Then:\n{}Now:\n{}", say(&past[found].1), say(&page)),
            );
        }
        self.scene.at = found;
        self.scene.now = page;
        Ok(())
    }

    /// Over a selection, or just somewhere.
    fn over_or_at(&mut self, dice: &mut Dice) -> Result<Option<(String, Edit)>, Fault> {
        if dice.often(20)
            && let Some((a, b)) = self.choose(dice)?
        {
            let mut want = self.edit(a);
            want.cut(a, b);
            let said = format!(
                " over what's selected, from {} to {}",
                self.at(a),
                self.at(b)
            );
            return Ok(Some((said, want)));
        }
        let Some(at) = self.somewhere(dice) else {
            return Ok(None);
        };
        self.go(at, dice)?;
        Ok(Some((format!(" at {}", self.at(at)), self.edit(at))))
    }

    fn word_from(&self, at: Place, back: bool) -> Place {
        let text = &self.scene.now;
        let p = &text[at.0];
        let chars: Vec<char> = p.letters.iter().map(|l| l.c).collect();
        let whole = |k: usize| p.letters[k].kind.whole();
        let word = |k: usize| !whole(k) && letters::in_word(&chars, k);
        let mut k = at.1;
        if back {
            if k == 0 {
                return match at.0 {
                    0 => at,
                    y => (y - 1, text[y - 1].letters.len()),
                };
            }
            while k > 0 && !word(k - 1) && !whole(k - 1) {
                k -= 1;
            }
            if k > 0 && whole(k - 1) {
                k -= 1;
            } else {
                while k > 0 && word(k - 1) {
                    k -= 1;
                }
            }
        } else {
            if k == chars.len() {
                return if at.0 + 1 < text.len() {
                    (at.0 + 1, 0)
                } else {
                    at
                };
            }
            while k < chars.len() && !word(k) && !whole(k) {
                k += 1;
            }
            if k < chars.len() && whole(k) {
                k += 1;
            } else {
                while k < chars.len() && word(k) {
                    k += 1;
                }
            }
        }
        (at.0, k)
    }

    fn look(&mut self, dice: &mut Dice) -> Done {
        let which = dice.below(2);
        let (what, key) = [("italics", Press::Italic), ("bold", Press::Bold)][which];
        if dice.often(60)
            && let Some((a, b)) = self.choose(dice)?
        {
            let mut want = self.edit(a);
            want.look(a, b, which);
            let said = format!("{what} from {} to {}", self.at(a), self.at(b));
            self.round.did(what, said);
            self.hands.press(key);
            return self.settle(want);
        }
        let Some(at) = self.somewhere(dice) else {
            return Ok(());
        };
        self.go(at, dice)?;
        let p = &self.scene.now[at.0];
        let chars: Vec<char> = p.letters.iter().map(|l| l.c).collect();
        let word = |k: usize| k < chars.len() && letters::in_word(&chars, k);
        let (before, after) = (at.1 > 0 && word(at.1 - 1), word(at.1));
        let on = self.hands.editor().look()[which];
        let mut want = self.edit(at);
        let next = !(before && after) && (on || !(before || after));
        if !next {
            let (mut a, mut b) = (at.1, at.1);
            while a > 0 && word(a - 1) {
                a -= 1;
            }
            while word(b) {
                b += 1;
            }
            want.look((at.0, a), (at.0, b), which);
        }
        self.round.did(what, format!("{what} at {}", self.at(at)));
        self.hands.press(key);
        self.settle(want)?;
        if next && dice.often(70) {
            // What's typed next looks like it.
            let words = self.words.next(dice);
            self.round.log.push(format!("types {words:?} there"));
            let (y, k) = self.here();
            self.type_words(&words)?;
            let line = &self.scene.now[y];
            let after = line.letters.get(k + words.chars().count());
            let before = k.checked_sub(1).and_then(|k| line.letters.get(k));
            let mut beside = [before, after].into_iter().flatten();
            if half(line) || beside.any(|l| !l.c.is_whitespace()) {
                return Ok(());
            }
            for l in &self.scene.now[y].letters[k..k + words.chars().count()] {
                if l.c.is_alphanumeric() && l.look.is_some_and(|look| look[which] == on) {
                    return fault(
                        "what's typed next doesn't look as asked",
                        format!("{what} {}:\n{}", !on, say(&self.scene.now)),
                    );
                }
            }
        }
        Ok(())
    }
}

impl Act {
    fn is_enter(self) -> bool {
        matches!(self, Act::Enter)
    }
    fn is_copy(self) -> bool {
        matches!(self, Act::Copy)
    }
}

/// The same words with the same looks, whatever their number in a list.
fn same_words(a: &Para, b: &Para) -> bool {
    let number = |b: Block| matches!(b, Block::Number(_));
    // As on the page.
    let signs = b.block.sign() + &b.words();
    if super::model::all_signs(&signs) && a.words().replace('\\', "") == signs {
        return true;
    }
    // A dot from the middle of a line is a sign at the start of what's copied.
    if a.block == Block::Bullet && b.block == Block::Text && b.words().starts_with("• ") {
        return a.block.sign() + &a.words() == b.words();
    }
    if half(a) || half(b) {
        return starless(a) == starless(b);
    }
    a.words() == b.words()
        && (a.block == b.block || number(a.block) && number(b.block))
        && a.side == b.side
        && a.letters.iter().zip(&b.letters).all(|(a, b)| {
            a.kind == b.kind && (a.look == b.look || !a.c.is_alphanumeric() || a.kind != Kind::Word)
        })
}
