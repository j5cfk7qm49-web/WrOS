//! What a scene should say. The model never looks at a file or at a sign: it
//! holds the letters a writer sees, how each looks, and what each paragraph
//! is. An action changes the model by the rules in the help, and then the
//! page has to agree.

use grimoire_core::clean::{Block, Kind, Look, Side};
use grimoire_core::editor::Editor;
use grimoire_core::letters;

#[derive(Clone, Debug, PartialEq)]
pub struct Letter {
    pub c: char,
    /// `None`: just typed, and it looks like whatever it stands beside.
    pub look: Option<Look>,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Para {
    pub block: Block,
    pub side: Side,
    /// The paragraph goes on in the next line (Shift-Enter).
    pub goes_on: bool,
    pub letters: Vec<Letter>,
}

pub type Text = Vec<Para>;

/// What an action did to a paragraph.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Touch {
    /// Nothing. It has to be as it was, but for its number in a list.
    No,
    /// Its words changed, or what it is, and the model says how.
    Kept,
    /// It came as plain text, and what it is goes by how it begins.
    Fresh,
    /// The same, or it keeps its signs as words. The help doesn't say which.
    Either,
    /// An item of a list that came with it. It may go on in the list it came
    /// to, or it goes by the rule.
    Item,
    /// The same as `Fresh`, typed or pasted into one line: `#` and `>` stay words there.
    Typed,
}

pub struct Fault {
    pub kind: String,
    pub detail: String,
}

pub fn fault<T>(kind: &str, detail: impl Into<String>) -> Result<T, Fault> {
    Err(Fault {
        kind: kind.into(),
        detail: detail.into(),
    })
}

impl Para {
    pub fn plain(words: &str) -> Para {
        Para {
            letters: words.chars().map(Letter::new).collect(),
            ..Para::default()
        }
    }

    pub fn words(&self) -> String {
        self.letters.iter().map(|l| l.c).collect()
    }

    fn chars(&self) -> Vec<char> {
        self.letters.iter().map(|l| l.c).collect()
    }

    /// How it stands on the page, for a report.
    pub fn say(&self) -> String {
        let side = match self.side {
            Side::Left => "",
            Side::Centre => "[middle] ",
            Side::Right => "[right] ",
        };
        let block = match self.block {
            Block::Text => String::new(),
            Block::Heading(n) => format!("[heading {n}] "),
            Block::Quote => "[quote] ".into(),
            Block::Bullet => "[•] ".into(),
            Block::Number(n) => format!("[item {n}] "),
        };
        let mut words = String::new();
        let mut now = [false; 2];
        for l in &self.letters {
            let look = l.look.unwrap_or(now);
            if look != now && l.c.is_alphanumeric() {
                words.push_str(match look {
                    [false, false] => "‹plain›",
                    [true, false] => "‹italic›",
                    [false, true] => "‹bold›",
                    [true, true] => "‹both›",
                });
                now = look;
            }
            words.push(l.c);
        }
        let on = if self.goes_on { " ↵" } else { "" };
        format!("{side}{block}{words}{on}")
    }

    fn empty_beside(&self) -> Para {
        Para {
            side: self.side,
            ..Para::default()
        }
    }
}

impl Letter {
    pub fn new(c: char) -> Letter {
        Letter {
            c,
            look: None,
            kind: Kind::Word,
        }
    }
}

pub fn say(text: &Text) -> String {
    let rows = text.iter().enumerate();
    rows.map(|(i, p)| format!("    {i:>2}| {}\n", p.say()))
        .collect()
}

/// What an editor shows.
pub fn seen(e: &Editor) -> Text {
    if !e.clean {
        return read_afresh(&e.text());
    }
    (0..e.lines.len())
        .map(|y| {
            let face = e.face(y);
            Para {
                block: face.block,
                side: face.side,
                goes_on: face.goes_on,
                letters: face
                    .cells
                    .iter()
                    .map(|c| Letter {
                        c: c.c,
                        look: Some(c.look),
                        kind: c.kind,
                    })
                    .collect(),
            }
        })
        .collect()
}

/// What a scene shows that is opened for the first time.
pub fn read_afresh(raw: &str) -> Text {
    let mut e = Editor::from_scene(raw);
    e.clean = true;
    seen(&e)
}

pub fn is_break(p: &Para) -> bool {
    p.block == Block::Text
        && p.letters.iter().any(|l| !l.c.is_whitespace())
        && grimoire_core::prose::is_scene_break(&p.words())
}

/// Nothing but signs, with the one of what it is. The app goes by all of them,
/// and by the one for a line break.
fn stands_alone(p: &Para) -> bool {
    !p.goes_on && grimoire_core::prose::is_scene_break(&(p.block.sign() + &p.words()))
}

