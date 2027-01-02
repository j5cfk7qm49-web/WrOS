//! Forgetting the past of a project: what its files said before, everywhere in
//! its folder and in its timeline. What it says now stays, word for word.
//!
//! A note is written first, so that a power cut anywhere is finished at the
//! next opening. It turns into a second one, which says whether Google Drive
//! still has the old words: clearing that may have to wait.

use crate::doc::Book;
#[cfg(test)]
use crate::store::BOOK;
use crate::store::{COPIES, DIR, Store, bytes_at, copies, every_file, is_there, read_regular};
use crate::working::working;
use anyhow::{Context, Result, bail};
use grimoire_core::atomic;
use grimoire_core::book_copy::project_folder;
use grimoire_core::milestones::{MilestoneStore, VariantStore};
use grimoire_core::sync::{Fingerprint, SaveOutcome, save_guarded};
use grimoire_core::{old_words, sessions, statefile, timeline};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// A Forget is under way.
const NOTE: &str = "forgetting.json";
/// It's done in the folder.
const DONE: &str = "forgot.json";
/// Dated copies, words that couldn't be saved once, and what sync agreed on.
const PAST: [&str; 3] = [
    ".grimoire/history",
    ".grimoire/recovery",
    ".grimoire/merge-base",
];
/// What the writer put away themselves.
const DRAFTS: [&str; 4] = [
    ".grimoire/trash",
    ".grimoire/writingdeck/milestones.json",
    ".grimoire/writingdeck/variants.json",
    // Where they were before RC36.
    ".grimoire/variants.json",
];
/// Histories that were inside the project once are in the Trash.
const MOVED_OUT: &str = ".git-moved-out-";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Note {
    /// The number of the book that is to go.
    number: u64,
    /// The Trash, milestones and variants stay.
    keep_drafts: bool,
    /// Google Drive has none of it any more.
    #[serde(default)]
    drive: bool,
}

fn done(root: &Path) -> Option<Note> {
    let (_held, dir) = project_folder(root, Path::new(DIR)).ok()?;
    let bytes = read_regular(&dir.join(DONE)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// How often its past was forgotten. A complete copy from before has it still.
pub fn count(root: &Path) -> u64 {
    done(root).map_or(0, |note| note.number + 1)
}

/// Was the past forgotten here, while Google Drive may still have it?
pub fn drive_has_the_past(root: &Path) -> bool {
    done(root).is_some_and(|note| !note.drive)
}

pub fn drive_is_clear(root: &Path) -> Result<()> {
    drive_is_clear_of(root, count(root)).map(|_| ())
}

/// Google Drive was asked when the past had been forgotten this often
/// ([`count`]). `false`: it was forgotten again since, here or in another
/// window, so Drive may have what went then and has to be asked again.
pub fn drive_is_clear_of(root: &Path, times: u64) -> Result<bool> {
    let Ok((_held, dir)) = project_folder(root, Path::new(DIR)) else {
        return Ok(false);
    };
    let path = dir.join(DONE);
    let Ok(was) = read_regular(&path) else {
        return Ok(false);
    };
    let Ok(mut note) = serde_json::from_slice::<Note>(&was) else {
        return Ok(false);
    };
    if note.number + 1 != times {
        return Ok(false);
    }
    note.drive = true;
    let seen = Some(Fingerprint::of_bytes(&was));
    let saved = save_guarded(&path, &serde_json::to_string(&note)?, seen);
    Ok(saved.context("noting that Google Drive is clear")? == SaveOutcome::Written)
}

/// What there is to forget in the folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Past {
    pub dated_copies: usize,
    /// Plain copies and book files that were put aside.
    pub put_aside: usize,
    pub trash: usize,
    pub milestones: usize,
    pub variants: usize,
}

/// Names relative to the given root. A link counts as one file.
fn look_below(root: &Path, start: &Path, wrong: &mut Vec<anyhow::Error>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut dirs = vec![start.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        match look_in(root, &dir, &mut dirs, &mut out) {
            Err(e) if e.kind() != ErrorKind::NotFound => {
                let what = format!("looking through {}", root.join(&dir).display());
                wrong.push(anyhow::Error::new(e).context(what));
            }
            _ => {}
        }
    }
    out
}

/// What one folder holds: folders to look through, and everything else.
fn look_in(
    root: &Path,
    dir: &Path,
    dirs: &mut Vec<PathBuf>,
    out: &mut Vec<PathBuf>,
) -> std::io::Result<()> {
    let (_held, path) = project_folder(root, dir)?;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let at = dir.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            dirs.push(at);
        } else {
            out.push(at);
        }
    }
    Ok(())
}

