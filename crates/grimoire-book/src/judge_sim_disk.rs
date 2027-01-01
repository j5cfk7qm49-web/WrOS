//! The same laptops with real folders and book files on a disk: one that is
//! full in the middle of a save, power that goes while another laptop's words
//! are written out, and clocks that are a day wrong.

use super::more::{More, Rich};
use super::*;
use crate::store::{BOOK, DIR, Store, from_file, to_file};
use crate::working::Reader;
use std::fs::{self, File};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

const SMALL_DISK: &str = "WROS_SMALL_DISK";
/// A full disk gives and takes whole pages.
const PAGE: u64 = 4096;

struct Laptop {
    root: PathBuf,
    /// Gone after anything went wrong with it, as the app does.
    store: Option<Store>,
    known: Known,
    /// What the book said when `known` was last right.
    base: State,
    drive: Vec<Arc<Upload>>,
    /// How many days its clock is off.
    days: u64,
}

struct Desk {
    p: Play,
    laptops: Vec<Laptop>,
    /// A disk so small that it can be filled up. It has nothing else on it.
    small: Option<PathBuf>,
    /// Seconds since it began.
    time: u64,
    full: usize,
    _dir: tempfile::TempDir,
}

#[derive(Debug, Clone, Copy)]
enum Do {
    Write(usize),
    TakeIn(usize),
    Upload(usize),
    Merge(usize, usize),
    PutTogether(usize),
    Restart(usize),
    SetClock(usize),
}

fn script(seed: u64) -> Vec<(Do, u64)> {
    let mut dice = Dice(seed);
    let mut one = || {
        let d = dice.below(2);
        let what = match dice.below(100) {
            0..=39 => Do::Write(d),
            40..=54 => Do::TakeIn(d),
            55..=69 => Do::Upload(d),
            70..=87 => Do::Merge(d, 1 - d),
            88..=91 => Do::PutTogether(d),
            92..=95 => Do::Restart(d),
            _ => Do::SetClock(d),
        };
        (what, dice.next())
    };
    (0..40).map(|_| one()).collect()
}

fn read(root: &Path) -> Working {
    Reader::default().read(root).unwrap()
}

/// Every file with words in it, letter for letter.
fn all_files(w: &Working) -> BTreeMap<String, String> {
    let mut out = w.files.clone();
    out.extend(w.prose().into_iter().map(|(at, p)| (at, p.raw())));
    out
}

/// Its chapters. When the last one is deleted, the empty `manuscript` counts as
/// one for a while. It holds nothing.
fn folders(w: &Working) -> BTreeSet<String> {
    let all = w.folders.iter().map(|f| f.place.clone());
    all.filter(|at| at != "manuscript").collect()
}

fn write(path: &Path, text: Option<&str>) -> Result<()> {
    match text {
        Some(text) => {
            fs::create_dir_all(path.parent().unwrap())?;
            grimoire_core::atomic::write(path, text.as_bytes())
        }
        None => Ok(fs::remove_file(path)?),
    }
}

/// Fill a disk up, but for some pages.
fn fill(disk: &Path, left: u64) {
    let mut file = File::create(disk.join("full")).unwrap();
    let mut size = 0;
    let piece = vec![1; 64 * PAGE as usize];
    loop {
        match file.write(&piece) {
            Ok(n) if n > 0 => size += n as u64,
            _ => break,
        }
    }
    file.set_len(size.saturating_sub(left * PAGE)).unwrap();
}

impl Desk {
    fn new(small: Option<PathBuf>) -> Desk {
        let more = More {
            often: 25,
            kinds: &[
                Rich::SplitsAScene,
                Rich::JoinsTwoScenes,
                Rich::NumbersTheScenes,
                Rich::CarriesAPassage,
                Rich::RenamesAChapter,
                Rich::DeletesAChapter,
            ],
            ..More::NONE
        };
        let dir = match &small {
            Some(disk) => tempfile::tempdir_in(disk).unwrap(),
            None => tempfile::tempdir().unwrap(),
        };
        let mut out = Desk {
            p: Play::new(0, 0, more),
            laptops: Vec::new(),
            small,
            time: 0,
            full: 0,
            _dir: dir,
        };
        let root = |n: usize| out._dir.path().join(format!("{n}/The Lamp"));
        let roots = [root(0), root(1)];
        for root in roots {
            fs::create_dir_all(root.join(DIR)).unwrap();
            let store = match out.laptops.first() {
                None => {
                    out.put(&root, &Working::default(), &first_book(), 0);
                    Store::create(&root).unwrap()
                }
                Some(first) => {
                    let book = &first.store.as_ref().unwrap().book;
                    fs::write(root.join(DIR).join(BOOK), to_file(book).unwrap()).unwrap();
                    let mut store = Store::open(&root).unwrap();
                    store.write_out(write).unwrap();
                    store
                }
            };
            let base = store.book.state();
            let mut known = Known::default();
            for (w, at) in places(&base) {
                known.words.insert(w, vec![(at, (0, 0))]);
            }
            out.laptops.push(Laptop {
                root,
                store: Some(store),
                known,
                base,
                drive: Vec::new(),
                days: 1,
            });
        }
        out
    }