/// What a line is that nobody has read before, by the rules of the help.
/// `last` is the number of the last item above it.
pub fn interpret(words: &str, last: u32, continued: bool) -> (Block, String) {
    let digits: String = words.chars().take_while(char::is_ascii_digit).collect();
    if !continued
        && !digits.is_empty()
        && let Some(rest) = words[digits.len()..].strip_prefix(". ")
        && let Ok(n) = digits.parse::<u32>()
        && (digits == "1" || n > 1 && Some(n) == last.checked_add(1))
    {
        return (Block::Number(n), rest.into());
    }
    let hashes = words.chars().take_while(|&c| c == '#').count();
    if (1..=6).contains(&hashes)
        && let Some(rest) = words[hashes..].strip_prefix(' ')
    {
        return (Block::Heading(hashes as u8), rest.into());
    }
    if let Some(rest) = words.strip_prefix("> ") {
        return (Block::Quote, rest.into());
    }
    if let Some(rest) = words.strip_prefix("• ") {
        return (Block::Bullet, rest.into());
    }
    (Block::Text, words.into())
}

/// How many letters at the start could be a sign.
fn sign_of(words: &str) -> usize {
    let Some(at) = words.find(' ') else { return 0 };
    let sign = &words[..at];
    let number = sign
        .strip_suffix('.')
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    let hashes = sign.chars().all(|c| c == '#') && !sign.is_empty();
    if number || hashes || sign == ">" || sign == "•" {
        sign.chars().count() + 1
    } else {
        0
    }
}

/// Nothing but what a scene break can be made of.
pub fn all_signs(words: &str) -> bool {
    let sign = |c: char| c == ' ' || "#*~_§⁂•·-–—=".contains(c);
    let some = words.contains('#') || grimoire_core::prose::is_scene_break(words);
    (some || words.trim() == "•") && words.chars().all(sign)
}

/// Stars can't say that a word is half in italics, so there they stay on the
/// page as signs until they can. Not a word is lost by it.
pub fn half(p: &Para) -> bool {
    p.letters.iter().any(|l| "“”".contains(l.c)) || unclear(p)
}

/// The same, where the quotes alone don't count: every word with them is in
/// italics as a whole or not at all, so the page can show it.
pub fn unclear(p: &Para) -> bool {
    let word = |l: &Letter| !l.c.is_whitespace() && !l.kind.whole();
    // What came in takes the look of one side, and half a word on the other
    // side has to go with it.
    let between = || {
        let mut last = None;
        p.letters.windows(2).any(|two| {
            last = two[0].look.or(last);
            word(&two[0])
                && word(&two[1])
                && two[0].look.is_none()
                && matches!((last, two[1].look), (Some(a), Some(b)) if a != b)
        })
    };
    p.letters.iter().any(|l| "*\\".contains(l.c))
        || between()
        || p.letters.windows(2).any(|two| {
            word(&two[0]) && word(&two[1]) && {
                let looks = (two[0].look, two[1].look);
                match looks {
                    (Some(a), Some(b)) => a != b,
                    (Some(a), None) | (None, Some(a)) => a != [false; 2],
                    (None, None) => false,
                }
            }
        })
}

/// Is the word that letter `k` is in one of those? A star or a backslash can
/// belong to any word of the paragraph.
fn unclear_at(p: &Para, k: usize) -> bool {
    if p.letters.iter().any(|l| "*\\".contains(l.c)) {
        return true;
    }
    let gap = |l: &Letter| l.c.is_whitespace();
    let k = k.min(p.letters.len());
    let from = p.letters[..k].iter().rposition(gap).map_or(0, |at| at + 1);
    let to = (p.letters[k..].iter().position(gap)).map_or(p.letters.len(), |at| k + at);
    let word = Para {
        letters: p.letters[from..to.max(from)].to_vec(),
        ..p.clone()
    };
    unclear(&word)
}

/// The stars that show on a line, and those that its italics and bold stand for.
fn stars(p: &Para) -> (usize, usize) {
    let mut hidden = 0;
    let mut now = [false; 2];
    let looks = p.letters.iter().map(|l| l.look);
    for look in looks.chain([Some([false; 2])]) {
        let look = look.unwrap_or(now);
        hidden += usize::from(look[0] != now[0]) + 2 * usize::from(look[1] != now[1]);
        now = look;
    }
    (p.letters.iter().filter(|l| l.c == '*').count(), hidden)
}

/// A word half in italics shows its stars, and a line that's parted between them
/// makes a whole word of each half. So one star can go from a line whose other
/// one turns into italics in the next. None may be lost or made by that.
fn stars_parted(page: &Text, want: &Text, touch: &[Touch], before: &Text) -> bool {
    let all = |text: &Text| {
        let touched = text.iter().zip(touch).filter(|(_, t)| **t != Touch::No);
        touched
            .map(|(p, _)| stars(p))
            .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1))
    };
    let (is, was) = (all(page), all(want));
    want.len() > before.len() && is.0 < was.0 && is.0 + is.1 == was.0 + was.1
}

pub fn starless(p: &Para) -> String {
    p.words().replace(['*', '\\'], "")
}

fn same_kind(a: Block, b: Block) -> bool {
    matches!((a, b), (Block::Number(_), Block::Number(_))) || a == b
}

