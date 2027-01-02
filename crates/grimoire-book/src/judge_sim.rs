//! Two and three devices, each with a folder and a book, that write, sync,
//! answer and lose power in any order. Every word is unique, so it's always
//! known where each one should be.

use super::*;
use crate::Working;
use crate::working::{Folder, Page};
use std::sync::Arc;

#[path = "judge_sim_disk.rs"]
mod disk;
#[path = "judge_sim_more_tests.rs"]
mod more;
use more::{More, by_name};

struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn often(&mut self, n: usize) -> bool {
        self.below(100) < n
    }
}

/// Does this word stand in a line without spaces, as Chinese does?
fn is_chinese(word: &str) -> bool {
    word.chars().all(|c| ('\u{3007}'..='\u{9fff}').contains(&c))
}

/// The words of a paragraph: between Chinese ones there's a comma and no space.
fn list(paragraph: &str) -> impl Iterator<Item = &str> {
    let all = paragraph.split(|c: char| c.is_whitespace() || c == '，');
    all.filter(|w| !w.is_empty())
}

fn line(words: &[String]) -> String {
    let mut out = String::new();
    for (i, w) in words.iter().enumerate() {
        if i > 0 {
            let chinese = is_chinese(w) && is_chinese(&words[i - 1]);
            out.push(if chinese { '，' } else { ' ' });
        }
        out.push_str(w);
    }
    out
}

/// A scene as its paragraphs of words.
type Words = Vec<Vec<String>>;

fn read_words(p: &Page) -> Words {
    p.typst
        .split("\n\n")
        .map(|l| list(l).map(String::from).collect())
        .filter(|l: &Vec<String>| !l.is_empty())
        .collect()
}

fn write_words(p: &mut Page, w: &Words) {
    let lines: Vec<String> = w
        .iter()
        .filter(|l| !l.is_empty())
        .map(|l| line(l))
        .collect();
    p.typst = lines.join("\n\n");
}

/// Where each word is: which text and which paragraph.
type Places = BTreeMap<String, Vec<(String, String)>>;

fn places(s: &State) -> Places {
    let mut out = Places::new();
    for (id, t) in s.texts.iter().filter(|t| !t.1.gone) {
        for (pid, words) in t.ids.iter().zip(parts(t).1) {
            if words.starts_with('#') {
                continue;
            }
            for w in list(&words) {
                let at = (id.clone(), pid.clone());
                out.entry(w.to_string()).or_default().push(at);
            }
        }
    }
    out
}

/// Everywhere a word should be. Nowhere: it was taken out. In two places: the
/// writer asked for a draft with both versions of a paragraph.
type Place = Vec<(String, String)>;

/// Where a word went, on which device and at which of its steps.
type Said = (Place, (usize, u32));

/// What the writer decided about each word, on which device and when, without
/// looking at any merge.
#[derive(Clone, Default)]
struct Known {
    clock: [u32; 3],
    words: BTreeMap<String, Vec<Said>>,
}

impl Known {
    fn did(&mut self, d: usize, before: &State, after: &State) {
        let (a, b) = (places(before), places(after));
        self.clock[d] += 1;
        let words: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
        for w in words {
            if a.get(w) != b.get(w) {
                self.set(d, w, b.get(w).cloned().unwrap_or_default());
            }
        }
    }

    fn set(&mut self, d: usize, word: &str, at: Place) {
        let one = (at, (d, self.clock[d]));
        self.words.insert(word.to_string(), vec![one]);
    }

    fn saw(&self, (d, n): (usize, u32)) -> bool {
        self.clock[d] >= n
    }

    fn with(&self, other: &Known) -> Known {
        let mut out = Known::default();
        for d in 0..3 {
            out.clock[d] = self.clock[d].max(other.clock[d]);
        }
        let none = Vec::new();
        let words: BTreeSet<&String> = self.words.keys().chain(other.words.keys()).collect();
        for w in words {
            let a = self.words.get(w).unwrap_or(&none);
            let b = other.words.get(w).unwrap_or(&none);
            let mine = a.iter().filter(|e| b.contains(e) || !other.saw(e.1));
            let mut v: Vec<_> = mine.cloned().collect();
            for e in b {
                if !v.contains(e) && (a.contains(e) || !self.saw(e.1)) {
                    v.push(e.clone());
                }
            }
            out.words.insert(w.clone(), v);
        }
        out
    }

    /// Where a word should be. `None`: two devices decided differently.
    fn of(&self, word: &str) -> Option<Place> {
        let v = self.words.get(word)?;
        let first = &v.first()?.0;
        v.iter().all(|e| e.0 == *first).then(|| first.clone())
    }