    /// What the app does when a writer changed something. Its files say when,
    /// going by a clock that may be wrong.
    fn put(&mut self, root: &Path, was: &Working, now: &Working, days: u64) {
        let (old, new) = (all_files(was), all_files(now));
        for at in folders(now) {
            fs::create_dir_all(root.join(at)).unwrap();
        }
        for (at, text) in new.iter().filter(|(at, text)| old.get(*at) != Some(text)) {
            let path = root.join(at);
            write(&path, Some(text)).unwrap();
            self.time += 1;
            // Long enough ago to be believed.
            let day = Duration::from_secs(24 * 60 * 60);
            let begin = SystemTime::now() - 5 * day;
            let time = begin + day * days as u32 + Duration::from_secs(self.time);
            let file = File::options().write(true).open(&path).unwrap();
            file.set_modified(time).unwrap();
        }
        for at in old.keys().filter(|at| !new.contains_key(*at)) {
            fs::remove_file(root.join(at)).unwrap();
        }
        for at in folders(was).difference(&folders(now)) {
            fs::remove_dir(root.join(at)).unwrap();
        }
    }

    /// Do something with the book file, often on a disk that gets full.
    fn attempt(
        &mut self,
        d: usize,
        dice: &mut Dice,
        what: impl FnOnce(&mut Store) -> Result<()>,
    ) -> bool {
        if self.laptops[d].store.is_none() && !self.open(d) {
            return false;
        }
        let small = self.small.clone().filter(|_| dice.often(40));
        if let Some(disk) = &small {
            fill(disk, dice.below(16) as u64);
        }
        let mut store = self.laptops[d].store.take().unwrap();
        let mut went = what(&mut store);
        if went.is_ok() {
            self.laptops[d].store = Some(store);
        } else {
            drop(store);
            // It's opened again before anything was cleared away.
            if small.is_some() && dice.often(50) {
                let again = Store::open(&self.laptops[d].root);
                went = went.and(again.map(|_| ()));
            }
        }
        if let Some(disk) = &small {
            fs::remove_file(disk.join("full")).unwrap();
        }
        if let Err(e) = &went {
            self.full += 1;
            self.p.log.push(format!("{d} stops: {e:#}"));
        }
        went.is_ok()
    }

    fn open(&mut self, d: usize) -> bool {
        match Store::open(&self.laptops[d].root) {
            Ok(store) => {
                if let Some(notice) = &store.notice {
                    self.p.fault("opened", vec![format!("says: {notice}")]);
                }
                self.laptops[d].store = Some(store);
                true
            }
            Err(e) => {
                self.p.fault("opened", vec![format!("not at all: {e:#}")]);
                false
            }
        }
    }

    /// The book has what the folder has, and `known` says where each word is.
    fn check(&mut self, d: usize, what: &str) {
        let one = &mut self.laptops[d];
        let book = &one.store.as_ref().unwrap().book;
        let (now, there) = (book.state(), read(&one.root));
        let mut faults = Vec::new();
        if all_files(&book.working()) != all_files(&there) {
            faults.push(format!("the folder says something else: {d}"));
        }
        if folders(&book.working()) != folders(&there) {
            faults.push(format!("the folder has other chapters: {d}"));
        }
        faults.extend(one.known.faults(&now, &BTreeSet::new()));
        one.base = now;
        self.p.fault(what, faults);
    }