/// The page after an action, against what the model says. `before` is what the
/// model said before it, for the lists.
pub fn agree(page: &Text, want: &Text, touch: &[Touch], before: &Text) -> Result<(), Fault> {
    let both = |i: usize| {
        let show = |t: &Text| t.get(i).map_or("nothing".into(), Para::say);
        format!(
            "line {i} should be\n    {}\nand it is\n    {}\nThe page:\n{}The model:\n{}Before:\n{}",
            show(want),
            show(page),
            say(page),
            say(want),
            say(before)
        )
    };
    let list = |b: Block| matches!(b, Block::Number(_));
    let parted = stars_parted(page, want, touch, before);
    let mut last = 0;
    let (mut continued, mut drawn) = (false, false);
    for i in 0..page.len().max(want.len()) {
        let (Some(p), Some(w)) = (page.get(i), want.get(i)) else {
            return fault("a paragraph more or less", both(i));
        };
        let mut w = w.clone();
        if touch[i] == Touch::Item
            && matches!(p.block, Block::Number(_))
            && let Some((_, rest)) = w.words().split_once(". ")
            && rest == p.words()
        {
            let sign = w.words().chars().count() - rest.chars().count();
            w.letters.drain(..sign);
            w.block = p.block;
        }
        if !matches!(touch[i], Touch::No | Touch::Kept) && w.block == Block::Text {
            let words = w.words();
            let (mut block, mut rest) = interpret(&words, last, continued);
            if touch[i] == Touch::Typed {
                (block, rest) = (Block::Text, words.clone());
            }
            let sign = words.chars().count() - rest.chars().count();
            // Letters typed at the start of a word in bold are bold, and a
            // sign in bold is none.
            let bold = p
                .letters
                .first()
                .is_some_and(|l| l.look != Some([false; 2]));
            let bold = bold || touch[i] == Touch::Either;
            if !(bold && starless(p) == words.replace(['*', '\\'], "")) {
                w.block = block;
                w.letters.drain(..sign);
            }
        }
        // A dot that was in the middle of a line, and now stands at its start,
        // is the sign of a list. A number there stays a number, and so does a
        // dot that was pasted there or left there by a cut.
        if !matches!(touch[i], Touch::No | Touch::Kept | Touch::Typed)
            && w.block == Block::Text
            && p.block == Block::Bullet
            && w.words().starts_with("• ")
        {
            w.block = Block::Bullet;
            w.letters.drain(..2);
        }
        // Inside a paragraph there are no items, and a list that was pasted
        // there doesn't begin with its second.
        let inside = continued || touch[i] != Touch::No && drawn;
        drawn = false;
        if inside
            && p.block == Block::Text
            && matches!(w.block, Block::Number(_))
            && let Some((n, rest)) = p.words().split_once(". ")
            && n.chars().all(|c| c.is_ascii_digit())
            && rest == w.words()
        {
            w.letters = p.letters.clone();
            w.block = Block::Text;
            drawn = true;
        }
        if continued
            && p.block == Block::Text
            && w.block == Block::Bullet
            && let Some(rest) = p.words().strip_prefix(['-', '•'])
            && rest.strip_prefix(' ') == Some(&w.words())
        {
            w.letters = p.letters.clone();
            w.block = Block::Text;
        }
        // A line of nothing but signs is read as a scene break, and shows them.
        let signs = format!("{}{}", w.block.sign(), w.words());
        let bare = |s: &str| s.replace(['\\', '*'], "");
        if p.block == Block::Text
            && all_signs(&signs)
            && bare(&p.words()) == bare(&signs)
            && (touch[i] != Touch::No || !p.words().is_empty())
        {
            w.letters = p.letters.clone();
            w.block = Block::Text;
            w.goes_on = p.goes_on;
        }
        // Nor does one with no words go on in the next line, and what was pasted
        // there as a break is a backslash.
        if w.letters.is_empty() && w.goes_on && !continued && !p.goes_on {
            w.goes_on = false;
            if touch[i] != Touch::No && p.words() == "\\" {
                w.letters = p.letters.clone();
            }
        }
        let halved = touch[i] != Touch::No && (half(p) || half(&w));
        let same = if halved {
            // A star can only go by turning into italics or bold.
            let stars = |p: &Para| p.letters.iter().filter(|l| l.c == '*').count();
            let plain = |p: &Para| {
                p.letters
                    .iter()
                    .all(|l| l.look.is_none_or(|l| l == [false; 2]))
            };
            // And only come from there.
            let sure = |p: &Para| p.letters.iter().all(|l| l.look == Some([false; 2]));
            starless(p) == starless(&w)
                && !(plain(p) && stars(p) < stars(&w) && !parted)
                && !(sure(&w) && stars(p) > stars(&w))
        } else {
            p.words() == w.words()
        };
        if !same {
            let kind = match touch[i] {
                Touch::No => "words changed in a paragraph nobody touched",
                _ => "words aren't what was written",
            };
            return fault(kind, both(i));
        }
        let untouched = touch[i] == Touch::No;
        if !same_kind(p.block, w.block) || p.side != w.side {
            return fault(
                match (untouched, w.block, p.block) {
                    (true, Block::Number(_), _) | (true, _, Block::Number(_)) => {
                        "a list changed in a paragraph nobody touched"
                    }
                    (true, ..) => "the format changed in a paragraph nobody touched",
                    (_, Block::Number(_), _) | (_, _, Block::Number(_)) => {
                        "a line isn't the list item it should be"
                    }
                    _ => "a line isn't the kind it should be",
                },
                both(i),
            );
        }
        let slashes = halved && (p.words() + &w.words()).contains('\\');
        if p.goes_on != w.goes_on && !slashes {
            return fault("a line break inside a paragraph changed", both(i));
        }
        let pairs = p.letters.iter().zip(&w.letters);
        // A word that's half in italics can be shown one way or the other. That
        // says nothing about the word beside it.
        // Where a word has half a look already, the key for it may not be able
        // to do anything, and then it does nothing at all. And words that come
        // up against such a word may have to take its look, or it theirs.
        let looks = |p: &Para| p.letters.iter().map(|l| l.look).collect::<Vec<_>>();
        let all = halved
            && unclear(&w)
            && (before.get(i)).is_none_or(|b| b.words() != w.words() || looks(b) == looks(p));
        // The key may not be able to do anything for a comment beside a footnote.
        let refused = touch[i] != Touch::No
            && (before.get(i)).is_some_and(|b| b.words() == w.words() && looks(b) == looks(p));
        let blurred = |k: usize| all || halved && (unclear_at(p, k) || unclear_at(&w, k));
        for (_, (a, b)) in pairs.enumerate().filter(|(k, _)| !blurred(*k)) {
            // A comment that's cut in two, or typed beside, is one again or
            // it isn't. Nobody loses a word by that.
            let loose = !untouched && !a.kind.whole() && !b.kind.whole();
            if a.kind != b.kind && !loose {
                return fault("a letter isn't the kind of thing it was", both(i));
            }
            // A comment beside words that only got half of it can do without.
            let shows = a.c.is_alphanumeric()
                && !a.kind.whole()
                && !(a.kind == Kind::Note && (refused || halved && unclear(&w)));
            if shows && b.look.is_some_and(|look| Some(look) != a.look) {
                return fault(
                    if untouched {
                        "italics or bold changed in a paragraph nobody touched"
                    } else {
                        "italics or bold changed in words nobody asked for"
                    },
                    both(i),
                );
            }
        }
        // The rule for lists.
        if let Block::Number(n) = p.block {
            if n != 1 && Some(n) != last.checked_add(1) {
                return fault("an item has a number that doesn't follow", both(i));
            }
            let above = (0..i).any(|j| touch[j] != Touch::No && list(page[j].block));
            if untouched && w.block == Block::Number(1) && n != 1 && !above {
                return fault("the first item of a list isn't first any more", both(i));
            }
            // Words went into an item, and no list changed above it.
            let was = |j: usize| before.get(j).map(|b| b.block);
            // A list begins again behind a scene break, and signs alone are one.
            let parted = |j: usize| {
                touch[j] != Touch::No && (was(j).is_some_and(list) || all_signs(&page[j].words()))
            };
            let same = page.len() == before.len()
                && was(i) == Some(w.block)
                && !above
                && !(0..i).any(parted)
                // The list it's in now lost its first item in the same cut.
                && !(touch[i] != Touch::No
                    && (i + 1..page.len())
                        .any(|j| touch[j] != Touch::No && was(j) == Some(Block::Number(1))));
            if same && n == 1 && w.block == Block::Number(last.saturating_add(1)) && last > 0 {
                return fault("an item begins its list again", both(i));
            }
            last = n;
        } else if !continued
            && (matches!(p.block, Block::Heading(_)) || is_break(p) || stands_alone(p))
        {
            last = 0;
        }
        continued = p.goes_on;
    }
    // A list that nobody parted goes on.
    // Signs alone can be a break, whatever the page hides of them.
    let parts = |p: &Para| {
        matches!(p.block, Block::Heading(_))
            || list(p.block)
            || p.block == Block::Text && all_signs(&p.words())
    };
    // Words typed before a break that was left alone: the line goes on again,
    // and what's below is a part of it.
    let goes_on = |i: usize| before.get(i).is_some_and(|b| b.goes_on != page[i].goes_on);
    let quiet = !(0..page.len()).any(|i| touch[i] != Touch::No && (parts(&page[i]) || goes_on(i)));
    let gone = |i: usize| {
        // How many above it were there before, and aren't any more.
        let shift = want.len() as isize - before.len() as isize;
        before.get((i as isize - shift).max(0) as usize)
    };
    if quiet && want.len() == before.len() {
        for i in 0..page.len() {
            if touch[i] == Touch::No
                && let Some(Block::Number(n)) = gone(i).map(|p| p.block)
                && page[i].block != Block::Number(n)
                && !(0..page.len()).any(|j| touch[j] != Touch::No && parts(&before[j]))
            {
                return fault(
                    "an item got another number and no list was touched",
                    both(i),
                );
            }
        }
    }
    Ok(())
}