    // The clock sees intermediate moves as well. Compare the actual
    // occurrences to the common version before reporting competing edits.
    fn reconcile(&mut self, trial: &Trial, d: usize) {
        let Some(base) = &trial.base else { return };
        let clashes: Vec<_> = self
            .words
            .keys()
            .filter(|w| self.of(w).is_none())
            .cloned()
            .collect();
        if clashes.is_empty() {
            return;
        }
        let (b, m, t) = (places(base), places(&trial.mine), places(&trial.theirs));
        self.clock[d] += 1;
        for w in clashes {
            let [before, mine, theirs] =
                [&b, &m, &t].map(|s| s.get(&w).cloned().unwrap_or_default());
            // Only infer a quiet merge. An explicit answer to a previous
            // conflict can discard a word that was absent from the common
            // ancestor. It isn't a fresh insertion on the other device.
            if mine
                .iter()
                .chain(&theirs)
                .any(|(id, _)| trial.ask.contains(id))
            {
                continue;
            }
            if let Some(one) = either(Some(&before), &mine, &theirs) {
                self.set(d, &w, one.clone());
                continue;
            }
            // Separate copies may change independently. If both took the
            // same occurrence away they may have moved it differently.
            if before
                .iter()
                .any(|p| !mine.contains(p) && !theirs.contains(p))
            {
                continue;
            }
            let mut result: Place = mine
                .iter()
                .filter(|p| !before.contains(p) || theirs.contains(p))
                .cloned()
                .collect();
            result.extend(
                theirs
                    .iter()
                    .filter(|p| !before.contains(p) && !mine.contains(p))
                    .cloned(),
            );
            result.sort();
            self.set(d, &w, result);
        }
    }

    fn faults(&self, s: &State, skip: &BTreeSet<String>) -> Vec<String> {
        let there = places(s);
        let mut out = Vec::new();
        for w in self.words.keys().filter(|w| !skip.contains(*w)) {
            let have = there.get(w).cloned().unwrap_or_default();
            let what = match self.of(w) {
                None => "chose for the writer",
                Some(want) if want == have => continue,
                Some(want) if want.is_empty() => "came back",
                Some(want) if have.len() < want.len() => "lost",
                Some(want) if have.len() > want.len() => "doubled",
                Some(_) => "moved",
            };
            out.push(format!("{what}: {w}"));
        }
        for w in there.keys().filter(|w| !self.words.contains_key(*w)) {
            out.push(format!("from nowhere: {w}"));
        }
        out.extend(twice(s).into_keys().map(|k| format!("two places: {k}")));
        out
    }
}

struct Upload {
    n: usize,
    from: usize,
    bytes: Vec<u8>,
    known: Known,
}

struct Device {
    book: Book,
    known: Known,
    disk: (Vec<u8>, Known),
    drive: Vec<Arc<Upload>>,
    waiting: Vec<Arc<Upload>>,
    screen: Option<(Trial, Arc<Upload>, Pick)>,
}

struct Play {
    devices: Vec<Device>,
    word: usize,
    uploads: usize,
    power_cuts: usize,
    log: Vec<String>,
    faults: BTreeSet<String>,
    quiet: usize,
    asked: usize,
    more: More,
    /// Chapters that were deleted, for each device.
    bin: Vec<Vec<Folder>>,
    /// Words in a chapter that was put back. The other device may have them
    /// elsewhere, and then the writer has asked for them twice.
    back: BTreeSet<String>,
}

pub(super) fn page(file: &str, typst: &str) -> Page {
    let mut out = Page {
        typst: typst.into(),
        ..Page::default()
    };
    out.details.file = file.into();
    out
}

/// Three chapters of two scenes of three paragraphs: `b1x0 b1x1 b1x2 b1x3`.
pub(super) fn first_book() -> Working {
    let mut n = 0;
    let mut out = Working::default();
    for c in 1..=3 {
        let mut scenes = Vec::new();
        for s in 1..=2 {
            let mut words = Words::new();
            for _ in 0..3 {
                n += 1;
                words.push((0..4).map(|i| format!("b{n}x{i}")).collect());
            }
            let mut one = page(&format!("{s:02}-S{c}{s}.md"), "");
            write_words(&mut one, &words);
            scenes.push(one);
        }
        out.folders.push(Folder {
            place: format!("manuscript/{c:02}-C{c}"),
            scenes,
        });
    }
    let wren = page("Wren.md", "keeper lamp");
    out.pages.insert("characters/Wren.md".into(), wren);
    let settings = "title = 1\n\nauthor = 1\n".to_string();
    out.files.insert("project.toml".into(), settings);
    out
}