    /// The book takes in the folder, and if it can't, it does later.
    fn take_in(&mut self, d: usize, dice: &mut Dice) -> bool {
        let before = all_files(&read(&self.laptops[d].root));
        if !self.attempt(d, dice, |s| s.take_in(true).map(drop)) {
            let after = all_files(&read(&self.laptops[d].root));
            if before != after {
                self.p.fault("stopped", vec!["the folder changed: ".into()]);
            }
            if self.laptops[d].store.is_none() && !self.open(d) {
                return false;
            }
            let store = self.laptops[d].store.as_mut().unwrap();
            if let Err(e) = store.take_in(true) {
                self.p.fault("again", vec![format!("not taken in: {e:#}")]);
                self.laptops[d].store = None;
                return false;
            }
        }
        let one = &mut self.laptops[d];
        let now = one.store.as_ref().unwrap().book.state();
        one.known.did(d, &one.base, &now);
        self.check(d, "taken in");
        true
    }

    fn write(&mut self, d: usize, dice: &mut Dice) {
        let root = self.laptops[d].root.clone();
        let was = read(&root);
        let mut now = was.clone();
        let Some(said) = self.p.change_any(d, &mut now, dice) else {
            return;
        };
        self.p.log.push(format!("{d} {said}"));
        self.put(&root, &was, &now, self.laptops[d].days);
        // Now and then there's more before the book hears of it.
        if dice.often(70) {
            self.p.log.push(format!("{d} takes it in"));
            self.take_in(d, dice);
        }
    }

    fn upload(&mut self, d: usize, dice: &mut Dice) {
        if !self.take_in(d, dice) {
            return;
        }
        self.p.uploads += 1;
        let one = &mut self.laptops[d];
        let file = to_file(&one.store.as_ref().unwrap().book).unwrap();
        one.drive.push(Arc::new(Upload {
            n: self.p.uploads,
            from: d,
            bytes: from_file(&file).unwrap().to_vec(),
            known: one.known.clone(),
        }));
        self.p.log.push(format!("{d} uploads {}", self.p.uploads));
    }

    /// Take the newest of the other laptop, answer if it asks, and write it
    /// out. The disk may get full or the power may go at any file.
    fn merge(&mut self, d: usize, from: usize, dice: &mut Dice) {
        let Some(file) = self.laptops[from].drive.last().cloned() else {
            return;
        };
        if !self.take_in(d, dice) {
            return;
        }
        let book = &self.laptops[d].store.as_ref().unwrap().book;
        let judged = book.judge(&file.bytes).unwrap();
        let pick = [Pick::Mine, Pick::Theirs, Pick::Both][dice.below(3)];
        let (trial, asks) = match judged {
            Judged::Old => return,
            Judged::Fits(t) => (t, false),
            Judged::Asks(t) => (t, true),
        };
        let (save_first, stop) = (dice.often(50), dice.often(20).then(|| dice.below(6)));
        let how = if asks { format!("{pick:?}") } else { "".into() };
        self.p.log.push(format!("{d} merges {} {how}", file.n));
        let mut wrote = 0;
        let went = self.attempt(d, dice, |s| {
            if asks {
                assert!(s.book.answer_with(&trial, pick)?);
            } else if let Judged::Fits(t) = s.book.judge(&file.bytes)? {
                s.book.accept(t)?;
            }
            if save_first {
                s.save()?;
            }
            let writer = |path: &Path, text: Option<&str>| {
                wrote += 1;
                if stop == Some(wrote - 1) {
                    bail!("the power went");
                }
                write(path, text)
            };
            s.write_out(writer).map(drop)
        });
        if !went {
            if self.laptops[d].store.is_none() && !self.open(d) {
                return;
            }
            // Whatever the folder says now, the book takes for the writer's own.
            let one = &mut self.laptops[d];
            let store = one.store.as_mut().unwrap();
            let mut faults = Vec::new();
            if all_files(&store.book.working()) != all_files(&read(&one.root)) {
                faults.push("taken for the writer's own: ".to_string());
            }
            if let Err(e) = store.take_in(true) {
                faults.push(format!("not taken in: {e:#}"));
                one.store = None;
            }
            let ends = one.store.is_none();
            self.p.fault("merged", faults);
            if ends {
                return;
            }
        }
        let one = &mut self.laptops[d];
        let book = &one.store.as_ref().unwrap().book;
        let now = book.state();
        let theirs = Book::read(&file.bytes).unwrap().version();
        let mut faults = Vec::new();
        if within(&theirs, &book.version()) {
            let mut known = one.known.with(&file.known);
            known.reconcile(&trial, d);
            if asks {
                faults = check_answer(&trial, pick, &now, &mut known, d);
                self.p.asked += 1;
            } else {
                self.p.quiet += 1;
            }
            faults.extend(two_of_a_name(book));
            one.known = known;
        } else if now != one.base {
            faults.push("half of it is there: ".into());
        } else {
            self.p.log.push(format!("{d} has none of it yet"));
        }
        self.p.fault("merged", faults);
        self.check(d, "written out");
    }