/// Which lines are source: those from three backticks to the next three, with
/// both. Without the second there is none.
fn source_lines(text: &Text) -> Vec<bool> {
    let ticks = |p: &Para| {
        let words = p.words();
        let n = words.chars().take_while(|&c| c == '`').count();
        let some = n >= 3 && !words[n..].contains('`');
        some.then_some((n, n == words.len()))
    };
    let mut source = vec![false; text.len()];
    let mut y = 0;
    while y < text.len() {
        if let Some((n, _)) = ticks(&text[y])
            && let Some(more) = text[y + 1..]
                .iter()
                .position(|p| ticks(p) == Some((n, true)))
        {
            source[y..=y + 1 + more].fill(true);
            y += 1 + more;
        }
        y += 1;
    }
    source
}

/// A piece of a line that's nothing but signs, and would be read as such.
pub fn signs_alone(letters: &[Letter]) -> bool {
    let words: String = letters.iter().map(|l| l.c).collect();
    words.trim() != "" && all_signs(&words.replace('\\', ""))
}

/// A place between two letters: the line, and how many letters before it.
pub type Place = (usize, usize);

/// A text on its way through one action.
#[derive(Clone)]
pub struct Edit {
    pub text: Text,
    pub touch: Vec<Touch>,
    pub caret: Place,
    /// All the words before a line break were cut. What comes in their place
    /// has the break behind it again.
    pub broke: bool,
    /// A cut drew an item into the paragraph above, where its number is words.
    /// It's an item again when a new line comes before it.
    pub drawn: Option<Block>,
    /// How many empty lines below left the paragraph with a cut. They're back
    /// in it when words are there again to go on from.
    pub breaks: usize,
}