/// What's behind a link isn't the project's, so nothing is cleared there.
fn no_link(root: &Path, at: &str) -> Result<()> {
    let mut path = root.to_path_buf();
    for part in at.split('/') {
        path.push(part);
        if path.is_symlink() {
            let link = path.strip_prefix(root).unwrap_or(&path).display();
            bail!(
                "{link} is a link to somewhere else, and WrOS clears nothing there. Put the folder itself in its place"
            );
        }
    }
    Ok(())
}

/// The folders where single files go and others stay, or which hold those.
fn folders(keep_drafts: bool) -> [&'static str; 3] {
    let drafts = if keep_drafts {
        DRAFTS[0]
    } else {
        ".grimoire/writingdeck"
    };
    [COPIES, DIR, drafts]
}

/// `01-Harbour.changed-1.typ`: a copy somebody wrote in, put aside by WrOS. Or
/// `01-Harbour (from laptop, 2026-12-24 08-00).typ`: one that was in its place
/// for an instant while another program saved there.
fn is_put_aside(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let Some(name) = name.strip_suffix(".typ") else {
        return false;
    };
    let number = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    if name
        .rsplit_once(".changed-")
        .is_some_and(|(_, n)| number(n))
    {
        return true;
    }
    let from = name.rsplit_once(" (from ").map(|(_, from)| from);
    let when = from.and_then(|from| from.rsplit_once(", ")?.1.split_once(')'));
    when.is_some_and(|(when, more)| {
        when.len() == 16
            && when.split([' ', '-']).all(number)
            && (more.is_empty() || more.strip_prefix(' ').is_some_and(number))
    })
}

fn put_aside(root: &Path, wrong: &mut Vec<anyhow::Error>) -> Vec<PathBuf> {
    look_below(root, Path::new(COPIES), wrong)
        .into_iter()
        .filter(|p| is_put_aside(p))
        .collect()
}

fn damaged(root: &Path, start: &Path, wrong: &mut Vec<anyhow::Error>) -> Vec<PathBuf> {
    look_below(root, start, wrong)
        .into_iter()
        .filter(|p| p.to_string_lossy().ends_with(".damaged.wros"))
        .collect()
}

/// The histories in the Trash that were inside the project once.
fn moved_out(root: &Path) -> Result<Vec<PathBuf>> {
    let trash = Path::new(DRAFTS[0]);
    let mut out = Vec::new();
    let (_held, dir) = match project_folder(root, trash) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(out),
        all => all.context("looking through the Trash")?,
    };
    for entry in fs::read_dir(dir).context("looking through the Trash")? {
        let entry = entry.context("looking through the Trash")?;
        if entry.file_name().to_string_lossy().starts_with(MOVED_OUT) {
            out.push(trash.join(entry.file_name()));
        }
    }
    Ok(out)
}

/// What is there to forget?
pub fn past(root: &Path) -> Past {
    let [trash, ..] = DRAFTS;
    let history = Path::new(PAST[0]);
    let dated_copies = if root.join(history).is_symlink() {
        1
    } else {
        look_below(root, history, &mut Vec::new()).len()
    };
    Past {
        dated_copies,
        put_aside: put_aside(root, &mut Vec::new()).len()
            + damaged(root, Path::new(DIR), &mut Vec::new()).len(),
        trash: fs::read_dir(root.join(trash)).map_or(0, |all| {
            all.flatten()
                .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
                .count()
        }),
        milestones: MilestoneStore::load(root).map_or(0, |s| s.value.milestones.len()),
        variants: VariantStore::load(root).map_or(0, |s| s.value.variants.len()),
    }
}

/// Was a Forget cut off? Opening the project's [`Store`] finishes it.
pub fn is_under_way(root: &Path) -> bool {
    root.join(DIR).join(NOTE).exists()
}

/// Remove a file or a folder with all that's in it. A link goes, and what it
/// leads to stays.
fn clear(root: &Path, at: &Path) -> Result<()> {
    let what = || format!("clearing {}", root.join(at).display());
    let (parent, name) = at.parent().zip(at.file_name()).with_context(what)?;
    let (_held, parent) = match project_folder(root, parent) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        found => found.with_context(what)?,
    };
    let path = &parent.join(name);
    let gone = match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => Err(e),
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
    };
    gone.with_context(what)?;
    atomic::sync_parent(path);
    Ok(())
}

