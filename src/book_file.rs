//! The project's book file, kept up by a thread of its own.
//!
//! The app reads and writes the project's folder, as it always has. After a
//! save the thread takes in what the folder says. A turn that was missed (a
//! power loss, a crash) is made up for the next time the project is opened,
//! so only a last sync and closing wait for it, and not for long.

use anyhow::Result;
use grimoire_book::Newer;
use grimoire_book::store::{Busy, Edited, StaleCopy, Store, had_one, is_there};
use grimoire_copy::Trouble;
use grimoire_core::{atomic, history, project};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

/// Saves come every few seconds while somebody types. The book takes several
/// in at once.
const SETTLE: Duration = Duration::from_secs(20);
/// How long closing, and a sync before it, wait for a folder that doesn't
/// answer.
pub(crate) const WAIT: Duration = Duration::from_secs(60);
/// Another project's thread may still be finishing in the same folder.
const TRIES: u32 = 50;

enum Job {
    /// With `true`, the small files too. A [`Turn`] may wait for it.
    TakeIn(bool, Option<Arc<()>>),
    /// A plain copy that was changed outside: into the project, or not.
    Copy(Box<Edited>, bool),
    /// Get a complete copy ready, if the files aren't as they were at the last
    /// one.
    Pack(String, Sender<Pack>),
}

/// A project that's ready to be copied to Drive.
pub(crate) struct Packed {
    pub id: String,
    /// How often its past was forgotten.
    pub number: u64,
    /// How its files were.
    pub stamp: String,
    pub what: grimoire_copy::Project,
    /// Some of the files are made for the copy, and are in here.
    pub made: tempfile::TempDir,
}

/// `None` if there's nothing new.
pub(crate) type Pack = grimoire_copy::Result<Option<Packed>>;

#[derive(Debug)]
pub(crate) enum Note {
    Say(String),
    /// Every plain copy that somebody changed.
    Copies(Vec<Edited>),
}

/// Work of the book's thread that somebody waits for.
#[derive(Clone)]
pub(crate) struct Turn {
    /// The thread drops the other end once it's done, and also when it fails.
    work: Weak<()>,
    until: Instant,
}

impl Turn {
    fn is_open(&self) -> bool {
        self.work.strong_count() > 0
    }

    /// Wait until it's done, or its time is up.
    pub(crate) fn wait(&self) {
        self.wait_unless(&AtomicBool::new(false));
    }