impl Edit {
    pub fn new(text: &Text, caret: Place) -> Edit {
        Edit {
            text: text.clone(),
            touch: vec![Touch::No; text.len()],
            caret,
            broke: false,
            drawn: None,
            breaks: 0,
        }
    }

    fn put(&mut self, rows: std::ops::Range<usize>, new: Vec<(Para, Touch)>) {
        let (text, touch): (Vec<_>, Vec<_>) = new.into_iter().unzip();
        self.text.splice(rows.clone(), text);
        self.touch.splice(rows, touch);
    }

    fn mark(&mut self, y: usize) {
        if self.touch[y] == Touch::No {
            self.touch[y] = Touch::Kept;
        }
    }

    /// Letters typed or pasted within one line.
    pub fn insert(&mut self, words: &str) {
        let (y, k) = self.caret;
        let n = words.chars().count();
        let p = &mut self.text[y];
        // In the middle of a note's words they belong to the note.
        let kind = match (
            k.checked_sub(1).and_then(|k| p.letters.get(k)),
            p.letters.get(k),
        ) {
            (Some(a), Some(b)) if a.kind == b.kind && !a.kind.whole() => a.kind,
            _ => Kind::Word,
        };
        // What a cut left of a heading or an item is one again with words.
        let bare = p.block == Block::Text && all_signs(&p.words().replace('\\', ""));
        let new = words.chars().map(|c| Letter {
            kind,
            ..Letter::new(c)
        });
        p.letters.splice(k..k, new);
        p.goes_on |= std::mem::take(&mut self.broke);
        // Only what stands at the start says what a line is.
        let sign = sign_of(&p.words());
        self.touch[y] = if p.block == Block::Text && k < sign {
            Touch::Typed
        } else if bare && sign > 0 && !all_signs(&p.words().replace('\\', "")) {
            Touch::Either
        } else {
            Touch::Kept
        };
        self.caret = (y, k + n);
    }

    /// Enter.
    pub fn newline(&mut self) {
        if self.draw_out() {
            let y = self.caret.0;
            // The empty line above it is set to the same side, as with any Enter.
            let above = self.text[y].empty_beside();
            self.put(y..y, vec![(above, Touch::Kept)]);
            self.caret = (y + 1, 0);
            return;
        }
        let (y, k) = self.caret;
        let p = self.text[y].clone();
        let listed = matches!(p.block, Block::Quote | Block::Bullet | Block::Number(_));
        if listed && p.letters.is_empty() {
            self.put(y..y + 1, vec![(p.empty_beside(), Touch::Kept)]);
            self.caret = (y, 0);
            return;
        }
        let (start, end) = (k == 0, k == p.letters.len());
        let mut head = y;
        while head > 0 && self.text[head - 1].goes_on {
            head -= 1;
        }
        let (one, two) = match p.block {
            Block::Heading(_) if start && !end => (Block::Text, p.block),
            Block::Heading(_) if end => (p.block, Block::Text),
            Block::Text
                if matches!(
                    self.text[head].block,
                    Block::Number(_) | Block::Bullet | Block::Quote
                ) =>
            {
                (Block::Text, self.text[head].block)
            }
            b => (b, b),
        };
        let rest = p.letters[k..].to_vec();
        let new = vec![
            (
                Para {
                    block: one,
                    side: p.side,
                    goes_on: false,
                    letters: p.letters[..k].to_vec(),
                },
                Touch::Kept,
            ),
            (
                Para {
                    block: two,
                    side: p.side,
                    goes_on: p.goes_on && !rest.is_empty(),
                    letters: rest,
                },
                Touch::Kept,
            ),
        ];
        self.put(y..y + 1, new);
        self.caret = (y + 1, 0);
    }

    /// The empty lines below go on again from the line with the cursor.
    pub fn go_on_again(&mut self) {
        let y = self.caret.0;
        for i in y + 1..=y + std::mem::take(&mut self.breaks) {
            if !self.text[i - 1].goes_on || self.text.get(i).is_none_or(|p| !p.letters.is_empty()) {
                break;
            }
            self.text[i].goes_on = true;
        }
    }