impl Play {
    fn new(devices: usize, power_cuts: usize, more: More) -> Play {
        let mut book = Book::new();
        book.take_in(&more.first_book(), true).unwrap();
        let mut known = Known::default();
        for (w, at) in places(&book.state()) {
            known.words.insert(w, vec![(at, (0, 0))]);
        }
        let bytes = book.bytes().unwrap();
        let device = || Device {
            book: Book::read(&bytes).unwrap(),
            known: known.clone(),
            disk: (bytes.clone(), known.clone()),
            drive: Vec::new(),
            waiting: Vec::new(),
            screen: None,
        };
        Play {
            devices: (0..devices).map(|_| device()).collect(),
            word: 0,
            uploads: 0,
            power_cuts,
            log: Vec::new(),
            faults: BTreeSet::new(),
            quiet: 0,
            asked: 0,
            more,
            bin: vec![Vec::new(); 3],
            back: BTreeSet::new(),
        }
    }

    fn fault(&mut self, what: &str, all: Vec<String>) {
        for one in all {
            let kind = one.split(':').next().unwrap_or_default().to_string();
            self.log.push(format!("FAULT {what} {one}"));
            self.faults.insert(format!("{what} {kind}"));
        }
    }

    fn save(&mut self, d: usize) {
        let dev = &mut self.devices[d];
        dev.disk = (dev.book.bytes().unwrap(), dev.known.clone());
    }

    /// One thing a writer does, in the folder.
    fn write(&mut self, d: usize, dice: &mut Dice) {
        let mut w = self.devices[d].book.working();
        let Some(said) = self.change_any(d, &mut w, dice) else {
            return;
        };
        let dev = &mut self.devices[d];
        let before = dev.book.state();
        dev.book.take_in(&w, true).unwrap();
        assert_eq!(dev.book.working().prose(), w.prose(), "{said}");
        let after = dev.book.state();
        dev.known.did(d, &before, &after);
        self.log.push(format!("{d} {said}"));
        let alone = self.devices[d].known.faults(&after, &BTreeSet::new());
        self.fault("alone", alone);
    }

    fn change_any(&mut self, d: usize, w: &mut Working, dice: &mut Dice) -> Option<String> {
        // Without more, the dice fall as they always did.
        if self.more.often > 0 && dice.often(self.more.often) {
            return self.change_richly(d, w, dice);
        }
        self.change(d, w, dice)
    }

    /// A word nobody wrote before.
    fn new_word(&mut self, d: usize) -> String {
        self.word += 1;
        self.more.word(d, self.word)
    }

    fn change(&mut self, d: usize, w: &mut Working, dice: &mut Dice) -> Option<String> {
        let mut new = || self.new_word(d);
        let folders = w.folders.len();
        let f = dice.below(folders);
        let scenes = w.folders.get(f)?.scenes.len();
        let s = dice.below(scenes);
        let mut words = read_words(w.folders[f].scenes.get(s)?);
        let p = dice.below(words.len());
        let g = dice.below(folders);
        let said = match dice.below(100) {
            _ if words.is_empty() => {
                words.push(vec![new(), new()]);
                "begins"
            }
            0..=33 => {
                let at = dice.below(words[p].len() + 1);
                words[p].insert(at, new());
                "types"
            }
            34..=44 => {
                let at = dice.below(words[p].len());
                words[p].remove(at);
                "takes a word out"
            }
            45..=51 => {
                words.insert(p, vec![new(), new(), new()]);
                "adds a paragraph"
            }
            52..=58 => {
                let at = dice.below(words[p].len());
                let rest = words[p].split_off(at);
                words.insert(p + 1, rest);
                "splits a paragraph"
            }
            59..=64 if p > 0 => {
                let rest = words.remove(p);
                words[p - 1].extend(rest);
                "joins two paragraphs"
            }
            65..=69 => {
                let one = words.remove(p);
                words.insert(dice.below(words.len() + 1), one);
                "moves a paragraph"
            }
            70..=73 => {
                words.remove(p);
                "deletes a paragraph"
            }
            // The rest is about more than this scene.
            other => return self.change_more(d, w, dice, (f, s, p, g), other),
        };
        write_words(&mut w.folders[f].scenes[s], &words);
        Some(format!("{said} ({f} {s} {p})"))
    }

