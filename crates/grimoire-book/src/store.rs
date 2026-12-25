//! The book file on the disk, and the plain copies beside it.
//!
//! ```text
//! .grimoire/book/
//!   book.wros         the book: one line that says what it is, then its bytes
//!   book.before.wros  the one before it
//!   changes.wros      what came after book.wros, one piece for each save
//!   seen.json         what the project's folder held at the last save
//!   writing.json      a change from elsewhere on its way into the folder
//!   lock              one program at a time writes here
//! typst/              each chapter and page as ordinary Typst
//! ```
//!
//! A save only adds a piece to `changes.wros`. Now and then all of it becomes
//! a new `book.wros`, in one step. A piece that was cut off by a power loss is
//! left out: the folder still has its words, and they're taken in again.

use crate::doc::{Book, State};
use crate::working::{Reader, Working, mark_of, working};
use crate::{Kind, Taken};
use anyhow::{Context, Result, bail};
use grimoire_core::atomic;
use grimoire_core::sync::{Fingerprint, save_guarded};
use loro::VersionVector;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// Where the book file is in a project.
pub const DIR: &str = ".grimoire/book";
const BOOK: &str = "book.wros";
const BEFORE: &str = "book.before.wros";
const CHANGES: &str = "changes.wros";
const SEEN: &str = "seen.json";
const WRITING: &str = "writing.json";
/// Where the plain copies are.
pub const COPIES: &str = "typst";

const AWAY: &str = "the project's folder isn't there just now";
const HEAD: &str = "WrOS book 1 ";
/// Changes are put together with the book once they're this big.
const TOGETHER: u64 = 512 * 1024;

/// What the folder held when the book was last saved: for each file, a mark of
/// its bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Seen {
    /// The working files.
    working: BTreeMap<String, String>,
    /// The plain copies.
    copies: BTreeMap<String, String>,
}

/// A change from elsewhere on its way into the folder: for each file, a mark of
/// what it said and of what it will say. `None` is no file.
///
/// If the writing stops halfway, this tells the words of another device from
/// the writer's own.
type Writing = BTreeMap<String, [Option<String>; 2]>;

/// Another window has the book file. It takes in what this one saves.
#[derive(Debug)]
pub struct Busy;

impl std::fmt::Display for Busy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("this project is open in another WrOS window")
    }
}

impl std::error::Error for Busy {}

/// A plain copy that somebody changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edited {
    /// Its text in the book.
    pub text: String,
    /// The copy, from the project's folder.
    pub file: String,
    /// What it says now.
    pub typst: String,
}

/// An open book file.
pub struct Store {
    root: PathBuf,
    pub book: Book,
    reader: Reader,
    /// What is on the disk already.
    saved: VersionVector,
    seen: Seen,
    /// Something that went wrong with the file and was put right.
    pub notice: Option<String>,
    _lock: File,
}

/// Is there a book file in this project?
pub fn is_there(root: &Path) -> bool {
    let dir = root.join(DIR);
    dir.join(BOOK).exists() || dir.join(BEFORE).exists()
}

/// Did this project have a book file that's gone now, with all of
/// `.grimoire/`? Its plain copies say so. It gets a new one from its folder.
pub fn had_one(root: &Path) -> bool {
    !is_there(root) && root.join(COPIES).join("wros.typ").is_file()
}

fn wrapped(bytes: &[u8]) -> Vec<u8> {
    let mut out = format!("{HEAD}{} {}\n", mark_of(bytes), bytes.len()).into_bytes();
    out.extend_from_slice(bytes);
    out
}

/// The bytes behind a line of [`wrapped`], and how long both are.
fn unwrapped(file: &[u8]) -> Result<(&[u8], usize)> {
    let end = file.iter().take(200).position(|&b| b == b'\n');
    let line = end.and_then(|end| std::str::from_utf8(&file[..end]).ok());
    let line = line.context("it doesn't begin like a WrOS book")?;
    let Some(rest) = line.strip_prefix(HEAD) else {
        if line.starts_with("WrOS book ") {
            bail!("it was saved by a newer version of WrOS. Update WrOS to open it");
        }
        bail!("it doesn't begin like a WrOS book");
    };
    let (mark, len) = rest.split_once(' ').context("its first line is damaged")?;
    let from = line.len() + 1;
    let len: usize = len.parse().context("its first line is damaged")?;
    let to = from.checked_add(len).context("its first line is damaged")?;
    let bytes = file.get(from..to).context("a part of it is missing")?;
    if mark_of(bytes) != mark {
        bail!("it is damaged");
    }
    Ok((bytes, to))
}