    fn draw_out(&mut self) -> bool {
        let y = self.caret.0;
        let p = &mut self.text[y];
        let Some(block) = self.drawn.take() else {
            return false;
        };
        let sign = block.sign();
        if !p.words().starts_with(&sign) {
            return false;
        }
        p.letters.drain(..sign.chars().count());
        p.block = block;
        self.touch[y] = Touch::Kept;
        self.caret = (y, 0);
        true
    }

    /// Shift-Enter.
    pub fn line_break(&mut self) {
        let (y, k) = self.caret;
        let p = &self.text[y];
        if p.block == Block::Quote || k == 0 || is_break(p) || stands_alone(p) {
            return self.newline();
        }
        let p = self.text[y].clone();
        let rest = p.letters[k..].to_vec();
        let new = vec![
            (
                Para {
                    goes_on: true,
                    letters: p.letters[..k].to_vec(),
                    ..p
                },
                Touch::Kept,
            ),
            (
                Para {
                    goes_on: p.goes_on,
                    letters: rest,
                    ..Para::default()
                },
                Touch::Kept,
            ),
        ];
        self.put(y..y + 1, new);
        self.caret = (y + 1, 0);
    }

    fn joined(a: Para, b: Para) -> (Para, usize) {
        let k = a.letters.len();
        if b.letters.is_empty() {
            // Nor does a line break make more of an empty line.
            let empty = Para {
                goes_on: false,
                ..a.clone()
            };
            let plain = b.block == Block::Text && b.side == Side::Left;
            if a == Para::default() || empty == Para::default() && !plain {
                return (b, 0);
            }
            let goes_on = false;
            return (Para { goes_on, ..a }, k);
        }
        if a.letters.is_empty() {
            return (b, 0);
        }
        let mut one = a;
        one.goes_on = b.goes_on;
        one.letters.extend(b.letters);
        (one, k)
    }

    fn join_next(&mut self, y: usize) {
        let signs = |p: &Para| p.block == Block::Text && all_signs(&p.words());
        let bare = signs(&self.text[y]);
        let (p, k) = Self::joined(self.text[y].clone(), self.text[y + 1].clone());
        // As when words are typed there: "• * * *" was a scene break.
        let touch = if bare && !signs(&p) && sign_of(&p.words()) > 0 {
            Touch::Either
        } else {
            Touch::Kept
        };
        self.put(y..y + 2, vec![(p, touch)]);
        self.caret = (y, k);
    }

    /// Backspace. `false`: it only selects a thing that isn't a letter.
    pub fn backspace(&mut self) -> bool {
        let (y, k) = self.caret;
        if k == 0 {
            let p = &mut self.text[y];
            if p.block != Block::Text {
                p.block = Block::Text;
                self.mark(y);
            } else if p.side != Side::Left {
                p.side = Side::Left;
                self.mark(y);
            } else if y > 0 {
                self.join_next(y - 1);
            }
            return true;
        }
        let p = &self.text[y];
        if p.letters[k - 1].kind.whole() {
            return false;
        }
        let from = letters::rubbed_out(&p.chars(), k);
        self.cut((y, from), (y, k));
        true
    }

    pub fn delete(&mut self) -> bool {
        let (y, k) = self.caret;
        let p = &self.text[y];
        if k == p.letters.len() {
            if y + 1 < self.text.len() {
                self.join_next(y);
            }
            return true;
        }
        if p.letters[k].kind.whole() {
            return false;
        }
        let to = letters::after(&p.chars(), k);
        self.cut((y, k), (y, to));
        true
    }

    /// What is selected goes.
    pub fn cut(&mut self, from: Place, to: Place) {
        let ((y0, k0), (y1, k1)) = (from, to);
        if y0 == y1 {
            let continued = y0 > 0 && self.text[y0 - 1].goes_on;
            let p = &mut self.text[y0];
            p.letters.drain(k0..k1);
            let stays = continued || !p.letters.is_empty();
            self.broke = p.goes_on && !stays;
            p.goes_on &= stays;
            self.mark(y0);
            self.caret = from;
            return;
        }
        let (mut a, mut b) = (self.text[y0].clone(), self.text[y1].clone());
        if k0 > 0 {
            a.letters.truncate(k0);
        } else {
            a = a.empty_beside();
        }
        b.letters.drain(..k1);
        let carry = b.goes_on;
        let inside = y0 > 0 && self.text[y0 - 1].goes_on;
        let item = matches!(b.block, Block::Number(_));
        self.drawn = (k0 == 0 && inside && item).then_some(b.block);
        let (mut p, k) = Self::joined(a, b);
        p.goes_on = carry && (!p.letters.is_empty() || y0 > 0 && self.text[y0 - 1].goes_on);
        self.broke = carry && !p.goes_on;
        self.put(y0..y1 + 1, vec![(p, Touch::Kept)]);
        self.caret = (y0, k);
    }