    fn change_more(
        &mut self,
        d: usize,
        w: &mut Working,
        dice: &mut Dice,
        (f, s, p, g): (usize, usize, usize, usize),
        what: usize,
    ) -> Option<String> {
        let new = self.new_word(d);
        let said = match what {
            74..=80 => {
                // To any other scene, as cut and paste does.
                let mut words = read_words(&w.folders[f].scenes[s]);
                let one = words.remove(p);
                write_words(&mut w.folders[f].scenes[s], &words);
                let to = &mut w.folders[g].scenes;
                let t = dice.below(to.len());
                let to = to.get_mut(t)?;
                let mut there = read_words(to);
                there.insert(dice.below(there.len() + 1), one);
                write_words(to, &there);
                "carries a paragraph"
            }
            81..=84 => {
                let mut page = w.folders[f].scenes.remove(s);
                page.details.file = format!("{:02}-M{new}.md", dice.below(9));
                w.folders[g].scenes.push(page);
                by_name(&mut w.folders[g].scenes);
                "moves a scene"
            }
            85..=87 => {
                w.folders[f].scenes.remove(s);
                "deletes a scene"
            }
            88..=90 => {
                let scenes = &mut w.folders[f].scenes;
                if scenes.iter().any(|p| p.details.file == "09-New.md") {
                    return None;
                }
                scenes.push(page("09-New.md", &new));
                by_name(scenes);
                "adds a scene"
            }
            91..=92 => {
                w.folders[f].place = format!("manuscript/{:02}-{new}", dice.below(9));
                w.folders
                    .sort_by(|a, b| crate::working::in_order(&a.place, &b.place));
                "renames a chapter"
            }
            93..=94 => {
                w.folders[f].scenes[s].details.front = Some(format!("---\nt: {new}\n---\n\n"));
                "changes a title"
            }
            95 => {
                w.folders.remove(f);
                "deletes a chapter"
            }
            96..=97 => {
                let line = dice.below(2);
                let now = w.files.get("project.toml")?;
                let mut lines: Vec<String> = now.split("\n\n").map(String::from).collect();
                *lines.get_mut(line)? = format!("{} = \"{new}\"", ["title", "author"][line]);
                w.files.insert("project.toml".into(), lines.join("\n\n"));
                "changes a setting"
            }
            _ => return None,
        };
        Some(format!("{said} ({f} {s} {p} {g})"))
    }

    fn upload(&mut self, d: usize) {
        self.save(d);
        self.uploads += 1;
        let dev = &mut self.devices[d];
        dev.drive.push(Arc::new(Upload {
            n: self.uploads,
            from: d,
            bytes: dev.disk.0.clone(),
            known: dev.known.clone(),
        }));
        self.log.push(format!("{d} uploads {}", self.uploads));
    }

    fn download(&mut self, d: usize, from: usize, old: usize) {
        let there = &self.devices[from].drive;
        let Some(last) = there.len().checked_sub(1) else {
            return;
        };
        let file = there[last - old.min(last)].clone();
        let waiting = &mut self.devices[d].waiting;
        // Only the newest of each device waits.
        if waiting.iter().any(|w| w.from == from && w.n >= file.n) {
            return;
        }
        waiting.retain(|w| w.from != from);
        self.log.push(format!("{d} downloads {}", file.n));
        waiting.push(file);
    }

    fn power_cut(&mut self, d: usize, dice: &mut Dice) -> bool {
        if !dice.often(self.power_cuts) {
            return false;
        }
        let dev = &mut self.devices[d];
        dev.book = Book::read(&dev.disk.0).unwrap();
        dev.known = dev.disk.1.clone();
        dev.screen = None;
        self.log.push(format!("{d} loses power"));
        true
    }

    /// Take everything that needs no question.
    fn take(&mut self, d: usize, dice: &mut Dice) {
        let mut i = 0;
        while i < self.devices[d].waiting.len() {
            let file = self.devices[d].waiting[i].clone();
            let trial = match self.devices[d].book.judge(&file.bytes).unwrap() {
                Judged::Old => {
                    self.devices[d].waiting.remove(i);
                    continue;
                }
                Judged::Asks(_) => {
                    i += 1;
                    continue;
                }
                Judged::Fits(trial) => trial,
            };
            let (mine, theirs) = (trial.mine.clone(), trial.theirs.clone());
            let mut known = self.devices[d].known.with(&file.known);
            known.reconcile(&trial, d);
            self.devices[d].book.accept(trial).unwrap();
            if self.power_cut(d, dice) {
                return;
            }
            let dev = &mut self.devices[d];
            dev.known = known;
            let s = dev.book.state();
            let mut faults = dev.known.faults(&s, &BTreeSet::new());
            faults.extend(out_of_order(&s, &mine, &theirs));
            faults.extend(two_of_a_name(&dev.book));
            dev.waiting.remove(i);
            self.log.push(format!("{d} takes {}", file.n));
            self.fault("unasked", faults);
            self.quiet += 1;
            self.save(d);
            i = 0;
        }
    }

    fn look(&mut self, d: usize, dice: &mut Dice) {
        let dev = &mut self.devices[d];
        for file in dev.waiting.clone() {
            if let Judged::Asks(trial) = dev.book.judge(&file.bytes).unwrap() {
                let pick = [Pick::Mine, Pick::Theirs, Pick::Both][dice.below(3)];
                let line = format!("{d} is asked about {:?} of {}", trial.ask, file.n);
                self.log.push(line);
                dev.screen = Some((trial, file, pick));
                return;
            }
        }
    }