    fn settle(&mut self) {
        self.small = None;
        let dice = &mut Dice(1);
        for _ in 0..12 {
            for d in 0..2 {
                self.merge(d, 1 - d, dice);
                self.upload(d, dice);
            }
        }
        let book = |n: usize| self.laptops[n].store.as_ref().map(|s| &s.book);
        let (Some(a), Some(b)) = (book(0), book(1)) else {
            return;
        };
        let mut faults = Vec::new();
        if a.state() != b.state() {
            faults.push("the laptops differ: ".to_string());
        }
        let known = self.laptops[0].known.with(&self.laptops[1].known);
        faults.extend(known.faults(&a.state(), &BTreeSet::new()));
        self.p.fault("in the end", faults);
    }
}

fn play_on(small: Option<PathBuf>, acts: &[(Do, u64)]) -> Play {
    let mut desk = Desk::new(small);
    for &(act, seed) in acts {
        let dice = &mut Dice(seed);
        match act {
            Do::Write(d) => desk.write(d, dice),
            Do::TakeIn(d) => drop(desk.take_in(d, dice)),
            Do::Upload(d) => desk.upload(d, dice),
            Do::Merge(d, from) => desk.merge(d, from, dice),
            Do::PutTogether(d) => {
                desk.p.log.push(format!("{d} puts the book together"));
                if desk.take_in(d, dice) && !desk.attempt(d, dice, Store::put_together) {
                    desk.take_in(d, dice);
                }
            }
            Do::Restart(d) => {
                desk.laptops[d].store = None;
                desk.p.log.push(format!("{d} starts again"));
                desk.open(d);
            }
            Do::SetClock(d) => {
                desk.laptops[d].days = dice.below(3) as u64;
                desk.p.log.push(format!("{d} has another date"));
            }
        }
    }
    desk.settle();
    desk.p
}

/// The power goes while another laptop's words are written, and the clocks
/// are a day early or late.
#[test]
fn folders_and_their_books_lose_nothing() {
    hunt(60, script, |_, acts, _| play_on(None, acts));
}