    /// A private note that was never closed shows its signs and ends with the
    /// line. With more lines pasted into it, it's closed in each of them, and
    /// its signs are out of sight.
    fn close_note(&mut self) {
        let (y, k) = self.caret;
        let letters = &mut self.text[y].letters;
        let words = letters.iter().rposition(|l| l.kind != Kind::Note);
        let from = words.map_or(0, |at| at + 1);
        let open = letters[from..]
            .iter()
            .take(2)
            .filter(|l| l.c == '%')
            .count()
            == 2;
        if open && k >= from + 2 && letters.len() > from + 2 {
            letters.drain(from..from + 2);
            self.caret.1 -= 2;
        }
    }

    /// Lines from somewhere else, or from a cut.
    pub fn paste(&mut self, lines: &[(Para, Touch)]) {
        let end = lines.len() - 1;
        if end > 0 && lines[end].0 == Para::default() {
            self.draw_out();
        }
        if end > 0 {
            self.close_note();
        }
        let (y, k) = self.caret;
        let mut old = self.text[y].clone();
        let whole = k == 0 && lines[end].0 == Para::default();
        // Nothing but a line break is behind it.
        let alone = k == old.letters.len();
        old.goes_on |= std::mem::take(&mut self.broke) && !whole;
        // The desk receives plain text from either clipboard. A dash starts
        // an item only when the pasted line stands on its own.
        let mut lines = lines.to_vec();
        for (i, (line, _)) in lines.iter_mut().enumerate() {
            if (i != 0 || k == 0 && old.block == Block::Text && old.side == Side::Left)
                && (i != end || alone)
                && line.block == Block::Text
                && line.words().starts_with("- ")
                // In italics or bold it's a dash.
                && line.letters[0].look.is_none_or(|look| look == [false; 2])
            {
                line.block = Block::Bullet;
                line.letters.drain(..2);
            }
        }
        if end == 0 {
            let mut new = lines[0].0.clone();
            // A comment's signs would end the one they are pasted into.
            let noted = |l: &Letter| l.kind == Kind::Note;
            if k > 0 && noted(&old.letters[k - 1]) && old.letters.get(k).is_some_and(noted) {
                while let Some(i) = (new.letters)
                    .array_windows()
                    .position(|[a, b]| (a.c, b.c) == ('%', '%'))
                {
                    new.letters.drain(i..i + 2);
                }
            }
            // Plain words take on the look of the place.
            for l in &mut new.letters {
                l.look = l.look.filter(|look| *look != [false; 2]);
            }
            let n = new.letters.len();
            if k == 0 && old.block == Block::Text && old.side == Side::Left {
                // At the start of a line it's what it was.
                let empty = old.letters.is_empty();
                new.goes_on = old.goes_on && !(empty && is_break(&new));
                new.letters.extend(old.letters);
                self.put(y..y + 1, vec![(new, Touch::Kept)]);
                if lines[0].1 != Touch::Kept {
                    self.touch[y] = if empty { Touch::Fresh } else { Touch::Typed };
                }
                self.caret = (y, n);
                return;
            }
            // Anywhere else it's words.
            self.broke = old.goes_on;
            self.insert(&new.words());
            self.text[y].letters[k..k + n].clone_from_slice(&new.letters);
            return;
        }
        // Behind a line break there are no items, so the first that's pasted
        // there is words, and so can those be that count on from it.
        let item = |p: &Para| matches!(p.block, Block::Number(_));
        if k == 0 && y > 0 && self.text[y - 1].goes_on && item(&lines[0].0) {
            for (i, (line, touch)) in lines.iter_mut().enumerate() {
                if !item(line) {
                    continue;
                }
                if i > 0 && line.block == Block::Number(1) {
                    break;
                }
                let sign = line.block.sign();
                line.letters.splice(0..0, sign.chars().map(Letter::new));
                line.block = Block::Text;
                *touch = Touch::Item;
            }
        }
        let mut new = lines.clone();
        let alone: Vec<String> = lines.iter().map(|l| l.0.words()).collect();
        let mut listed = false;
        for (l, own) in new.iter_mut().zip(read_afresh(&alone.join("\n"))) {
            if l.1 == Touch::Fresh && matches!(own.block, Block::Number(_)) {
                l.1 = Touch::Item;
                listed = true;
            } else if l.1 == Touch::Fresh && listed && own.block == Block::Text {
                // "3." after "1." is no item. Pasted into a list, where the
                // "1." becomes 2, it may stay as it was or be the next one.
                l.1 = Touch::Either;
            }
        }
        if whole {
            // Whole paragraphs before this one.
            new[end] = (old, self.touch[y]);
            self.put(y..y + 1, new);
            self.caret = (y + end, 0);
            return;
        }
        let first = lines[0].0.clone();
        if k == 0 && old.block == Block::Text && first.side == Side::Left {
            new[0].0.side = old.side;
            if old.side != Side::Left && new[0].1 != Touch::Kept {
                new[0].1 = Touch::Either;
            }
        } else {
            let mut one = old.clone();
            one.letters.truncate(k);
            // Nothing but signs shows what keeps them words, too. With words
            // behind them it's out of sight.
            let bare = old.block == Block::Text && all_signs(&old.words().replace('\\', ""));
            let signs = one.words().replace('\\', "") + &first.words();
            one.letters.extend(first.letters);
            if bare && !all_signs(&signs) {
                let keeps = |c: char| c.is_ascii_punctuation() || c == '•';
                let next: Vec<char> = one.letters.iter().skip(1).map(|l| l.c).collect();
                let mut i = 0;
                one.letters.retain(|l| {
                    i += 1;
                    i > k || l.c != '\\' || !next.get(i - 1).is_some_and(|&c| keeps(c))
                });
            }
            one.goes_on = first.goes_on;
            new[0] = (one, if bare { Touch::Either } else { Touch::Kept });
        }
        let at = new[end].0.letters.len();
        let rest = old.letters[k..].to_vec();
        if at == 0 && new[end].0.block == Block::Text {
            new[end].1 = Touch::Kept;
        }
        // A scene break stands alone.
        let alone = rest.is_empty() && is_break(&new[end].0);
        new[end].0.goes_on =
            old.goes_on && !alone && (at > 0 || !rest.is_empty() || new[end - 1].0.goes_on);
        let fresh = !rest.is_empty() && new[end].1 == Touch::Fresh;
        // What was cut of a heading or an item can be nothing but signs. With
        // words behind them it's one again, as when they are typed there.
        let signs = |p: &Para| p.block == Block::Text && all_signs(&p.words().replace('\\', ""));
        let bare = signs(&new[end].0);
        new[end].0.letters.extend(rest);
        let again = bare && !signs(&new[end].0) && sign_of(&new[end].0.words()) > 0;
        // Half a sign can meet the other half: "1" before ". ".
        let met = new[end].0.block == Block::Text && at > 0 && at < sign_of(&new[end].0.words());
        if fresh || met || again {
            new[end].1 = Touch::Either;
        }
        self.put(y..y + 1, new);
        self.caret = (y + end, at);
    }