impl Store {
    /// Forget what this project said before. With `keep_drafts`, the Trash,
    /// the milestones and the variants stay. The folder has to be taken in and
    /// saved first, because a change in it that the book doesn't know would
    /// stay, but its words before it wouldn't.
    ///
    /// Nothing else may use the timeline meanwhile.
    pub fn forget(&mut self, keep_drafts: bool) -> Result<()> {
        if sessions::history_in_book(self.root()) {
            bail!("the project has a Git history of its own, in its .git folder");
        }
        if !self.is_current()? {
            bail!("the book file is behind the project's folder");
        }
        for at in folders(keep_drafts) {
            no_link(self.root(), at)?;
        }
        old_words::forget(self.root(), &self.says_now(keep_drafts), false)?;
        let note = Note {
            number: self.book.number().0,
            keep_drafts,
            drive: false,
        };
        let path = self.storage_path().join(NOTE);
        atomic::write(&path, &serde_json::to_vec(&note)?).context("beginning to forget")?;
        atomic::sync_parent(&path);
        self.go_on_forgetting()
    }

    /// Everything that stays, by file.
    fn says_now(&self, keep_drafts: bool) -> BTreeMap<String, String> {
        let mut all = every_file(&working(&self.book.state()));
        all.retain(|at, _| {
            !at.starts_with(".grimoire/") || keep_drafts && at.starts_with(".grimoire/trash/")
        });
        all
    }

    /// Finish a Forget that was begun.
    pub(crate) fn go_on_forgetting(&mut self) -> Result<()> {
        let root = self.root().to_path_buf();
        let path = self.storage_path().join(NOTE);
        let reading = "reading what was being forgotten";
        let Some(note) = bytes_at(&path).context(reading)? else {
            return Ok(());
        };
        let note: Note = serde_json::from_slice(&note).context(reading)?;
        no_link(&root, DIR)?;
        if self.book.number().0 <= note.number {
            old_words::forget(&root, &self.says_now(note.keep_drafts), true)?;
            for at in old_words::FILES {
                if let Some(now) = statefile::read(&root, Path::new(at))? {
                    self.book.file(at, Some(&String::from_utf8(now)?))?;
                }
            }
            if !note.keep_drafts {
                // The book took them in with the other small files.
                for at in DRAFTS {
                    self.book.file(at, None)?;
                }
            }
            self.book.doc.commit();
            let new = self.book.without_past()?;
            if !says_the_same(&new, &self.book) {
                bail!("the book without its past would say something else");
            }
            self.book = new;
            self.put_together()?;
        }
        // The one before it is the old one, or it is the new one already.
        self.forget_the_one_before()?;
        // What can go goes. If anything can't, all of this comes again at the
        // next opening.
        let mut wrong: Vec<anyhow::Error> = Vec::new();
        wrong.extend(timeline::forget_outside(&root).err());
        let storage = self.storage_path().join(".");
        let damaged = damaged(&storage, Path::new(""), &mut wrong);
        let mut gone = put_aside(&root, &mut wrong);
        // A chapter can have a name like that too.
        let current = copies(&self.book.state());
        gone.retain(|at| !current.values().any(|(now, _)| Path::new(now) == at));
        gone.extend(PAST.map(PathBuf::from));
        if note.keep_drafts {
            match moved_out(&root) {
                Ok(all) => gone.extend(all),
                Err(e) => wrong.push(e),
            }
        } else {
            gone.extend(DRAFTS.map(PathBuf::from));
        }
        #[cfg(test)]
        tests::BEFORE_CLEAR.with(|change| {
            if let Some(change) = change.take() {
                change(&root);
            }
        });
        wrong.extend(gone.iter().filter_map(|at| clear(&root, at).err()));
        wrong.extend(damaged.iter().filter_map(|at| clear(&storage, at).err()));
        if let Some(e) = wrong.into_iter().next() {
            return Err(e);
        }
        fs::rename(&path, path.with_file_name(DONE)).context("finishing to forget")?;
        atomic::sync_parent(&path);
        Ok(())
    }
}

fn says_the_same(a: &Book, b: &Book) -> bool {
    working(&a.state()) == working(&b.state())
}