/// Every save may find a disk with a few pages left. A disk that small needs
/// Linux to lend one, so this test starts itself again where it has four. Where
/// that isn't allowed there is no full disk, and only the test above counts.
#[test]
fn a_disk_that_gets_full_in_the_middle_of_a_save_loses_nothing() {
    if let Some(disks) = std::env::var_os(SMALL_DISK) {
        let disk = |thread: usize| Some(Path::new(&disks).join(thread.to_string()));
        hunt(60, script, |thread, acts, _| play_on(disk(thread), acts));
        return;
    }
    const LEND: &str = "set -e; top=$1; shift; for n in 0 1 2 3; do mkdir \"$top/$n\"; \
        mount -t tmpfs -o size=2m tmpfs \"$top/$n\"; done; exec \"$@\"";
    let dir = tempfile::tempdir().unwrap();
    let lend = |top: &str| {
        let top = dir.path().join(top);
        fs::create_dir(&top).unwrap();
        let mut out = Command::new("unshare");
        out.args(["-Urm", "sh", "-c", LEND, "sh"]).arg(&top);
        out.env(SMALL_DISK, &top);
        out
    };
    let reason = match lend("try").arg("true").output() {
        Ok(out) if out.status.success() => None,
        Ok(out) => Some(String::from_utf8_lossy(&out.stderr).trim().to_owned()),
        Err(e) => Some(e.to_string()),
    };
    if let Some(reason) = reason {
        use std::io::Write as _;
        let note = format!("The full-disk test needs unshare and tmpfs. {reason}");
        assert!(
            std::env::var_os("WROS_NEED_SMALL_DISK").as_deref() != Some(std::ffi::OsStr::new("1")),
            "{note}"
        );
        // Keep skips visible even with libtest's passing-output capture.
        let _ = writeln!(std::io::stderr().lock(), "Skipped: {note}");
        return;
    }
    let name = "judge::sim::disk::a_disk_that_gets_full_in_the_middle_of_a_save_loses_nothing";
    let mut again = lend("play");
    again.arg(std::env::current_exe().unwrap());
    let out = again
        .args([name, "--exact", "--nocapture"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && said.contains("1 passed"), "{said}");
}

/// Two laptops with the same three scenes.
fn two_laptops(dir: &Path) -> [Store; 2] {
    let (red, blue) = (dir.join("red"), dir.join("blue"));
    for (at, words) in [
        ("01-Wren.md", "Wren lit the lamp in the old tower."),
        ("02-Tide.md", "The tide was early again that night."),
        ("03-Dawn.md", "Nobody saw the sun come up at all."),
    ] {
        write(&red.join(HARBOUR).join(at), Some(words)).unwrap();
    }
    let a = Store::create(&red).unwrap();
    fs::create_dir_all(blue.join(DIR)).unwrap();
    fs::write(blue.join(DIR).join(BOOK), to_file(&a.book).unwrap()).unwrap();
    let mut b = Store::open(&blue).unwrap();
    b.write_out(write).unwrap();
    [a, b]
}

const HARBOUR: &str = "manuscript/01-Harbour";

fn says(store: &Store, words: &str) -> bool {
    let all = all_files(&read(store.root()));
    all.values().any(|text| text.contains(words))
}

/// Take in what the other one has. If it asks, the writer wants both.
fn sync(store: &mut Store, other: &Store) {
    match store.book.judge(&other.book.bytes().unwrap()).unwrap() {
        Judged::Old => return,
        Judged::Fits(t) => store.book.accept(t).unwrap(),
        Judged::Asks(t) => assert!(store.book.answer_with(&t, Pick::Both).unwrap()),
    }
    store.write_out(write).unwrap();
    store.take_in(true).unwrap();
}

/// One laptop deletes the first scene of a chapter, the other one writes in
/// it, and the writer wants both. Then the same again.
#[test]
fn both_twice_in_one_chapter_keeps_both_scenes() {
    let dir = tempfile::tempdir().unwrap();
    let [mut red, mut blue] = two_laptops(dir.path());
    for (at, new) in [("01-Wren.md", "It smoked."), ("02-Tide.md", "It was cold.")] {
        fs::remove_file(red.root().join(HARBOUR).join(at)).unwrap();
        red.take_in(true).unwrap();
        let path = blue.root().join(HARBOUR).join(at);
        let was = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("{was} {new}")).unwrap();
        blue.take_in(true).unwrap();
        sync(&mut red, &blue);
        sync(&mut blue, &red);
        for store in [&red, &blue] {
            assert!(says(
                store,
                "Wren lit the lamp in the old tower. It smoked."
            ));
            assert!(says(store, new), "{new}");
        }
    }
}

/// `Store::save` and `Store::write_out` are two steps, and the power can go
/// between them. The same happens when the disk is too full for the note that
/// `write_out` begins with.
#[test]
fn a_merge_saved_before_it_is_written_out_stays() {
    let dir = tempfile::tempdir().unwrap();
    let [mut red, mut blue] = two_laptops(dir.path());
    let path = blue.root().join(HARBOUR).join("01-Wren.md");
    fs::write(&path, "Wren lit the lamp in the old tower. It smoked.").unwrap();
    blue.take_in(true).unwrap();
    let Judged::Fits(t) = red.book.judge(&blue.book.bytes().unwrap()).unwrap() else {
        panic!("asked");
    };
    red.book.accept(t).unwrap();
    red.save().unwrap();
    // The power goes.
    let root = red.root().to_path_buf();
    drop(red);
    let mut red = Store::open(&root).unwrap();
    red.take_in(true).unwrap();
    assert!(says(&red, "It smoked."), "the laptop that took it lost it");
    sync(&mut blue, &red);
    assert!(
        says(&blue, "It smoked."),
        "the laptop that wrote it lost it"
    );
}