/// A book as one file: what goes to Drive, and into a backup.
pub fn to_file(book: &Book) -> Result<Vec<u8>> {
    Ok(wrapped(&book.bytes()?))
}

/// The bytes of a book from [`to_file`], checked.
pub fn from_file(file: &[u8]) -> Result<&[u8]> {
    let (bytes, len) = unwrapped(file)?;
    if len != file.len() {
        bail!("something was added to it");
    }
    Ok(bytes)
}

fn read_book(path: &Path) -> Result<Book> {
    let file = fs::read(path)?;
    Book::read(from_file(&file)?)
}

impl Store {
    /// Make the book file of a project that has none, from its folder.
    pub fn create(root: &Path) -> Result<Store> {
        if is_there(root) {
            bail!("this project has a book file already");
        }
        let lock = lock(root)?;
        let mut out = Store {
            root: root.to_path_buf(),
            book: Book::new(),
            reader: Reader::default(),
            saved: VersionVector::new(),
            seen: Seen::default(),
            notice: None,
            _lock: lock,
        };
        let now = out.reader.read(root)?;
        out.book.take_in(&now, true)?;
        out.put_together()?;
        out.remember(&now)?;
        Ok(out)
    }

    /// Open the book file. A damaged one falls back to the one before it.
    pub fn open(root: &Path) -> Result<Store> {
        let lock = lock(root)?;
        let dir = root.join(DIR);
        let mut notice = None;
        let (book, whole) = match read_book(&dir.join(BOOK)) {
            Ok(book) => (book, true),
            Err(e) => {
                let before = dir.join(BEFORE);
                if !before.exists() {
                    return Err(e).context("the project's book file can't be opened");
                }
                let book = read_book(&before)
                    .map_err(|_| e)
                    .context("the project's book file can't be opened")?;
                notice = Some("The book file was damaged. The one before it is open.".to_string());
                (book, false)
            }
        };
        let changes = fs::read(dir.join(CHANGES)).unwrap_or_default();
        let mut rest = &changes[..];
        let mut torn = false;
        while !rest.is_empty() {
            let Ok((bytes, len)) = unwrapped(rest) else {
                torn = true;
                break;
            };
            // Changes that build on the damaged file don't fit the one before
            // it. The folder has their words.
            if !book.add(bytes).unwrap_or(false) {
                torn = true;
                break;
            }
            rest = &rest[len..];
        }
        let seen = fs::read(dir.join(SEEN))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut out = Store {
            root: root.to_path_buf(),
            saved: book.version(),
            book,
            reader: Reader::default(),
            seen,
            notice,
            _lock: lock,
        };
        if torn || !whole {
            if !whole {
                // Keep the damaged one: somebody may still get words out of it.
                let away = dir.join("book.damaged.wros");
                let _ = fs::rename(dir.join(BOOK), away);
            }
            out.put_together()?;
        }
        out.settle()?;
        Ok(out)
    }