    fn answer(&mut self, d: usize, dice: &mut Dice) {
        let dev = &mut self.devices[d];
        let Some((trial, file, pick)) = dev.screen.take() else {
            return;
        };
        if !dev.waiting.iter().any(|w| w.n == file.n) {
            return;
        }
        if !dev.book.answer_with(&trial, pick).unwrap() {
            self.log.push(format!("{d} is shown it again"));
            return;
        }
        if self.power_cut(d, dice) {
            return;
        }
        let dev = &mut self.devices[d];
        let s = dev.book.state();
        let mut known = dev.known.with(&file.known);
        known.reconcile(&trial, d);
        let mut faults = two_of_a_name(&dev.book);
        faults.extend(check_answer(&trial, pick, &s, &mut known, d));
        let twice = |f: &str| f.strip_prefix("doubled: ").map(String::from);
        faults.retain(|f| twice(f).is_none_or(|w| !self.back.contains(&w)));
        dev.known = known;
        dev.waiting.retain(|w| w.n != file.n);
        self.log.push(format!("{d} answers {pick:?}"));
        self.fault("answered", faults);
        self.asked += 1;
        self.save(d);
    }

    fn forget(&mut self, d: usize) {
        let dev = &mut self.devices[d];
        if !dev.waiting.is_empty() || dev.screen.is_some() {
            return;
        }
        dev.book = dev.book.without_past().unwrap();
        self.log.push(format!("{d} forgets the history"));
        self.save(d);
    }

    /// Shorten the history to what every device has taken in.
    fn trim(&mut self, d: usize) {
        let dev = &self.devices[d];
        if !dev.waiting.is_empty() || dev.screen.is_some() {
            return;
        }
        let mut kept = dev.book.version();
        for other in &self.devices {
            let Some(last) = other.drive.last() else {
                return;
            };
            let last = Book::read(&last.bytes).unwrap();
            let here = within(&last.version(), &dev.book.version());
            if last.number() != dev.book.number() || !here {
                return;
            }
            kept = shared(&kept, &last.version());
        }
        let short = dev.book.trimmed(&kept).unwrap();
        assert_eq!(short.state(), dev.book.state());
        self.devices[d].book = short;
        self.log.push(format!("{d} shortens the history"));
        self.save(d);
    }

    /// Everybody syncs and answers until nothing is left.
    fn settle(&mut self, dice: &mut Dice) {
        self.power_cuts = 0;
        let n = self.devices.len();
        for _ in 0..25 {
            for d in 0..n {
                self.upload(d);
                for e in (0..n).filter(|e| *e != d) {
                    self.download(e, d, 0);
                    self.take(e, dice);
                    for _ in 0..n {
                        self.look(e, dice);
                        self.answer(e, dice);
                        self.take(e, dice);
                    }
                }
            }
            let first = &self.devices[0].book;
            let same = self.devices.iter().all(|d| {
                d.waiting.is_empty()
                    && d.book.number() == first.number()
                    && d.book.version() == first.version()
            });
            if same {
                let s = first.state();
                let mut known = self.devices[0].known.clone();
                let mut faults = Vec::new();
                for d in &self.devices[1..] {
                    if d.book.state() != s {
                        faults.push("the devices differ".into());
                    }
                    known = known.with(&d.known);
                }
                faults.extend(known.faults(&s, &BTreeSet::new()));
                self.fault("in the end", faults);
                return;
            }
        }
        self.fault("in the end", vec!["never settled".into()]);
    }
}