    /// The same, but it ends at once when `stop` is set.
    pub(crate) fn wait_unless(&self, stop: &AtomicBool) {
        while self.is_open() && Instant::now() < self.until && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

pub(crate) struct BookFile {
    jobs: Sender<Job>,
    notes: Receiver<Note>,
    /// Gone once the thread has ended.
    thread: Weak<()>,
    waits: Option<Instant>,
    /// The next turn takes in the small files too.
    files: bool,
    /// What a sync waits for, or waited for.
    asked: Option<Turn>,
    /// Plain copies the writer hasn't decided about yet.
    pub(crate) copies: Vec<Edited>,
}

/// Give a new project its book file. Without one it still works, as an old
/// project does.
pub(crate) fn give(root: &Path) -> Result<()> {
    Store::create(root).map(drop)
}

impl BookFile {
    /// For a project that has a book file.
    pub(crate) fn start(root: &Path) -> Option<Self> {
        if !is_there(root) && !had_one(root) {
            return None;
        }
        let (jobs, work) = mpsc::channel();
        let (say, notes) = mpsc::channel();
        let running = Arc::new(());
        let thread = Arc::downgrade(&running);
        let root = root.to_path_buf();
        std::thread::Builder::new()
            .name("book file".into())
            .spawn(move || {
                keep_up(&root, &work, &say);
                drop(running);
            })
            .ok()?;
        let _ = jobs.send(Job::TakeIn(true, None));
        Some(Self {
            jobs,
            notes,
            thread,
            waits: None,
            files: false,
            asked: None,
            copies: Vec::new(),
        })
    }

    /// Something was saved in the project's folder.
    pub(crate) fn saved(&mut self, now: Instant) {
        self.waits.get_or_insert(now + SETTLE);
    }

    /// A sync changed something in the project's folder, maybe a small file.
    pub(crate) fn synced(&mut self, now: Instant) {
        self.files = true;
        self.saved(now);
    }

    /// Something to tell the writer, if there is.
    pub(crate) fn tick(&mut self, now: Instant) -> Option<String> {
        if self.waits.is_some_and(|due| now >= due) {
            self.waits = None;
            let files = std::mem::take(&mut self.files);
            let _ = self.jobs.send(Job::TakeIn(files, None));
        }
        match self.notes.try_recv().ok()? {
            Note::Say(what) => Some(what),
            Note::Copies(all) => {
                let new = all.iter().any(|e| !self.copies.contains(e));
                self.copies = all;
                new.then(|| {
                    "A plain copy of this project was changed outside WrOS · Project › This project › Where this project is kept"
                        .to_string()
                })
            }
        }
    }

    /// The writer decided about a changed copy.
    pub(crate) fn settle(&mut self, edited: Edited, take: bool) {
        self.copies.retain(|e| *e != edited);
        let _ = self.jobs.send(Job::Copy(Box::new(edited), take));
    }

    /// Take in the whole folder now. A last sync waits for this, so that what
    /// goes to Drive is what was written last.
    pub(crate) fn take_in_now(&mut self, wait: Duration) -> Turn {
        let work = Arc::new(());
        let turn = Turn {
            work: Arc::downgrade(&work),
            until: self.until(wait),
        };
        let _ = self.jobs.send(Job::TakeIn(true, Some(work)));
        self.asked = Some(turn.clone());
        turn
    }

    /// Get a complete copy ready, if there's something new since `last`. The
    /// other end is dropped if the book file can't be used.
    pub(crate) fn pack(&self, last: String) -> Receiver<Pack> {
        let (ready, packed) = mpsc::channel();
        let _ = self.jobs.send(Job::Pack(last, ready));
        packed
    }

    /// When to stop waiting. A thread that still owes an answer gets no more
    /// time: a folder that hangs is waited for once, not before the last sync
    /// and again after it.
    fn until(&self, wait: Duration) -> Instant {
        let until = Instant::now() + wait;
        match &self.asked {
            Some(asked) if asked.is_open() => until.min(asked.until),
            _ => until,
        }
    }

    /// The project is being put away. What's queued still runs. Only its last
    /// sync waits for it.
    pub(crate) fn leave(self, wait: Duration) -> Turn {
        let _ = self.jobs.send(Job::TakeIn(true, None));
        Turn {
            work: self.thread.clone(),
            until: self.until(wait),
        }
    }

    /// The app is closing. A folder that doesn't answer isn't waited for: the
    /// next opening takes in what's missing. Says whether the thread has ended.
    pub(crate) fn finish(self, wait: Duration) -> bool {
        let turn = self.leave(wait);
        turn.wait();
        !turn.is_open()
    }
}

fn keep_up(root: &Path, work: &Receiver<Job>, say: &Sender<Note>) {
    let mut store: Option<Store> = None;
    let mut told: Option<String> = None;
    let mut asked: Vec<Edited> = Vec::new();
    while let Ok(job) = work.recv() {
        let answered = match &job {
            Job::Copy(edited, _) => Some(edited.file.clone()),
            Job::TakeIn(..) | Job::Pack(..) => None,
        };
        let result = one(root, &mut store, job, say).and_then(|()| {
            let copies = match &store {
                Some(store) => store.edited_copies()?,
                None => Vec::new(),
            };
            if copies != asked {
                let _ = say.send(Note::Copies(copies.clone()));
                asked = copies;
            }
            Ok(())
        });
        let failed = result.is_err();
        match result {
            Ok(()) => told = None,
            // The other window's thread takes in what this one saves.
            Err(e) if e.is::<Busy>() => {
                if let Some(file) = &answered {
                    let _ = say.send(Note::Say(format!(
                        "{file} is as it was: another WrOS window has this project's book file. Close it and answer again."
                    )));
                }
            }
            Err(e) if e.is::<StaleCopy>() => {
                if let Some(store) = &store
                    && let Ok(copies) = store.edited_copies()
                {
                    asked = copies;
                }
                let _ = say.send(Note::Say(e.to_string()));
            }
            Err(e) => {
                // What it has in mind may be half of something. The disk isn't.
                store = None;
                let why = format!("{e:#}");
                if told.as_ref() != Some(&why) {
                    let _ = say.send(Note::Say(format!(
                        "The project's book file is behind: {why}. Your words are saved in the project's folder."
                    )));
                    told = Some(why);
                }
            }
        }
        if failed && answered.is_some() {
            // The copy is still there, so the question is too.
            let _ = say.send(Note::Copies(asked.clone()));
        }
    }
}

fn open(root: &Path) -> Result<Store> {
    let once = || {
        if had_one(root) {
            Store::create(root)
        } else {
            Store::open(root)
        }
    };
    for _ in 1..TRIES {
        match once() {
            Err(e) if e.is::<Busy>() => std::thread::sleep(Duration::from_millis(100)),
            other => return other,
        }
    }
    once()
}

/// Forget what the project said before. Its thread has to have ended.
pub(crate) fn forget(root: &Path, keep_drafts: bool) -> Result<()> {
    let mut store = open(root)?;
    store.take_in(true)?;
    store.forget(keep_drafts)
}

fn one(root: &Path, slot: &mut Option<Store>, job: Job, say: &Sender<Note>) -> Result<()> {
    if slot.is_none() {
        let mut store = open(root)?;
        if let Some(notice) = store.notice.take() {
            let _ = say.send(Note::Say(notice));
        }
        *slot = Some(store);
    }
    let Some(store) = slot else { return Ok(()) };
    match job {
        Job::TakeIn(files, waited_for) => {
            store.take_in(files)?;
            drop(waited_for);
            Ok(())
        }
        Job::Pack(last, ready) => {
            let _ = ready.send(pack(store, &last)?);
            Ok(())
        }
        Job::Copy(edited, false) => {
            store.leave_copy(&edited)?;
            let _ = say.send(Note::Say(format!(
                "Left {} out · it's kept beside the new copy",
                edited.file
            )));
            Ok(())
        }
        Job::Copy(edited, true) => {
            // The small files too: what the book doesn't know yet would be put
            // back to what they said before.
            store.take_in(true)?;
            let wrote =
                store.take_copy_checked(&edited, |path, text, old| put(root, path, text, old))?;
            let _ = say.send(Note::Say(format!(
                "Took in {} · {} file{} changed, and what they said is in their history",
                edited.file,
                wrote.len(),
                if wrote.len() == 1 { "" } else { "s" }
            )));
            Ok(())
        }
    }
}

/// Before anything is read, so that what's written meanwhile is new next time.
fn pack(store: &mut Store, last: &str) -> Result<Pack> {
    let stamp = grimoire_copy::stamp(store.root());
    if stamp == last {
        return Ok(Ok(None));
    }
    store.take_in(true)?;
    let made = tempfile::tempdir()?;
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    Ok(
        grimoire_copy::project(store, made.path(), &today).map(|what| {
            Some(Packed {
                id: store.book.project(),
                number: store.book.number().0,
                stamp,
                what,
                made,
            })
        }),
    )
}

/// Get a project ready that isn't open here. `None` if another window has it.
pub(crate) fn pack_closed(root: &Path, last: &str) -> Option<Pack> {
    let here = |e: anyhow::Error| Trouble::Here(format!("{e:#}"));
    if !last.is_empty() && grimoire_copy::stamp(root) == last {
        return Some(Ok(None));
    }
    let store = if had_one(root) {
        Store::create(root)
    } else {
        Store::open(root)
    };
    match store {
        Ok(mut store) => Some(pack(&mut store, last).unwrap_or_else(|e| Err(here(e)))),
        Err(e) if e.is::<Busy>() => None,
        Err(e) if e.is::<Newer>() => Some(Err(Trouble::Newer)),
        Err(e) => Some(Err(here(e))),
    }
}

/// Change a file of the project for words that came from elsewhere. What it
/// said goes into its history first, and a scene that goes, goes to the Trash.
fn put(root: &Path, path: &Path, text: Option<&str>, old: Option<&str>) -> Result<()> {
    use grimoire_core::sync::{Fingerprint, SaveOutcome, save_regular_guarded};

    if path.extension().is_some_and(|e| e == "md")
        && let Some(old) = old
    {
        history::snapshot(root, path, old, None)?;
    }
    #[cfg(test)]
    tests::BEFORE_PUT.with(|hook| {
        if let Some(run) = hook.take() {
            run(path);
        }
    });
    let (_held, file) = grimoire_core::book_copy::pin_project_file(root, path, text.is_some())?;
    match text {
        Some(text) => {
            if matches!(
                save_regular_guarded(&file, text, old.map(Fingerprint::of))?,
                SaveOutcome::Written
            ) {
                return Ok(());
            }
        }
        None => {
            let kept = project::trash_pinned(root, path, &file)?;
            if old.is_some_and(|text| Fingerprint::read(&kept) == Some(Fingerprint::of(text))) {
                return Ok(());
            }
            atomic::publish_new(&kept, &file)?;
        }
    }
    anyhow::bail!("The file changed while WrOS was taking in the copy.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    const SCENE: &str = "manuscript/01-Part One/01-Chapter One/01-Lamp.md";
    const COPY: &str = "typst/manuscript/01-Part One/01-Chapter One.typ";

    fn project(dir: &Path) -> PathBuf {
        let root = dir.join("The Lamp");
        project::Template::Blank.scaffold(&root, None).unwrap();
        fs::create_dir_all(root.join(SCENE).parent().unwrap()).unwrap();
        fs::write(root.join(SCENE), "The lamp went out.\n").unwrap();
        give(&root).unwrap();
        root
    }

    fn saved_words(root: &Path) -> String {
        let store = open(root).unwrap();
        store.book.working().words().join(" ")
    }

    #[test]
    fn what_was_saved_is_in_the_book_when_the_app_closes() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let mut book = BookFile::start(&root).unwrap();
        fs::write(root.join(SCENE), "The lamp came on again.\n").unwrap();
        let now = Instant::now();
        book.saved(now);
        assert!(book.tick(now + SETTLE - Duration::from_secs(1)).is_none());
        assert!(book.waits.is_some());
        book.tick(now + SETTLE);
        assert!(book.waits.is_none());
        fs::write(root.join(SCENE), "The lamp stayed on.\n").unwrap();
        book.finish(Duration::from_secs(60));
        assert!(saved_words(&root).contains("stayed on"));
    }

    #[test]
    fn a_missed_turn_is_made_up_for_at_the_next_opening() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        fs::write(root.join(SCENE), "Written while nothing ran.\n").unwrap();
        let book = BookFile::start(&root).unwrap();
        book.finish(Duration::from_secs(60));
        assert!(saved_words(&root).contains("while nothing ran"));
    }

    #[test]
    fn a_changed_copy_is_offered_and_taken_with_the_old_words_in_history() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        BookFile::start(&root)
            .unwrap()
            .finish(Duration::from_secs(60));
        let copy = fs::read_to_string(root.join(COPY)).unwrap();
        fs::write(root.join(COPY), copy.replace("went out", "burned")).unwrap();
        let mut book = BookFile::start(&root).unwrap();
        let until = Instant::now() + Duration::from_secs(60);
        let heard = |book: &mut BookFile, what: &str| {
            while Instant::now() < until {
                if let Some(said) = book.tick(Instant::now())
                    && said.contains(what)
                {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("never said: {what}");
        };
        heard(&mut book, "changed outside");
        assert!(
            fs::read_to_string(root.join(SCENE))
                .unwrap()
                .contains("went out")
        );
        let edited = book.copies[0].clone();
        book.settle(edited, true);
        heard(&mut book, "Took in");
        assert!(book.copies.is_empty());
        book.finish(Duration::from_secs(60));
        assert!(
            fs::read_to_string(root.join(SCENE))
                .unwrap()
                .contains("burned")
        );
        let kept = history::versions(&root, &root.join(SCENE));
        assert!(!kept.is_empty(), "the old words are in the scene's history");
    }

    fn hear(book: &mut BookFile, what: &str) {
        let until = Instant::now() + Duration::from_secs(60);
        while Instant::now() < until {
            if let Some(said) = book.tick(Instant::now())
                && said.contains(what)
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("never said: {what}");
    }

    /// A project that's open, with a plain copy somebody changed.
    fn with_changed_copy(dir: &Path) -> (PathBuf, BookFile) {
        let root = project(dir);
        fs::write(root.join("project.toml"), "title = \"The Lamp\"\n").unwrap();
        let copy = fs::read_to_string(root.join(COPY)).unwrap();
        fs::write(root.join(COPY), copy.replace("went out", "burned")).unwrap();
        let mut book = BookFile::start(&root).unwrap();
        hear(&mut book, "changed outside");
        (root, book)
    }

    #[test]
    fn taking_in_a_copy_leaves_the_small_files_as_they_are_now() {
        let dir = tempfile::tempdir().unwrap();
        let (root, mut book) = with_changed_copy(dir.path());
        // Changed or made since the project was opened.
        let settings = "title = \"The Lamp\"\nauthor = \"Q. Quillon\"\n";
        fs::write(root.join("project.toml"), settings).unwrap();
        fs::write(root.join("dictionary.txt"), "Quillon\n").unwrap();
        let edited = book.copies[0].clone();
        book.settle(edited, true);
        hear(&mut book, "Took in");
        book.finish(Duration::from_secs(60));
        let now = |at: &str| fs::read_to_string(root.join(at)).unwrap_or_default();
        assert!(now(SCENE).contains("burned"));
        assert_eq!(now("project.toml"), settings);
        assert_eq!(now("dictionary.txt"), "Quillon\n");
    }

    #[test]
    fn an_answer_that_another_window_stopped_is_asked_for_again() {
        let dir = tempfile::tempdir().unwrap();
        let (root, mut book) = with_changed_copy(dir.path());
        // The folder goes away for a moment, and the thread lets go of the file.
        let away = root.join("manuscript-away");
        fs::rename(root.join("manuscript"), &away).unwrap();
        let now = Instant::now();
        book.saved(now);
        let said = book.tick(now + SETTLE).unwrap_or_default();
        if !said.contains("is behind") {
            hear(&mut book, "is behind");
        }
        fs::rename(&away, root.join("manuscript")).unwrap();
        let other_window = open(&root).unwrap();
        let edited = book.copies[0].clone();
        book.settle(edited.clone(), true);
        assert!(book.copies.is_empty());
        let until = Instant::now() + Duration::from_secs(30);
        while book.copies.is_empty() {
            assert!(Instant::now() < until, "the answer was lost silently");
            book.tick(Instant::now());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(book.copies, std::slice::from_ref(&edited));
        drop(other_window);
        book.settle(edited, true);
        hear(&mut book, "Took in");
        let scene = fs::read_to_string(root.join(SCENE)).unwrap();
        assert!(scene.contains("burned"));
    }

    #[test]
    fn a_thread_that_hangs_is_waited_for_once() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        // Its thread tries for seconds to get at the book file.
        let _held = open(&root).unwrap();
        let mut book = BookFile::start(&root).unwrap();
        let from = Instant::now();
        let turn = book.take_in_now(Duration::from_millis(200));
        turn.wait();
        assert!(turn.is_open());
        assert!(from.elapsed() >= Duration::from_millis(200));
        // Closing after that doesn't start to wait again.
        assert!(!book.finish(Duration::from_secs(60)));
        assert!(from.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn an_old_project_has_none() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Old");
        project::Template::Blank.scaffold(&root, None).unwrap();
        assert!(BookFile::start(&root).is_none());
    }

    thread_local! {
        pub(super) static BEFORE_PUT: std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn r7_publication_never_follows_a_substituted_chapter() {
        for text in [Some("New"), None] {
            let dir = tempfile::tempdir().unwrap();
            let root = project(dir.path());
            let scene = root.join(SCENE);
            let old = fs::read_to_string(&scene).unwrap();
            BEFORE_PUT.with(|hook| {
                hook.set(Some(|path| {
                    let chapter = path.parent().unwrap();
                    let outside = chapter.ancestors().nth(4).unwrap().join("outside");
                    fs::rename(chapter, &outside).unwrap();
                    std::os::unix::fs::symlink(outside, chapter).unwrap();
                }));
            });
            assert!(put(&root, &scene, text, Some(&old)).is_err());
            assert_eq!(fs::read_to_string(&scene).unwrap(), old);
        }
    }

    #[test]
    fn r3_a_save_during_publication_wins() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let mut store = Store::open(&root).unwrap();
        let words = fs::read_to_string(root.join(COPY)).unwrap();
        fs::write(root.join(COPY), words.replace("lamp", "light")).unwrap();
        let edit = store.edited_copies().unwrap().remove(0);
        BEFORE_PUT.with(|hook| hook.set(Some(|path| fs::write(path, "Just saved").unwrap())));
        let result = store.take_copy_checked(&edit, |path, text, old| put(&root, path, text, old));
        assert_eq!(fs::read_to_string(root.join(SCENE)).unwrap(), "Just saved");
        assert!(result.is_err());
    }
}