    /// A change from elsewhere stopped on its way into the folder. The files
    /// it was about get what the book says: the new words if the book was
    /// saved with them, else the old ones, and the change comes again. A file
    /// somebody wrote in since is left as it is.
    fn settle(&mut self) -> Result<()> {
        let path = self.root.join(DIR).join(WRITING);
        let note = match fs::read(&path) {
            Ok(note) => note,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e).context("reading what was being written"),
        };
        let note: Writing =
            serde_json::from_slice(&note).context("reading what was being written")?;
        let want = every_file(&working(&self.book.state()));
        for (at, marks) in &note {
            let file = self.root.join(at);
            let now = bytes_at(&file).with_context(|| format!("reading {at}"))?;
            let want = want.get(at);
            if now.as_deref() == want.map(|t| t.as_bytes())
                || !marks.contains(&now.as_deref().map(mark_of))
            {
                continue;
            }
            match want {
                Some(text) => {
                    if let Some(dir) = file.parent() {
                        fs::create_dir_all(dir)?;
                    }
                    let seen = now.as_deref().map(Fingerprint::of_bytes);
                    // `Conflict`: somebody wrote in it just now. Their words stay.
                    save_guarded(&file, text, seen)?;
                }
                None => fs::remove_file(&file)?,
            }
        }
        fs::remove_file(&path)?;
        atomic::sync_parent(&path);
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// What the folder holds. A folder that went away while it was read, or
    /// before, says nothing: its words were not deleted.
    fn look(&mut self) -> Result<Working> {
        let there = |root: &Path| is_there(root) && root.join("manuscript").is_dir();
        if !there(&self.root) {
            bail!("{AWAY}");
        }
        let now = self.reader.read(&self.root)?;
        if !there(&self.root) {
            bail!("{AWAY}");
        }
        Ok(now)
    }

    /// Take in what the folder says now, and save. With `files`, the small
    /// files too.
    pub fn take_in(&mut self, files: bool) -> Result<Taken> {
        let now = self.look()?;
        let taken = self.book.take_in(&now, files)?;
        self.save()?;
        self.remember(&now)?;
        Ok(taken)
    }

    /// Put what's new on the disk. Safe at any moment: either all of it is
    /// there afterwards or none.
    pub fn save(&mut self) -> Result<()> {
        let now = self.book.version();
        if now == self.saved {
            return Ok(());
        }
        let path = self.root.join(DIR).join(CHANGES);
        let size = fs::metadata(&path).map_or(0, |m| m.len());
        if size > TOGETHER {
            return self.put_together();
        }
        let new = wrapped(&self.book.since(&self.saved)?);
        let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
        if let Err(e) = file.write_all(&new).and_then(|()| file.sync_data()) {
            // Half a piece would hide the ones that come after it.
            let _ = file.set_len(size);
            return Err(e).context("saving the book file");
        }
        if size == 0 {
            atomic::sync_parent(&path);
        }
        self.saved = now;
        Ok(())
    }