/// An answer changes only what was on the screen, and takes no words away
/// that both still had.
fn check_answer(t: &Trial, pick: Pick, s: &State, known: &mut Known, d: usize) -> Vec<String> {
    let only = |s: &State| {
        let mut s = s.clone();
        s.texts.retain(|id, _| t.ask.contains(id));
        places(&s)
    };
    let (mine, theirs, now) = (places(&t.mine), places(&t.theirs), places(s));
    let mut shown: BTreeSet<String> = only(&t.mine).into_keys().collect();
    shown.extend(only(&t.theirs).into_keys());
    let mut faults = known.faults(s, &shown);
    let mut kept_after_deletion = BTreeSet::new();
    if pick == Pick::Both {
        // A draft may show two versions of one paragraph.
        faults.retain(|f| !f.starts_with("two places"));
        // A chapter deletion supersedes unchanged word locations in Known.
        // Both still promises the edited chapter from the other device.
        for id in &t.ask {
            let live = |state: &State| state.texts.get(id).is_some_and(|text| !text.gone);
            if live(&t.mine) == live(&t.theirs) {
                continue;
            }
            let side = if live(&t.mine) { &t.mine } else { &t.theirs };
            if t.base.as_ref().is_none_or(|base| {
                !live(base) || same_words(side.texts.get(id), base.texts.get(id))
            }) {
                continue;
            }
            if !live(s) {
                faults.push(format!("edited text missing from the draft: {id}"));
            }
            kept_after_deletion.insert(id);
        }
    }
    for w in &shown {
        let have = now.get(w).map_or(0, Vec::len);
        let both = mine.contains_key(w) && theirs.contains_key(w);
        if both && have == 0 {
            faults.push(format!("both had it: {w}"));
        }
        let most = [&mine, &theirs].map(|s| s.get(w).map_or(0, Vec::len));
        if have > most[0].max(most[1]) && pick != Pick::Both {
            // A fragment of fewer than six words is deliberately not
            // recognised as a move. Both original places may survive
            // when just one was in the question. Never allow a new place.
            let separate = most == [1, 1]
                && have == 2
                && mine[w][0] != theirs[w][0]
                && now[w].contains(&mine[w][0])
                && now[w].contains(&theirs[w][0])
                && t.ask.contains(&mine[w][0].0) != t.ask.contains(&theirs[w][0].0)
                && shown
                    .iter()
                    .filter(|v| mine.get(*v) == mine.get(w) && theirs.get(*v) == theirs.get(w))
                    .count()
                    < 6;
            if !separate {
                faults.push(format!("doubled: {w}"));
            }
        }
        let wanted = known.of(w).is_some_and(|p| !p.is_empty());
        let kept = [&mine, &theirs].iter().any(|side| {
            side.get(w).is_some_and(|places| {
                places
                    .iter()
                    .any(|(id, _)| kept_after_deletion.contains(id))
            })
        });
        if have == 0 && (wanted || kept) && pick == Pick::Both {
            faults.push(format!("missing from the draft: {w}"));
        }
    }
    // One side's version is that side's, whichever words the two share.
    let side = match pick {
        Pick::Mine => Some(&t.mine),
        Pick::Theirs => Some(&t.theirs),
        Pick::Both => None,
    };
    if let Some(side) = side {
        let (took, want) = (only(s), only(side));
        let other = shown.iter().filter(|w| took.get(*w) != want.get(*w));
        faults.extend(other.map(|w| format!("not the version that was picked: {w}")));
    }
    known.clock[d] += 1;
    for w in &shown {
        let at = now.get(w).cloned().unwrap_or_default();
        if mine.get(w) != theirs.get(w) || known.of(w) != Some(at.clone()) {
            known.set(d, w, at);
        }
    }
    faults
}

#[test]
fn r6_the_simulation_rejects_losing_an_edited_chapter_to_deletion() {
    let mut original = first_book();
    original.folders.truncate(1);
    original.folders[0].scenes.truncate(1);
    original.folders[0].scenes[0].typst = "Lantern river stone".into();
    let mut book = Book::new();
    book.take_in(&original, true).unwrap();
    let base = book.state();
    let bytes = book.bytes().unwrap();
    let mut gone = Book::read(&bytes).unwrap();
    let mut edited = Book::read(&bytes).unwrap();
    let mut changed = original.clone();
    original.folders.clear();
    gone.take_in(&original, true).unwrap();
    changed.folders[0].scenes[0].typst = "Lantern stone".into();
    edited.take_in(&changed, true).unwrap();

    let mut before = Known::default();
    before.did(0, &State::default(), &base);
    let mut left = before.clone();
    let mut right = before;
    left.did(1, &base, &gone.state());
    right.did(2, &base, &edited.state());
    let known = left.with(&right);

    for (mine, theirs) in [(&gone, &edited), (&edited, &gone)] {
        let Judged::Asks(trial) = mine.judge(&theirs.bytes().unwrap()).unwrap() else {
            panic!("the edit and deletion should be shown together");
        };
        let mut result = Book::read(&mine.bytes().unwrap()).unwrap();
        let Judged::Asks(question) = result.judge(&theirs.bytes().unwrap()).unwrap() else {
            panic!("the reloaded book should ask the same question");
        };
        assert!(result.answer_with(&question, Pick::Both).unwrap());
        assert!(
            check_answer(&trial, Pick::Both, &result.state(), &mut known.clone(), 0).is_empty()
        );
        let faults = check_answer(&trial, Pick::Both, &gone.state(), &mut known.clone(), 0);
        assert!(
            !faults.is_empty(),
            "the checker accepted the deleted chapter"
        );
    }
}