    /// What is selected as lines, the way they'd be pasted.
    pub fn copy(text: &Text, from: Place, to: Place) -> Text {
        let ((y0, k0), (y1, k1)) = (from, to);
        let mut out = Vec::new();
        for (y, p) in text.iter().enumerate().take(y1 + 1).skip(y0) {
            let mut p = p.clone();
            if y == y1 && k1 == 0 {
                // It ends before the first letter of a line, and that line
                // isn't in it.
                p = Para::default();
            } else if y == y1 {
                p.letters.truncate(k1);
                p.goes_on = false;
            }
            if y == y0 && k0 > 0 {
                p.letters.drain(..k0);
                p.block = Block::Text;
                p.side = Side::Left;
            }
            out.push(p);
        }
        out
    }

    fn head(&self, mut y: usize) -> usize {
        while y > 0 && self.text[y - 1].goes_on {
            y -= 1;
        }
        y
    }

    /// *Edit › Format*, for the lines from `a` to `b`.
    pub fn format(&mut self, a: usize, b: usize, side: Option<Side>, block: Option<Block>) {
        let rows = self.head(a)..=b;
        // The app says that source stays as it's written, and leaves all of it.
        let source = source_lines(&self.text);
        if rows.clone().any(|y| source[y]) {
            return;
        }
        let mut heads: Vec<usize> = rows
            .filter(|&y| y == 0 || !self.text[y - 1].goes_on)
            .collect();
        if heads.iter().any(|&y| self.text[y] != Para::default()) {
            heads.retain(|&y| self.text[y] != Para::default());
        }
        if let Some(s) = side {
            let has = heads.iter().all(|&y| self.text[y].side == s);
            for &y in &heads {
                self.text[y].side = if has { Side::Left } else { s };
            }
        }
        if let Some(b) = block {
            let has = heads.iter().all(|&y| same_kind(self.text[y].block, b));
            for &y in &heads {
                self.text[y].block = if has { Block::Text } else { b };
            }
        }
        for y in heads {
            self.mark(y);
        }
    }

    /// Italics (0) or bold (1) for the letters from `from` to `to`, or not any
    /// more if all have it. `false` if there is nothing to change.
    pub fn look(&mut self, from: Place, to: Place, which: usize) -> bool {
        let mut found = Vec::new();
        for (y, p) in self.text.iter().enumerate().take(to.0 + 1).skip(from.0) {
            let mut a = if y == from.0 { from.1 } else { 0 };
            let mut b = if y == to.0 { to.1 } else { p.letters.len() };
            let space = |k: usize| p.letters[k].c.is_whitespace();
            while a < b && space(a) {
                a += 1;
            }
            while a < b && space(b - 1) {
                b -= 1;
            }
            if a < b {
                found.push((y, a, b));
            }
        }
        if found.is_empty() {
            return false;
        }
        let shows = |l: &&Letter| !l.kind.whole() && l.c.is_alphanumeric();
        let has = found.iter().all(|&(y, a, b)| {
            let all = || self.text[y].letters[a..b].iter().filter(shows);
            // A comment beside words doesn't have to look like them.
            let prose = all().any(|l| l.kind != Kind::Note);
            let mut all = all().filter(|l| !prose || l.kind != Kind::Note).peekable();
            all.peek().is_some() && all.all(|l| l.look.is_some_and(|look| look[which]))
        });
        for (y, a, b) in found {
            for l in &mut self.text[y].letters[a..b] {
                if let Some(look) = &mut l.look {
                    look[which] = !has;
                }
            }
            self.mark(y);
        }
        true
    }
}