    /// Write the whole book as one file, and keep the one it replaces.
    pub fn put_together(&mut self) -> Result<()> {
        let dir = self.root.join(DIR);
        let path = dir.join(BOOK);
        let new = to_file(&self.book)?;
        if let Ok(old) = fs::read(&path)
            && from_file(&old).is_ok()
        {
            atomic::write(&dir.join(BEFORE), &old).context("keeping the book before")?;
        }
        atomic::write(&path, &new).context("saving the book file")?;
        // Trust it only once it was read back.
        read_book(&path).context("the book file that was just saved can't be read")?;
        match fs::remove_file(dir.join(CHANGES)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        self.saved = self.book.version();
        Ok(())
    }

    /// Note what the folder holds, and write the plain copies that changed.
    fn remember(&mut self, now: &Working) -> Result<()> {
        let mut working = BTreeMap::new();
        for (at, page) in now.prose() {
            working.insert(at, mark_of(page.raw().as_bytes()));
        }
        for (at, text) in &now.files {
            working.insert(at.clone(), mark_of(text.as_bytes()));
        }
        let copies = self.write_copies()?;
        let seen = Seen { working, copies };
        if seen != self.seen {
            let path = self.root.join(DIR).join(SEEN);
            atomic::write(&path, &serde_json::to_vec_pretty(&seen)?)?;
            self.seen = seen;
        }
        Ok(())
    }

    /// Does the folder hold what it held when the book was last saved?
    pub fn is_current(&mut self) -> Result<bool> {
        let now = self.reader.read(&self.root)?;
        let marks = now
            .prose()
            .into_iter()
            .map(|(at, p)| (at, mark_of(p.raw().as_bytes())));
        let known = self
            .seen
            .working
            .iter()
            .filter(|(at, _)| !now.files.contains_key(*at) && at.ends_with(".md"));
        let marks: BTreeMap<String, String> = marks.collect();
        Ok(known.clone().count() == marks.len()
            && known.into_iter().all(|(at, m)| marks.get(at) == Some(m)))
    }

    /// Make the folder hold what the book says, after the book changed from
    /// elsewhere. The folder must hold what the book had before: take it in
    /// first. `write` gets each file that differs: its place, and what it
    /// should say, or `None` when it's to go. The caller keeps the old one.
    ///
    /// If this stops halfway, open the book file again. That puts the folder
    /// back to what the saved book says, before anything is taken in.
    pub fn write_out(
        &mut self,
        mut write: impl FnMut(&Path, Option<&str>) -> Result<()>,
    ) -> Result<Vec<String>> {
        // A folder with only the book file in it gets the whole project.
        if !is_there(&self.root) {
            bail!("{AWAY}");
        }
        let there = self.reader.read(&self.root)?;
        let want = working(&self.book.state());
        let (there, want) = (every_file(&there), every_file(&want));
        let mut note = Writing::new();
        for at in there.keys().chain(want.keys()) {
            let (old, new) = (there.get(at), want.get(at));
            if old != new {
                let mark = |t: Option<&String>| t.map(|t| mark_of(t.as_bytes()));
                note.insert(at.clone(), [mark(old), mark(new)]);
            }
        }
        let writing = self.root.join(DIR).join(WRITING);
        if !note.is_empty() {
            atomic::write(&writing, &serde_json::to_vec_pretty(&note)?)
                .context("noting what is about to be written")?;
        }
        // Somebody may type between the look and the write. Their words win.
        let root = self.root.clone();
        let still = |at: &str| -> Result<()> {
            let now = bytes_at(&root.join(at)).with_context(|| format!("reading {at}"))?;
            if now.as_deref() != there.get(at).map(|t| t.as_bytes()) {
                bail!("{at} was changed just now");
            }
            Ok(())
        };
        let mut done = Vec::new();
        // New words first: a power loss in between leaves too much, not too
        // little.
        for (at, text) in &want {
            if there.get(at) != Some(text) {
                still(at)?;
                write(&self.root.join(at), Some(text))?;
                done.push(at.clone());
            }
        }
        for at in there.keys().filter(|at| !want.contains_key(*at)) {
            still(at)?;
            write(&self.root.join(at), None)?;
            done.push(at.clone());
        }
        let now = self.look()?;
        self.save()?;
        self.remember(&now)?;
        if !note.is_empty() {
            fs::remove_file(&writing)?;
        }
        Ok(done)
    }

    /// Every plain copy that isn't what WrOS wrote there.
    pub fn edited_copies(&self) -> Result<Vec<Edited>> {
        let mut out = Vec::new();
        for (text, (at, wrote)) in copies(&self.book.state()) {
            let Some(mark) = self.seen.copies.get(&at) else {
                continue;
            };
            let Ok(now) = fs::read_to_string(self.root.join(&at)) else {
                continue;
            };
            if mark_of(now.as_bytes()) != *mark && now != wrote {
                out.push(Edited {
                    text,
                    file: at,
                    typst: now,
                });
            }
        }
        Ok(out)
    }

    fn write_copies(&mut self) -> Result<BTreeMap<String, String>> {
        let mut marks = BTreeMap::new();
        for (at, new) in copies(&self.book.state()).into_values() {
            let mark = mark_of(new.as_bytes());
            let path = self.root.join(&at);
            let before = self.seen.copies.get(&at);
            if before != Some(&mark) || !path.exists() {
                let there = fs::read(&path).map(|b| mark_of(&b)).ok();
                if there.is_some() && there.as_ref() != before && there.as_ref() != Some(&mark) {
                    // Somebody worked in it. It waits until they were asked.
                    if let Some(before) = before {
                        marks.insert(at, before.clone());
                        continue;
                    }
                    // A book made again has new IDs for the same words.
                    if !fs::read_to_string(&path).is_ok_and(|old| same_words(&old, &new)) {
                        set_aside(&path)?;
                    }
                }
                if let Some(dir) = path.parent() {
                    fs::create_dir_all(dir)?;
                }
                atomic::write(&path, new.as_bytes())?;
            }
            marks.insert(at, mark);
        }
        for (at, mark) in &self.seen.copies {
            let path = self.root.join(at);
            if !marks.contains_key(at) && fs::read(&path).is_ok_and(|b| mark_of(&b) == *mark) {
                fs::remove_file(&path)?;
                // Folders with nothing left in them go too.
                let mut dir = path.parent();
                while let Some(d) = dir.filter(|d| *d != self.root) {
                    if fs::remove_dir(d).is_err() {
                        break;
                    }
                    dir = d.parent();
                }
            }
        }
        Ok(marks)
    }

    /// The changed copy goes into the book and into the project's folder. The
    /// folder must hold what the book has: take it in first. If this fails,
    /// open the book file again; the copy is still there to ask about.
    pub fn take_copy(
        &mut self,
        edited: &Edited,
        write: impl FnMut(&Path, Option<&str>) -> Result<()>,
    ) -> Result<Vec<String>> {
        let words = without_head(&edited.typst);
        self.book.take_copy(&edited.text, words)?;
        // From here on it's the book's own words, so it may be written over.
        let mark = mark_of(edited.typst.as_bytes());
        self.seen.copies.insert(edited.file.clone(), mark);
        self.write_out(write)
    }

    /// The changed copy stays out of the book. It's kept beside the new one.
    pub fn leave_copy(&mut self, edited: &Edited) -> Result<()> {
        set_aside(&self.root.join(&edited.file))?;
        self.seen.copies.remove(&edited.file);
        self.seen.copies = self.write_copies()?;
        let path = self.root.join(DIR).join(SEEN);
        atomic::write(&path, &serde_json::to_vec_pretty(&self.seen)?)
    }
}

/// Each working file and what it says.
fn every_file(w: &Working) -> BTreeMap<String, String> {
    let prose = w.prose().into_iter().map(|(at, p)| (at, p.raw()));
    let files = w.files.iter().map(|(a, t)| (a.clone(), t.clone()));
    prose.chain(files).collect()
}

/// What a file holds, or `None` if there is no such file.
fn bytes_at(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(now) => Ok(Some(now)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn same_words(a: &str, b: &str) -> bool {
    let words = |t: &str| -> Vec<String> {
        let lines = t.lines().filter(|l| !l.starts_with("#scene(\""));
        lines.map(str::to_string).collect()
    };
    words(a) == words(b)
}

/// Rename a file that isn't ours to a name that's free.
fn set_aside(path: &Path) -> Result<()> {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    for n in 1..1000 {
        let to = path.with_file_name(format!("{stem}.changed-{n}.typ"));
        if !to.exists() {
            return fs::rename(path, &to).with_context(|| format!("keeping {}", path.display()));
        }
    }
    bail!("too many changed copies of {}", path.display())
}

fn lock(root: &Path) -> Result<File> {
    let dir = root.join(DIR);
    fs::create_dir_all(&dir)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(fs::TryLockError::WouldBlock) => Err(Busy.into()),
        // A drive without locks has one writer, or has to do without.
        Err(fs::TryLockError::Error(_)) => Ok(file),
    }
}

/// Definitions a copy needs to stand by itself, on one line at its top.
fn head_of(at: &str) -> String {
    let up = "../".repeat(at.matches('/').count().saturating_sub(1));
    format!("#import \"{up}wros.typ\": *; #show: wros\n")
}

fn without_head(copy: &str) -> &str {
    match copy.split_once('\n') {
        Some((first, rest)) if first.starts_with("#import \"") && first.contains("wros.typ\"") => {
            rest
        }
        _ => copy,
    }
}

/// Each text that isn't gone, by ID: the place of its copy, and what it says.
fn copies(state: &State) -> BTreeMap<String, (String, String)> {
    let mut out: BTreeMap<String, (String, String)> = BTreeMap::new();
    for (id, t) in state.texts.iter().filter(|(_, t)| !t.gone) {
        let place = match t.kind {
            Kind::Page => t.place.strip_suffix(".md").unwrap_or(&t.place),
            Kind::Chapter => &t.place,
        };
        let at = format!("{COPIES}/{place}.typ");
        let text = format!("{}{}", head_of(&at), t.typst);
        out.insert(id.clone(), (at, text));
    }
    if !out.is_empty() {
        let help = (format!("{COPIES}/wros.typ"), HELPERS.to_string());
        out.insert(String::new(), help);
    }
    out
}

/// What the words in a text's Typst mean, for any program that has Typst.
pub const HELPERS: &str = include_str!("wros.typ");

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