fn two_of_a_name(book: &Book) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for f in &book.working().folders {
        if !seen.insert(f.place.to_lowercase()) {
            out.push(format!("two chapters in one folder: {}", f.place));
        }
        for p in &f.scenes {
            let at = format!("{}/{}", f.place, p.details.file).to_lowercase();
            if !seen.insert(at) {
                out.push(format!("two scenes in one file: {}", p.details.file));
            }
        }
    }
    out
}

/// Merged without asking, both the paragraphs and the words in them are in the
/// order that one of the devices had.
fn out_of_order(s: &State, mine: &State, theirs: &State) -> Vec<String> {
    fn fits(a: &[String], of: &[String]) -> bool {
        let kept = a.iter().filter(|x| of.contains(x));
        kept.eq(of.iter().filter(|x| a.contains(x)))
    }
    let list = |w: &str| -> Vec<String> { list(w).map(String::from).collect() };
    let mut out = Vec::new();
    for (id, t) in s.texts.iter().filter(|(_, t)| !t.gone) {
        let sides = [mine, theirs].into_iter().filter_map(|s| s.texts.get(id));
        let sides: Vec<&Text> = sides.collect();
        if sides.iter().any(|x| x.typst == t.typst) {
            continue;
        }
        if !sides.iter().any(|x| fits(&t.ids, &x.ids)) {
            out.push(format!("order of paragraphs: {id}"));
        }
        for (pid, words) in t.ids.iter().zip(parts(t).1) {
            for x in &sides {
                let there = x.ids.iter().zip(parts(x).1).find(|(i, _)| *i == pid);
                if there.is_some_and(|(_, w)| !fits(&list(&words), &list(&w))) {
                    out.push(format!("order of words: {words}"));
                }
            }
        }
    }
    out
}

#[derive(Debug, Clone, Copy)]
enum Act {
    Write(usize),
    Upload(usize),
    Download(usize, usize, usize),
    Look(usize),
    Answer(usize),
    Save(usize),
    Trim(usize),
    Forget(usize),
}

#[derive(Clone, Copy)]
struct Shape {
    devices: usize,
    steps: usize,
    /// How often in 100 a device loses power before it saved a merge.
    power_cuts: usize,
    /// How often in 100 a rare act is this one, and not just a save.
    trims: usize,
    forgets: usize,
    more: More,
}

fn script(k: Shape, seed: u64) -> Vec<(Act, u64)> {
    let mut dice = Dice(seed);
    let mut one = || {
        let d = dice.below(k.devices);
        let act = match dice.below(100) {
            0..=54 => Act::Write(d),
            55..=66 => Act::Upload(d),
            67..=83 => {
                let from = (d + 1 + dice.below(k.devices - 1)) % k.devices;
                let old = if dice.often(20) { 1 + dice.below(3) } else { 0 };
                Act::Download(d, from, old)
            }
            84..=89 => Act::Look(d),
            90..=95 => Act::Answer(d),
            _ if dice.often(k.trims) => Act::Trim(d),
            _ if dice.often(k.forgets) => Act::Forget(d),
            _ => Act::Save(d),
        };
        (act, dice.next())
    };
    (0..k.steps).map(|_| one()).collect()
}

fn play(k: Shape, acts: &[(Act, u64)], seed: u64) -> Play {
    let mut p = Play::new(k.devices, k.power_cuts, k.more);
    for &(act, seed) in acts {
        let dice = &mut Dice(seed);
        match act {
            Act::Write(d) => p.write(d, dice),
            Act::Upload(d) => p.upload(d),
            Act::Download(d, from, old) => {
                p.download(d, from, old);
                p.take(d, dice);
            }
            Act::Look(d) => p.look(d, dice),
            Act::Answer(d) => {
                p.answer(d, dice);
                p.take(d, dice);
            }
            Act::Save(d) => p.save(d),
            Act::Trim(d) => p.trim(d),
            Act::Forget(d) => p.forget(d),
        }
    }
    p.settle(&mut Dice(seed ^ 0x5555));
    p
}

/// Play many, and show the shortest way to a fault if there is one.
/// `WROS_BOOK_RUNS` plays more of them.
fn many(k: Shape, runs: u64) {
    let one = |_: usize, acts: &[(Act, u64)], seed: u64| play(k, acts, seed);
    hunt(runs, |seed| script(k, seed), one);
}