/// Both laptops carry the same scene to the same chapter. On one of them a new
/// scene is written where it was, and a first line for the carried one. The
/// writer wants both. The carried scene's `#scene` line is there twice then,
/// with one ID and one file.
#[test]
fn a_scene_carried_on_both_laptops_stands_there_once() {
    let dir = tempfile::tempdir().unwrap();
    let [mut red, mut blue] = two_laptops(dir.path());
    let quay = "manuscript/02-Quay";
    let tide = "The tide was early again that night.";
    let put = |store: &mut Store, files: &[(String, Option<&str>)]| {
        for (at, words) in files {
            write(&store.root().join(at), *words).unwrap();
        }
        store.take_in(true).unwrap();
    };
    let rope = (
        format!("{quay}/01-Rope.md"),
        Some("The rope was wet and heavy."),
    );
    put(&mut red, &[rope]);
    sync(&mut blue, &red);
    let (from, to) = (
        format!("{HARBOUR}/02-Tide.md"),
        format!("{quay}/02-Tide.md"),
    );
    let carry = [(from, None), (to.clone(), Some(tide))];
    put(&mut red, &carry);
    let fish = format!("{HARBOUR}/02-Fish.md");
    let fish = (fish, Some("Nobody bought the fish."));
    let [gone, here] = carry;
    put(&mut blue, &[gone, here, fish]);
    let more = format!("A storm came first.\n\n{tide}");
    put(&mut blue, &[(to, Some(&more))]);
    sync(&mut red, &blue);
    sync(&mut blue, &red);
    for store in [&red, &blue] {
        assert!(says(store, "A storm came first."));
        let all: String = all_files(&read(store.root())).into_values().collect();
        assert_eq!(all.matches(tide).count(), 1);
        let texts = store.book.state().texts;
        let scenes = texts
            .values()
            .filter(|t| !t.gone)
            .flat_map(|t| t.scenes().1);
        let carried: Vec<_> = scenes.filter(|(_, words)| words.contains(tide)).collect();
        assert_eq!(carried.len(), 1, "{carried:?}");
    }
}

/// A paragraph is carried to another chapter and changed a little on one
/// laptop, while the other one writes in its old chapter. The writer is asked
/// about both chapters, or else it may stand in both.
#[test]
fn a_carried_paragraph_is_known_in_every_script() {
    for (was, now) in [
        (
            "The lamp in the old tower went out in the night and nobody saw it.",
            "The lamp in the old tower went out in the storm and nobody saw it.",
        ),
        (
            "旧塔里的灯在夜里熄灭了，没有人看见，海浪一直拍打着岸边的石头。",
            "旧塔里的灯在风暴中熄灭了，没有人看见，海浪一直拍打着岸边的石头。",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let [mut red, mut blue] = two_laptops(dir.path());
        let from = format!("{HARBOUR}/02-Tide.md");
        let put = |store: &mut Store, at: &str, words: &str| {
            write(&store.root().join(at), Some(words)).unwrap();
        };
        let to = "manuscript/02-Quay/01-Rope.md";
        put(&mut red, &from, &format!("First.\n\n{was}\n\nLast."));
        put(&mut red, to, "The rope was wet.");
        red.take_in(true).unwrap();
        sync(&mut blue, &red);
        put(&mut red, &from, "First.\n\nLast.");
        put(&mut red, to, &format!("The rope was wet.\n\n{now}"));
        red.take_in(true).unwrap();
        put(&mut blue, &from, &format!("First.\n\n{was}\n\nLast words."));
        blue.take_in(true).unwrap();
        let judged = blue.book.judge(&red.book.bytes().unwrap()).unwrap();
        let Judged::Asks(trial) = judged else {
            panic!("not asked: {now}");
        };
        assert_eq!(trial.ask.len(), 2, "{now}");
    }
}

#[test]
fn shared_words_survive_a_join_and_deletion() {
    let acts = script(6469824);
    check_replay(6469824, || play_on(None, &acts));
}

#[test]
fn r5_a_required_full_disk_test_reports_mount_unavailability() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(std::env::current_exe().unwrap())
        .args([
            "judge::sim::disk::a_disk_that_gets_full_in_the_middle_of_a_save_loses_nothing",
            "--exact",
            "--nocapture",
        ])
        .env_remove(SMALL_DISK)
        .env("WROS_NEED_SMALL_DISK", "1")
        .env("PATH", dir.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let why = String::from_utf8_lossy(&out.stderr);
    assert!(why.contains("unshare"), "{why}");
}