/// For a project whose book file isn't open: finish a Forget that was cut off.
pub fn finish(root: &Path) -> Result<()> {
    if is_there(root) && is_under_way(root) {
        Store::open(root)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::working::tests::project;

    type BeforeClear = Box<dyn FnOnce(&Path)>;
    thread_local! {
        pub(super) static BEFORE_CLEAR: std::cell::Cell<Option<BeforeClear>> = const { std::cell::Cell::new(None) };
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn r6_forget_does_not_clear_through_a_replaced_parent() {
        use std::os::unix::fs::symlink;

        for (parent, entry, keep_drafts) in [
            ("typst/chapter", "Tide.changed-1.typ", false),
            (".grimoire/trash", ".git-moved-out-2026/old.txt", true),
            (".grimoire/writingdeck", "variants.json", false),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let outside = dir.path().join("outside");
            put(&outside, entry, "Independent words.");
            let root = project(dir.path());
            let mut store = Store::create(&root).unwrap();
            put(&root.join(parent), entry, "Previous project words.");
            let kept = dir.path().join("kept");
            let swap = kept.clone();
            let link = outside.clone();
            BEFORE_CLEAR.with(|change| {
                change.set(Some(Box::new(move |root| {
                    let folder = root.join(parent);
                    fs::rename(&folder, swap).unwrap();
                    symlink(link, folder).unwrap();
                })));
            });
            let result = store.forget(keep_drafts);
            assert_eq!(
                fs::read_to_string(outside.join(entry)).as_deref().ok(),
                Some("Independent words."),
                "{parent}"
            );
            assert!(
                result.is_err() && is_under_way(&root),
                "{parent}: {result:?}"
            );
            fs::remove_file(root.join(parent)).unwrap();
            fs::rename(kept, root.join(parent)).unwrap();
            drop(store);
            finish(&root).unwrap();
            assert!(
                !is_under_way(&root) && !root.join(parent).join(entry).exists(),
                "{parent}"
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn r5_reopening_forget_clears_the_outside_timeline_even_with_a_new_git_folder() {
        const CHILD: &str = "WROS_TEST_FORGET_CHANGED_GIT";
        let dir = tempfile::tempdir().unwrap();
        if std::env::var_os(CHILD).is_none() {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "forget::tests::r5_reopening_forget_clears_the_outside_timeline_even_with_a_new_git_folder"])
                .env(CHILD, dir.path())
                .env("HOME", dir.path())
                .env("XDG_DATA_HOME", dir.path())
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.status.success() && stdout.contains("1 passed"),
                "{stdout}"
            );
            return;
        }
        let root = project(dir.path());
        let store = Store::create(&root).unwrap();
        put(&root, ".grimoire/book-id", "testforget");
        let timeline = sessions::outside_dir(&root).unwrap();
        assert!(timeline.starts_with(std::env::var_os(CHILD).unwrap()));
        let damaged = timeline.with_file_name("testforget.git.damaged-previous");
        for repo in [&timeline, &damaged] {
            fs::create_dir_all(repo).unwrap();
            fs::write(
                repo.join("grimoire-book"),
                root.canonicalize().unwrap().as_os_str().as_encoded_bytes(),
            )
            .unwrap();
            fs::write(repo.join("old-words"), "Summer thunder.").unwrap();
        }
        let note = Note {
            number: store.book.number().0,
            keep_drafts: false,
            drive: false,
        };
        put(
            &root,
            &format!("{DIR}/{NOTE}"),
            &serde_json::to_string(&note).unwrap(),
        );
        drop(store);
        put(&root, ".git/keep", "Independent history.");
        finish(&root).unwrap();
        assert!(!timeline.exists());
        assert!(!damaged.exists());
        assert_eq!(
            fs::read_to_string(root.join(".git/keep")).unwrap(),
            "Independent history."
        );
        assert!(!is_under_way(&root));
    }

    const WREN: &str = "manuscript/01-Part/01-Harbour/01-Wren.md";
    const RARE: &str = "zanzibar";

    fn put(root: &Path, at: &str, text: &str) {
        let path = root.join(at);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// A project that said a rare word once, in every place that keeps the past.
    fn talkative(root: &Path) -> Store {
        let mut store = Store::create(root).unwrap();
        let page = fs::read_to_string(root.join(WREN)).unwrap();
        for text in [format!("{page}\nThe {RARE} came in.\n"), page] {
            put(root, WREN, &text);
            store.take_in(true).unwrap();
        }
        store.put_together().unwrap();
        for at in [
            ".grimoire/history/manuscript/01-Part/01-Harbour/01-Wren/2026-12-24_080000.md",
            ".grimoire/recovery/manuscript/01-Part/01-Harbour/01-Wren.md",
            ".grimoire/merge-base/notes/Map.md",
            ".grimoire/trash/Cut.md",
            ".grimoire/trash/.git-moved-out-2026/HEAD",
            ".grimoire/book/book.damaged.wros",
            "typst/manuscript/01-Part/01-Harbour.changed-1.typ",
        ] {
            put(root, at, RARE);
        }
        let variants = VariantStore::load(root).unwrap();
        let mut variants = variants.value;
        variants.save_variant(1, "Old", RARE).unwrap();
        put(root, DRAFTS[2], &serde_json::to_string(&variants).unwrap());
        assert!(!rare(root).is_empty());
        store
    }

    /// The files that have the rare word. The book file is looked at unpacked.
    fn rare(root: &Path) -> Vec<String> {
        let has = |path: &PathBuf| {
            let bytes = fs::read(path).unwrap();
            let bytes = match crate::store::from_file(&bytes) {
                Ok(piece) => {
                    // What was saved since is only a change to the book.
                    let book = Book::read(piece).unwrap_or_else(|_| {
                        let whole = fs::read(path.with_file_name(BOOK)).unwrap();
                        let whole = crate::store::from_file(&whole).unwrap();
                        let whole = Book::read(whole).unwrap();
                        assert!(whole.add(piece).unwrap());
                        whole
                    });
                    let to = book.version();
                    let all = book.doc.try_export_json_updates(&Default::default(), &to);
                    serde_json::to_vec(&all.unwrap()).unwrap()
                }
                Err(_) => bytes,
            };
            bytes.windows(RARE.len()).any(|w| w == RARE.as_bytes())
        };
        // Check every regular file in the fixture, independently of what
        // Forget's walk thinks belongs to it.
        let mut pending = vec![root.to_path_buf()];
        let mut files = Vec::new();
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let kind = entry.file_type().unwrap();
                if kind.is_dir() {
                    pending.push(entry.path());
                } else if kind.is_file() {
                    files.push(entry.path());
                }
            }
        }
        let mut all: Vec<String> = files
            .into_iter()
            .filter(has)
            .map(|p| {
                p.strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        all.sort();
        all
    }

    #[test]
    fn a_word_that_was_deleted_is_nowhere_any_more() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let mut store = talkative(&root);
        let there = past(&root);
        assert_eq!((there.dated_copies, there.put_aside), (1, 2));
        assert_eq!((there.trash, there.variants), (1, 1));
        let before = store.book.working();
        let page = fs::read(root.join(WREN)).unwrap();
        assert!(count(&root) == 0 && !drive_has_the_past(&root));
        store.forget(false).unwrap();
        assert!(drive_has_the_past(&root) && !is_under_way(&root));
        assert_eq!(count(&root), store.book.number().0);
        drive_is_clear(&root).unwrap();
        assert!(!drive_has_the_past(&root));
        assert_eq!(count(&root), store.book.number().0);
        assert_eq!(rare(&root), Vec::<String>::new());
        assert_eq!(past(&root), Past::default());
        assert_eq!(store.book.working(), before);
        assert_eq!(fs::read(root.join(WREN)).unwrap(), page);
        // It goes on from there, also after opening it again.
        put(&root, WREN, "# Wren\n\nA new day.\n");
        assert_eq!(store.take_in(true).unwrap().texts.len(), 1);
        let state = store.book.state();
        drop(store);
        let store = Store::open(&root).unwrap();
        assert_eq!((store.book.state(), store.notice.clone()), (state, None));
    }

    /// An editing note keeps the passage it was about before it was changed.
    #[test]
    fn a_word_that_was_deleted_is_in_no_editing_note_any_more() {
        use grimoire_core::review_notes::{Anchor, ReviewNotes};
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let mut store = Store::create(&root).unwrap();
        let page = fs::read_to_string(root.join(WREN)).unwrap();
        let mut notes = ReviewNotes::load(&root).unwrap();
        let said = format!("{page}\nThe {RARE} came in. It was late.\n");
        let passage = |text: &str, words: &str| {
            let start = text.find(words).unwrap();
            Anchor::capture(text, start, start + words.len()).unwrap()
        };
        let old = passage(&said, RARE);
        let about = notes.update(|all| all.add(WREN, old, "Which one?".into()));
        put(&root, WREN, &said);
        store.take_in(true).unwrap();
        let says = format!("{page}\nIt was late.\n");
        let new = passage(&says, "It was late.");
        let moved = notes.update(|all| all.revise(about.unwrap(), |note| note.anchor = new));
        moved.unwrap();
        put(&root, WREN, &says);
        store.take_in(true).unwrap();
        store.forget(false).unwrap();
        assert_eq!(rare(&root), Vec::<String>::new());
    }

    /// A note and a pin about words that are still there stay as they are, and
    /// so does what the writer said in any note.
    #[test]
    fn notes_and_pins_keep_what_the_project_still_says() {
        use grimoire_core::pins;
        use grimoire_core::review_notes::{Anchor, ReviewNotes};
        for cut in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = project(dir.path());
            let mut store = Store::create(&root).unwrap();
            let page = fs::read_to_string(root.join(WREN)).unwrap();
            let said = format!("{page}\nThe {RARE} came in. It was late.\n\nThe end was near.\n");
            put(&root, WREN, &said);
            let passage = |words: &str| {
                let start = said.find(words).unwrap();
                Anchor::capture(&said, start, start + words.len()).unwrap()
            };
            let mut notes = ReviewNotes::load(&root).unwrap();
            for (words, comment) in [
                (RARE, "Which one?"),
                ("It was late.", "How late?"),
                ("end was near", "Too soon."),
            ] {
                let about = passage(words);
                notes
                    .update(|all| all.add(WREN, about, comment.into()))
                    .unwrap();
            }
            let mut board = pins::Store::load(&root).unwrap();
            for words in [RARE, "It was late."] {
                let text = words.to_string();
                let pinned = board.update(|all| {
                    let id = all.add(WREN.into())?;
                    let pin = all.pins.iter_mut().find(|p| p.id == id).unwrap();
                    pin.anchor = Some(pins::Anchor::Quote { text });
                    Ok(())
                });
                pinned.unwrap();
            }
            store.take_in(true).unwrap();
            put(
                &root,
                WREN,
                &said.replace(&format!("The {RARE} came in. "), ""),
            );
            store.take_in(true).unwrap();
            if cut {
                let note = Note {
                    number: store.book.number().0,
                    keep_drafts: false,
                    drive: false,
                };
                let note = serde_json::to_string(&note).unwrap();
                put(&root, &format!("{DIR}/{NOTE}"), &note);
                drop(store);
                Store::open(&root).unwrap();
            } else {
                store.forget(false).unwrap();
            }
            assert_eq!(rare(&root), Vec::<String>::new(), "cut off: {cut}");
            let now = fs::read_to_string(root.join(WREN)).unwrap();
            let notes = ReviewNotes::load(&root).unwrap().value.notes;
            let about = |comment: &str| {
                let note = notes.iter().find(|n| n.current.comment == comment);
                let (start, end) = note.unwrap().current.anchor.locate(&now)?;
                Some(now[start..end].to_string())
            };
            assert_eq!(about("Which one?"), None);
            assert_eq!(about("How late?").unwrap(), "It was late.");
            assert_eq!(about("Too soon.").unwrap(), "end was near");
            let pins = pins::Store::load(&root).unwrap().state.pins;
            assert_eq!(pins.len(), 2);
            assert_eq!(pins[0].anchor, None);
            assert!(pins[1].anchor.is_some());
        }
    }

    /// The book has them too, once it took in the folder.
    #[test]
    fn saved_variants_leave_the_book_too() {
        for cut in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = project(dir.path());
            let mut store = talkative(&root);
            store.take_in(true).unwrap();
            store.put_together().unwrap();
            assert!(store.book.state().files.contains_key(DRAFTS[2]));
            if cut {
                let note = Note {
                    number: store.book.number().0,
                    keep_drafts: false,
                    drive: false,
                };
                let note = serde_json::to_string(&note).unwrap();
                put(&root, &format!("{DIR}/{NOTE}"), &note);
                drop(store);
                store = Store::open(&root).unwrap();
            } else {
                store.forget(false).unwrap();
            }
            assert_eq!(rare(&root), Vec::<String>::new(), "cut off: {cut}");
            assert_eq!(count(&root), store.book.number().0);
            assert!(store.take_in(true).unwrap().texts.is_empty());
            drop(store);
            drop(Store::open(&root).unwrap());
            assert_eq!(rare(&root), Vec::<String>::new(), "cut off: {cut}");
        }
    }

    /// Where variants were before RC36. WrOS reads no newer ones beside it.
    #[test]
    fn variants_from_an_older_wros_go_with_the_others() {
        for stay in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = project(dir.path());
            let mut store = Store::create(&root).unwrap();
            let old = ".grimoire/variants.json";
            put(&root, old, RARE);
            store.forget(stay).unwrap();
            assert_eq!(root.join(old).exists(), stay);
        }
    }

    #[test]
    fn what_the_writer_put_away_can_stay() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        talkative(&root).forget(true).unwrap();
        assert_eq!(
            rare(&root),
            [DRAFTS[0].to_owned() + "/Cut.md", DRAFTS[2].into()]
        );
        assert_eq!(past(&root).variants, 1);
    }

    #[test]
    fn a_forget_that_was_cut_off_is_finished_at_the_next_opening() {
        for stop in 0..4 {
            let dir = tempfile::tempdir().unwrap();
            let root = project(dir.path());
            let mut store = talkative(&root);
            let before = store.book.working();
            let note = Note {
                number: store.book.number().0,
                keep_drafts: false,
                drive: false,
            };
            let note = serde_json::to_string(&note).unwrap();
            put(&root, &format!("{DIR}/{NOTE}"), &note);
            if stop > 0 {
                store.book = store.book.without_past().unwrap();
                store.put_together().unwrap();
            }
            if stop > 1 {
                store.forget_the_one_before().unwrap();
            }
            if stop > 2 {
                clear(&root, Path::new(PAST[0])).unwrap();
            }
            let number = store.book.number().0;
            drop(store);
            assert!(is_under_way(&root));
            assert!(!rare(&root).is_empty());
            finish(&root).unwrap();
            assert_eq!(rare(&root), Vec::<String>::new(), "stopped at {stop}");
            assert!(!is_under_way(&root));
            let store = Store::open(&root).unwrap();
            assert_eq!(store.book.working(), before);
            assert_eq!(store.book.number().0, number + u64::from(stop == 0));
            assert!(drive_has_the_past(&root), "nobody would clear Google Drive");
        }
    }

    #[test]
    fn it_does_not_begin_while_the_book_is_behind() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let mut store = talkative(&root);
        put(&root, WREN, "# Wren\n\nWritten just now.\n");
        assert!(store.forget(false).is_err());
        assert!(!is_under_way(&root) && count(&root) == 0 && !rare(&root).is_empty());
        // Nor with a Git history of the writer's own, which it won't touch.
        store.take_in(true).unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        assert!(store.forget(false).is_err());
        assert!(!is_under_way(&root) && !rare(&root).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_goes_and_what_it_leads_to_stays() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let mut store = Store::create(&root).unwrap();
        let away = tempfile::tempdir().unwrap();
        fs::write(away.path().join("mine.md"), "Mine.").unwrap();
        std::os::unix::fs::symlink(away.path(), root.join(PAST[0])).unwrap();
        store.forget(false).unwrap();
        assert!(!root.join(PAST[0]).exists());
        assert!(away.path().join("mine.md").exists());
    }

    #[test]
    fn only_copies_that_wros_put_aside_go() {
        for (name, goes) in [
            ("01-Harbour.changed-12.typ", true),
            ("01-Harbour (from laptop, 2026-12-24 08-00).typ", true),
            ("01-Harbour (from laptop, 2026-12-24 08-00) 2.typ", true),
            (
                "01-Harbour.changed-course (from laptop, 2026-12-24 08-00).typ",
                true,
            ),
            (
                "01-Harbour (from my.changed-laptop, 2026-12-24 08-00).typ",
                true,
            ),
            ("01-Harbour.typ", false),
            ("01-Harbour.changed-.typ", false),
            ("A letter (from Ada, my sister).typ", false),
            ("A letter (from Ada, 2026-12-24 08-00) copy.typ", false),
        ] {
            assert_eq!(is_put_aside(Path::new(name)), goes, "{name}");
        }
    }

    /// A chapter or a note can have a name like that. Its copy is no old one, and somebody
    /// may have written in it.
    #[test]
    fn the_copy_of_a_chapter_named_like_an_old_one_stays() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let mine = [
            "manuscript/01-Part/02-Tide.changed-1",
            "notes/ideas/Tide.changed-2",
        ];
        put(&root, &format!("{}/01-Ebb.md", mine[0]), "The tide.\n");
        put(&root, &format!("{}.md", mine[1]), "The tide.\n");
        let mut store = talkative(&root);
        let copies = mine.map(|at| root.join(format!("typst/{at}.typ")));
        let written = copies.clone().map(|at| {
            let text = fs::read_to_string(&at).unwrap() + "\nWritten in Typst.\n";
            fs::write(at, &text).unwrap();
            text
        });
        store.forget(false).unwrap();
        assert_eq!(
            copies.map(|at| fs::read_to_string(at).unwrap_or_default()),
            written
        );
        assert_eq!(rare(&root), Vec::<String>::new());
    }

    /// What it couldn't look through may still have the old words.
    #[cfg(unix)]
    #[test]
    fn a_folder_that_cant_be_looked_through_is_tried_again() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let mut store = talkative(&root);
        let shut = root.join("typst/shut");
        put(&root, "typst/shut/Tide.changed-1.typ", RARE);
        let mode = |mode: u32| {
            fs::set_permissions(&shut, fs::Permissions::from_mode(mode)).unwrap();
        };
        mode(0o000);
        if fs::read_dir(&shut).is_ok() {
            return; // Root reads everything.
        }
        let done = store.forget(false);
        mode(0o755);
        assert!(done.is_err(), "it said that all was forgotten");
        assert!(is_under_way(&root));
        // The rest is gone already.
        assert_eq!(rare(&root), ["typst/shut/Tide.changed-1.typ"]);
        drop(store);
        drop(Store::open(&root).unwrap());
        assert_eq!(rare(&root), Vec::<String>::new());
        assert!(!is_under_way(&root) && drive_has_the_past(&root));
    }

    #[cfg(unix)]
    #[test]
    fn nothing_is_cleared_in_a_linked_folder() {
        for (at, file) in [
            (DRAFTS[0], ".git-moved-out-2026"),
            (COPIES, "Mine.changed-1.typ"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = project(dir.path());
            let mut store = talkative(&root);
            let away = dir.path().join("away");
            fs::rename(root.join(at), &away).unwrap();
            let mine = away.join(format!("{file}/mine.txt"));
            let mine = if at == COPIES { away.join(file) } else { mine };
            fs::create_dir_all(mine.parent().unwrap()).unwrap();
            fs::write(&mine, "Mine.").unwrap();
            std::os::unix::fs::symlink(&away, root.join(at)).unwrap();
            let done = store.forget(true);
            assert!(mine.exists(), "{at}: it cleared outside the project");
            let e = done.unwrap_err().to_string();
            assert!(e.contains(at) && e.contains("link"), "{e}");
            // It says so before it begins.
            assert!(!is_under_way(&root) && count(&root) == 0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn r3_history_link_counts_once() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let away = tempfile::tempdir().unwrap();
        put(away.path(), "one", "One");
        put(away.path(), "two", "Two");
        std::os::unix::fs::symlink(away.path(), root.join(PAST[0])).unwrap();
        assert_eq!(past(&root).dated_copies, 1);
    }

    #[cfg(unix)]
    #[test]
    fn r3_resuming_forget_does_not_follow_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let store = talkative(&root);
        let note = Note {
            number: store.book.number().0,
            keep_drafts: false,
            drive: false,
        };
        drop(store);
        put(
            &root,
            &format!("{DIR}/{NOTE}"),
            &serde_json::to_string(&note).unwrap(),
        );
        let away = dir.path().join("Elsewhere");
        fs::rename(root.join(".grimoire"), &away).unwrap();
        std::os::unix::fs::symlink(&away, root.join(".grimoire")).unwrap();
        assert!(finish(&root).is_err());
        assert!(away.join("history").is_dir());
    }

    #[test]
    fn r3_resume_forget_with_only_the_previous_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let mut store = talkative(&root);
        store.put_together().unwrap();
        let note = Note {
            number: store.book.number().0,
            keep_drafts: false,
            drive: false,
        };
        drop(store);
        put(
            &root,
            &format!("{DIR}/{NOTE}"),
            &serde_json::to_string(&note).unwrap(),
        );
        fs::rename(
            root.join(DIR).join(BOOK),
            root.join(DIR).join("book.damaged.wros"),
        )
        .unwrap();
        finish(&root).unwrap();
        assert!(!is_under_way(&root));
        assert!(rare(&root).is_empty());
    }
}