fn number(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

/// `play` also hears which of the four threads it's on.
///
/// `WROS_BOOK_FROM` leaves out so many of the first rounds. With
/// `WROS_BOOK_ALL=1` a fault doesn't end it: every round is played, and each
/// kind of fault is counted and shown once.
fn hunt<A: Clone>(
    runs: u64,
    script: impl Fn(u64) -> Vec<A> + Sync,
    play: impl Fn(usize, &[A], u64) -> Play + Sync,
) {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};
    let runs = number("WROS_BOOK_RUNS").unwrap_or(runs);
    let from = number("WROS_BOOK_FROM").unwrap_or(0);
    let all = number("WROS_BOOK_ALL").is_some();
    let next = AtomicU64::new(from);
    let found = Mutex::new(BTreeMap::new());
    let (quiet, asked) = (AtomicU64::new(0), AtomicU64::new(0));
    let work = |thread: usize| {
        loop {
            let n = next.fetch_add(1, Ordering::Relaxed);
            if n >= runs || !all && found.lock().unwrap().len() >= 3 {
                return;
            }
            let seed = n * 7919 + 1;
            let p = play(thread, &script(seed), seed);
            quiet.fetch_add(p.quiet as u64, Ordering::Relaxed);
            asked.fetch_add(p.asked as u64, Ordering::Relaxed);
            if !p.faults.is_empty() {
                found.lock().unwrap().insert(seed, p.faults);
            }
        }
    };
    let work = &work;
    std::thread::scope(|s| {
        for thread in 0..4 {
            s.spawn(move || work(thread));
        }
    });
    let found: BTreeMap<u64, BTreeSet<String>> = found.into_inner().unwrap();
    if found.is_empty() {
        // Tests that never merge, or never ask, would prove nothing.
        let (quiet, asked) = (quiet.into_inner(), asked.into_inner());
        let played = runs.saturating_sub(from);
        assert!(quiet > played && asked > played / 2, "{quiet} {asked}");
        return;
    }
    // Each kind of fault, and the rounds that have it.
    let mut kinds: BTreeMap<&String, Vec<u64>> = BTreeMap::new();
    for (seed, faults) in &found {
        for fault in faults {
            kinds.entry(fault).or_default().push(*seed);
        }
    }
    let mut said = format!("{} of the rounds {from}..{runs} have a fault", found.len());
    for (want, seeds) in kinds.iter().take(if all { 9 } else { 1 }) {
        let seed = seeds[0];
        // The IDs in a book are random, so a round can end well one time and
        // badly the next.
        let shows = |acts: &[A], tries: usize| {
            let mut plays = (0..tries).map(|_| play(0, acts, seed));
            plays.find(|p| p.faults.contains(*want))
        };
        let mut acts = script(seed);
        let mut chunk = acts.len() / 2;
        while chunk > 0 {
            let mut i = 0;
            while i < acts.len() {
                let mut less = acts.clone();
                less.drain(i..(i + chunk).min(acts.len()));
                if shows(&less, 3).is_some() {
                    acts = less;
                } else {
                    i += chunk;
                }
            }
            chunk /= 2;
        }
        let often = (0..20).filter(|_| shows(&acts, 1).is_some()).count();
        let log = shows(&acts, 200).map_or("not seen again".into(), |p| p.log.join("\n"));
        let some: Vec<_> = seeds.iter().take(20).collect();
        let all = &found[&seed];
        said += &format!("\n\nseed {seed}, {want}, of {all:?}:\n{log}\n");
        said += &format!("These steps show it {often} of 20 times.\n");
        said += &format!("{want}: {} rounds, seeds {some:?}", seeds.len());
    }
    panic!("{said}");
}

const TWO: Shape = Shape {
    devices: 2,
    steps: 60,
    power_cuts: 0,
    trims: 0,
    forgets: 0,
    more: More::NONE,
};

#[test]
fn two_devices_lose_nothing_and_never_choose_alone() {
    many(TWO, 150);
}

#[test]
fn three_devices_lose_nothing_and_never_choose_alone() {
    let three = Shape {
        devices: 3,
        steps: 90,
        ..TWO
    };
    many(three, 80);
}

#[test]
fn power_cuts_and_shortened_histories_lose_nothing() {
    let cut = Shape {
        power_cuts: 15,
        trims: 60,
        ..TWO
    };
    many(cut, 120);
}

#[test]
fn a_forgotten_history_loses_no_words() {
    many(Shape { forgets: 50, ..TWO }, 120);
}

fn check_replay(seed: u64, mut play: impl FnMut() -> Play) {
    // Sample fresh book IDs as often as hunt does when reporting reproduction rates.
    for attempt in 1..=20 {
        let p = play();
        assert!(
            p.faults.is_empty(),
            "{seed}, attempt {attempt}: {:?}",
            p.log
        );
    }
}

#[test]
fn shared_words_survive_three_devices() {
    let k = Shape {
        devices: 3,
        steps: 90,
        ..TWO
    };
    for seed in [10975735, 16867471, 27328470, 27803610] {
        let acts = script(k, seed);
        check_replay(seed, || play(k, &acts, seed));
    }
}
