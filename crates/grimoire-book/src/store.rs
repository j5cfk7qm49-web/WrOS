//! The book file on the disk, and the plain copies beside it.
//!
//! ```text
//! .grimoire/book/
//!   book.wros         the book: one line that says what it is, then its bytes
//!   book.before.wros  the one before it
//!   changes.wros      what came after book.wros, one piece for each save
//!   seen.json         what the project's folder held at the last save
//!   writing.json      a change from elsewhere on its way into the folder
//!   forgetting.json   the past is being forgotten (`forget.rs`)
//!   forgot.json       it was, and whether Google Drive is clear of it too
//!   lock              one program at a time writes here
//! typst/              each chapter and page as ordinary Typst
//! ```
//!
//! A save only adds a piece to `changes.wros`. Now and then all of it becomes
//! a new `book.wros`, in one step. A piece that was cut off by a power loss is
//! left out: the folder still has its words, and they're taken in again.
//!
//! What a newer WrOS wrote is never changed: not the book, not the one before
//! it, and no piece of the changes.

use crate::alone::Alone;
use crate::doc::{Book, Newer, State};
use crate::judge::within;
use crate::working::{
    Reader, Working, is_chapter_of_a_project, is_file_of_a_project, mark_of, working,
};
use crate::{Kind, Taken};
use anyhow::{Context, Result, bail};
use grimoire_core::atomic;
use grimoire_core::book_copy::{create_project_folder, open_regular, project_folder};
use grimoire_core::sync::{Fingerprint, SaveOutcome, save_regular_guarded};
use loro::VersionVector;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read as _, Write as _};
use std::path::{Path, PathBuf};

/// Where the book file is in a project.
pub const DIR: &str = ".grimoire/book";
pub const BOOK: &str = "book.wros";
const BEFORE: &str = "book.before.wros";
const CHANGES: &str = "changes.wros";
const SEEN: &str = "seen.json";
const WRITING: &str = "writing.json";
/// Where the plain copies are.
pub const COPIES: &str = "typst";

const AWAY: &str = "the project's folder isn't there just now";
const SHUT: &str = "the project's book file can't be opened";
/// A new format gets a new number here, whatever else says so inside: only
/// this one is looked at before a file is written over.
const HEAD: &str = "WrOS book 1 ";
/// Changes are put together with the book once they're this big.
const TOGETHER: u64 = 512 * 1024;

/// What the folder held when the book was last saved: for each file, a mark of
/// its bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Seen {
    /// The working files.
    working: BTreeMap<String, String>,
    #[serde(default)]
    folders: BTreeSet<String>,
    /// The plain copies.
    copies: BTreeMap<String, String>,
    /// The text a copy came from, including edited copies at a former path.
    #[serde(default)]
    copy_texts: BTreeMap<String, String>,
}

impl Seen {
    fn keep_copy(&mut self, before: &Seen, at: &str) {
        if let Some(mark) = before.copies.get(at) {
            self.copies.insert(at.to_string(), mark.clone());
        }
        if let Some(text) = before.copy_texts.get(at) {
            self.copy_texts.insert(at.to_string(), text.clone());
        }
    }
}

/// A change from elsewhere on its way into the folder: for each file, a mark of
/// what it said and of what it will say. `None` is no file. The folder of a
/// chapter that comes or goes ends in `/` and has no marks.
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

/// The scene or changed copy no longer matches the offer.
#[derive(Debug)]
pub struct StaleCopy;

impl std::fmt::Display for StaleCopy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The scene or its plain copy changed. Review it again.")
    }
}

impl std::error::Error for StaleCopy {}

/// A plain copy that somebody changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edited {
    /// Its text in the book.
    pub text: String,
    /// The copy, from the project's folder.
    pub file: String,
    /// What it says now.
    pub typst: String,
    original: String,
}

/// An open book file.
pub struct Store {
    root: PathBuf,
    pub book: Book,
    reader: Reader,
    /// What is on the disk already, and where its past begins there.
    saved: VersionVector,
    begins: VersionVector,
    /// How long the file with the changes is. What comes after something else
    /// there would never be read.
    changes: u64,
    seen: Seen,
    /// Something that went wrong with the file and was put right.
    pub notice: Option<String>,
    storage: Storage,
}

struct Storage {
    path: PathBuf,
    _lock: Alone,
    #[cfg(target_os = "linux")]
    local: LocalWriter,
    _directory: File,
}

impl Storage {
    /// Is this the storage folder of the project at `root`?
    fn is_at(&self, root: &Path) -> bool {
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::MetadataExt as _;
            let now = root.join(DIR).symlink_metadata();
            now.is_ok_and(|now| (now.dev(), now.ino()) == self.local.0)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = root;
            true
        }
    }
}

#[cfg(target_os = "linux")]
struct LocalWriter((u64, u64));

#[cfg(target_os = "linux")]
static LOCAL_WRITERS: std::sync::Mutex<BTreeSet<(u64, u64)>> =
    std::sync::Mutex::new(BTreeSet::new());

#[cfg(target_os = "linux")]
impl LocalWriter {
    fn hold(directory: &File) -> Result<Self> {
        use std::os::unix::fs::MetadataExt as _;

        let meta = directory.metadata()?;
        let id = (meta.dev(), meta.ino());
        let mut active = LOCAL_WRITERS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !active.insert(id) {
            return Err(Busy.into());
        }
        Ok(Self(id))
    }
}

#[cfg(target_os = "linux")]
impl Drop for LocalWriter {
    fn drop(&mut self) {
        LOCAL_WRITERS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.0);
    }
}

/// Is there a book file in this project? One that can't be looked at just now
/// counts: without it, a new one would be made in its place.
pub fn is_there(root: &Path) -> bool {
    is_there_at(&root.join(DIR))
}

fn is_there_at(dir: &Path) -> bool {
    [BOOK, BEFORE].into_iter().any(|name| {
        let there = dir.join(name).try_exists();
        there.unwrap_or_else(|e| e.kind() != ErrorKind::NotADirectory)
    })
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

/// Does it begin like a file of a later format?
fn is_newer(file: &[u8]) -> bool {
    let Some(rest) = file.strip_prefix(b"WrOS book ") else {
        return false;
    };
    let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
    &rest[..digits] > b"1".as_slice()
}

/// Is the file itself bad? One from a newer WrOS isn't, and neither is one
/// that can't be read just now.
fn is_damage(e: &anyhow::Error) -> bool {
    let reading = e.downcast_ref::<std::io::Error>();
    !e.is::<Newer>() && reading.is_none_or(|e| e.kind() == ErrorKind::NotFound)
}

/// The bytes behind a line of [`wrapped`], and how long both are.
fn unwrapped(file: &[u8]) -> Result<(&[u8], usize)> {
    if is_newer(file) {
        return Err(Newer.into());
    }
    let end = file.iter().take(200).position(|&b| b == b'\n');
    let line = end.and_then(|end| std::str::from_utf8(&file[..end]).ok());
    let line = line.context("it doesn't begin like a WrOS book")?;
    let Some(rest) = line.strip_prefix(HEAD) else {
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
    let file = read_regular(path)?;
    Book::read(from_file(&file)?)
}

/// Which project this folder's book file is of. `None` if it can't be read.
pub fn project_of(root: &Path) -> Option<String> {
    let dir = root.join(DIR);
    let mut books = [BOOK, BEFORE].into_iter();
    books.find_map(|name| Some(read_book(&dir.join(name)).ok()?.project()))
}

/// Did a newer WrOS write a piece of these changes? Asked before anything on
/// the disk changes, whatever became of the book they belong to.
fn has_newer(mut changes: &[u8]) -> bool {
    loop {
        if is_newer(changes) {
            return true;
        }
        let Ok((_, len)) = unwrapped(changes) else {
            return false;
        };
        changes = &changes[len..];
    }
}

/// Damaged files are kept, each under a name of its own: somebody may still get
/// words out of them. Forget knows them by the end of their names.
fn keep_damaged(dir: &Path, name: &str) -> Result<()> {
    let away = free_for_damaged(dir, name)?;
    match fs::rename(dir.join(name), away) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e).context(KEEPING),
        _ => Ok(()),
    }
}

const KEEPING: &str = "keeping the damaged book file";

fn free_for_damaged(dir: &Path, name: &str) -> Result<PathBuf> {
    let stem = name.trim_end_matches(".wros");
    let mut away = dir.join(format!("{stem}.damaged.wros"));
    let mut n = 1;
    while is_something(&away).context(KEEPING)? {
        n += 1;
        away = dir.join(format!("{stem}-{n}.damaged.wros"));
    }
    Ok(away)
}

/// Is there more behind a piece that can't be read? A save that was cut off is
/// the last one, and the folder has its words.
fn goes_on(rest: &[u8]) -> bool {
    let head = HEAD.as_bytes();
    rest.get(1..)
        .is_some_and(|rest| rest.windows(head.len()).any(|at| at == head))
}

fn is_something(path: &Path) -> std::io::Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// The changes that were saved after the book, unless a newer WrOS wrote one.
fn changes_of(dir: &Path) -> Result<Vec<u8>> {
    let changes = bytes_at(&dir.join(CHANGES)).context(SHUT)?;
    let changes = changes.unwrap_or_default();
    if has_newer(&changes) {
        return Err(Newer).context(SHUT);
    }
    Ok(changes)
}

impl Store {
    /// Make the book file of a project that has none, from its folder.
    pub fn create(root: &Path) -> Result<Store> {
        // Two windows may both want to: whoever comes second finds the book.
        let storage = lock(root)?;
        if is_there_at(&storage.path) {
            bail!("this project has a book file already");
        }
        changes_of(&storage.path)?;
        Store::from_folder(root, storage)
    }

    fn from_folder(root: &Path, storage: Storage) -> Result<Store> {
        let mut out = Store {
            root: root.to_path_buf(),
            book: Book::new(),
            reader: Reader::default(),
            saved: VersionVector::new(),
            begins: VersionVector::new(),
            changes: 0,
            seen: Seen::default(),
            notice: None,
            storage,
        };
        let now = out.reader.read(root)?;
        out.book.take_in(&now, true)?;
        out.put_together()?;
        out.remember(&now)?;
        Ok(out)
    }

    /// Every book file is damaged. The folder still has the words, so there's a
    /// new one; only what the old ones knew of the past is gone.
    fn again(root: &Path, storage: Storage) -> Result<Store> {
        if !root.join("manuscript").is_dir() {
            bail!("{AWAY}");
        }
        for name in [BOOK, BEFORE, CHANGES] {
            keep_damaged(&storage.path, name)?;
        }
        let mut out = Store::from_folder(root, storage)?;
        out.notice =
            Some("The book file was damaged. It was made again from your folder.".to_string());
        Ok(out)
    }

    /// Open the book file. A damaged one falls back to the one before it, and
    /// then to the folder. One from a newer WrOS ([`Newer`]) or one that can't be read just now
    /// doesn't: then nothing on the disk changes.
    pub fn open(root: &Path) -> Result<Store> {
        let storage = lock(root)?;
        let dir = storage.path.clone();
        let before = dir.join(BEFORE);
        // Looked at beside a good book too: the next whole one would be
        // written over it.
        if is_newer(&first_bytes(&before).context(SHUT)?) {
            return Err(Newer).context(SHUT);
        }
        let changes = changes_of(&dir)?;
        let mut notice = None;
        let (book, whole) = match read_book(&dir.join(BOOK)) {
            Ok(book) => (book, true),
            Err(e) if is_damage(&e) && is_there_at(&dir) => match read_book(&before) {
                Ok(book) => {
                    notice =
                        Some("The book file was damaged. The one before it is open.".to_string());
                    (book, false)
                }
                Err(e) if is_damage(&e) => return Store::again(root, storage),
                Err(e) => return Err(e).context(SHUT),
            },
            Err(e) => return Err(e).context(SHUT),
        };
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
        // A change may have made it a book of a later format.
        book.check_format().context(SHUT)?;
        let mut seen: Seen = bytes_at(&dir.join(SEEN))
            .context(SHUT)?
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if seen.copy_texts.is_empty() && !seen.copies.is_empty() {
            for (text, (at, _)) in copies(&book.state()) {
                if seen.copies.contains_key(&at) {
                    seen.copy_texts.insert(at, text);
                }
            }
        }
        let mut out = Store {
            root: root.to_path_buf(),
            saved: book.version(),
            begins: book.begins(),
            changes: changes.len() as u64,
            book,
            reader: Reader::default(),
            seen,
            notice,
            storage,
        };
        if torn || !whole {
            if torn && (!whole || goes_on(rest)) {
                // A copy: until the whole book is saved, what could be read is
                // only in there.
                let kept = free_for_damaged(&dir, CHANGES)?;
                atomic::write(&kept, &changes).context(KEEPING)?;
                out.notice.get_or_insert_with(|| {
                    "The newest history in the book file was damaged. Your words are all there, \
                     and the damaged part was kept."
                        .to_string()
                });
            }
            if !whole {
                keep_damaged(&dir, BOOK)?;
            }
            out.put_together()?;
        }
        out.settle_copies();
        out.settle()?;
        out.go_on_forgetting()?;
        Ok(out)
    }

    /// A change from elsewhere stopped on its way into the folder. The files
    /// it was about get what the book says: the new words if the book was
    /// saved with them, else the old ones, and the change comes again. A file
    /// somebody wrote in since is left as it is.
    fn settle(&mut self) -> Result<()> {
        let path = self.storage_path().join(WRITING);
        let Some(note) = bytes_at(&path).context("reading what was being written")? else {
            return Ok(());
        };
        let note: Writing =
            serde_json::from_slice(&note).context("reading what was being written")?;
        let want = working(&self.book.state());
        let (folders, want) = (every_folder(&want), every_file(&want));
        let ours = |at: &String| may_write(&self.root, at).is_ok();
        for (at, marks) in note.iter().filter(|(at, _)| !at.ends_with('/') && ours(at)) {
            #[cfg(test)]
            tests::BEFORE_SETTLE.with(|change| {
                if let Some(change) = change.take() {
                    change();
                }
            });
            let relative = Path::new(at);
            let (parent, name) = relative
                .parent()
                .zip(relative.file_name())
                .context("missing file name")?;
            let held = match project_folder(&self.root, parent) {
                Ok(held) => Some(held),
                Err(e) if e.kind() == ErrorKind::NotFound => None,
                Err(e) => return Err(e).with_context(|| format!("reading {at}")),
            };
            let now = match &held {
                Some((_, dir)) => {
                    bytes_at(&dir.join(name)).with_context(|| format!("reading {at}"))?
                }
                None => None,
            };
            let want = want.get(at);
            if now.as_deref() == want.map(|t| t.as_bytes())
                || !marks.contains(&now.as_deref().map(mark_of))
            {
                continue;
            }
            match want {
                Some(text) => {
                    let (_held, dir) = match held {
                        Some(held) => held,
                        None => create_project_folder(&self.root, parent)?,
                    };
                    let seen = now.as_deref().map(Fingerprint::of_bytes);
                    // `Conflict`: somebody wrote in it just now. Their words stay.
                    save_regular_guarded(&dir.join(name), text, seen)?;
                }
                None => {
                    // As above, for whoever writes in it just now.
                    if let (Some(now), Some((_held, dir))) = (now, held) {
                        remove_same(&dir.join(name), &mark_of(&now))?;
                    }
                }
            }
        }
        let gone = note.keys().filter(|at| ours(at));
        for at in gone.filter_map(|at| at.strip_suffix('/')) {
            put_folder(&self.root, at, &folders)?;
        }
        fs::remove_file(&path)?;
        atomic::sync_parent(&path);
        Ok(())
    }

    pub(crate) fn storage_path(&self) -> &Path {
        &self.storage.path
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Is the project's own folder there? Another project can have come to
    /// stand in its place since this one was opened.
    fn check_there(&self) -> Result<()> {
        if !is_there(&self.root) || !self.storage.is_at(&self.root) {
            bail!("{AWAY}");
        }
        Ok(())
    }

    /// What the folder holds. A folder that went away while it was read, or
    /// before, says nothing: its words were not deleted.
    fn look(&mut self) -> Result<Working> {
        let there = |store: &Self| {
            store.check_there()?;
            if !store.root.join("manuscript").is_dir() {
                bail!("{AWAY}");
            }
            Ok(())
        };
        there(self)?;
        let now = self.reader.read(&self.root)?;
        there(self)?;
        Ok(now)
    }

    /// Take in what the folder says now, and save. With `files`, the small
    /// files too.
    pub fn take_in(&mut self, files: bool) -> Result<Taken> {
        if self.book.merged {
            self.save()?;
            self.settle()?;
            self.book.merged = false;
        }
        let mut now = self.look()?;
        let taken = self.book.take_in(&now, files)?;
        if !files {
            // A prose save can't vouch for settings it didn't take in.
            now.files = self.book.state().files;
        }
        self.save()?;
        self.remember(&now)?;
        Ok(taken)
    }

    /// The files represented in the last committed working-folder scan.
    pub fn seen_files(&self) -> impl Iterator<Item = &str> {
        self.seen.working.keys().map(String::as_str)
    }

    /// Put what's new on the disk. Safe at any moment: either all of it is
    /// there afterwards or none.
    pub fn save(&mut self) -> Result<()> {
        self.prepare_merge()?;
        self.persist()
    }

    // A caller can save before write_out. A stop between the two must
    // leave the same recovery note as a stop inside write_out.
    fn prepare_merge(&mut self) -> Result<()> {
        if self.book.merged {
            let there = self.look()?;
            let want = working(&self.book.state());
            let files = every_file(&there);
            self.check_seen(&files, &every_folder(&there))?;
            self.note_write(
                &files,
                &every_file(&want),
                &every_folder(&there),
                &every_folder(&want),
            )?;
        }
        Ok(())
    }

    fn check_seen(
        &self,
        files: &BTreeMap<String, String>,
        folders: &BTreeSet<String>,
    ) -> Result<()> {
        if folders != &self.seen.folders
            || files.len() != self.seen.working.len()
            || files
                .iter()
                .any(|(at, text)| self.seen.working.get(at) != Some(&mark_of(text.as_bytes())))
        {
            bail!("The project changed while it was being saved.");
        }
        Ok(())
    }

    fn persist(&mut self) -> Result<()> {
        let now = self.book.version();
        // Another book may stand in the place of the one that was saved: a
        // newer one from elsewhere, one that forgot its past, or a trimmed one.
        // As a change it would be mixed with the old one, or leave it whole.
        if !within(&self.saved, &now) || self.book.begins() != self.begins {
            return self.snapshot();
        }
        if now == self.saved {
            return Ok(());
        }
        let path = self.storage_path().join(CHANGES);
        // Writing to a pipe there would wait for a reader, and through a link
        // it would change another file. A whole book takes the place of both.
        let size = match fs::symlink_metadata(&path) {
            Ok(m) if m.is_file() => m.len(),
            Ok(_) => return self.snapshot(),
            Err(_) => 0,
        };
        if size != self.changes || size > TOGETHER {
            return self.snapshot();
        }
        let new = wrapped(&self.book.since(&self.saved)?);
        let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
        if let Err(e) = file.write_all(&new).and_then(|()| file.sync_data()) {
            // Half a piece would hide the ones that come after it. If it
            // can't go, the next save is a whole book.
            let _ = file.set_len(size);
            return Err(e).context("saving the book file");
        }
        if size == 0 {
            atomic::sync_parent(&path);
        }
        self.changes = size + new.len() as u64;
        self.saved = now;
        Ok(())
    }

    /// Write the whole book as one file, and keep the one it replaces.
    pub fn put_together(&mut self) -> Result<()> {
        self.prepare_merge()?;
        self.snapshot()
    }

    fn snapshot(&mut self) -> Result<()> {
        let dir = self.storage_path();
        let path = dir.join(BOOK);
        let new = to_file(&self.book)?;
        if let Some(old) = bytes_at(&path).context("keeping the book before")? {
            match from_file(&old) {
                Ok(_) => {
                    atomic::write(&dir.join(BEFORE), &old).context("keeping the book before")?
                }
                Err(e) if e.is::<Newer>() => return Err(e).context(SHUT),
                Err(_) => {}
            }
        }
        atomic::write(&path, &new).context("saving the book file")?;
        // Trust it only once it was read back.
        read_book(&path).context("the book file that was just saved can't be read")?;
        match fs::remove_file(dir.join(CHANGES)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        self.changes = 0;
        self.saved = self.book.version();
        self.begins = self.book.begins();
        Ok(())
    }

    /// Put this book in the place of the one before it, which has a past.
    pub(crate) fn forget_the_one_before(&self) -> Result<()> {
        let path = self.storage_path().join(BEFORE);
        atomic::write(&path, &to_file(&self.book)?).context("replacing the book before")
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
        let mut seen = self.write_copies()?;
        seen.working = working;
        seen.folders = every_folder(now);
        if seen != self.seen {
            let path = self.storage_path().join(SEEN);
            atomic::write(&path, &serde_json::to_vec_pretty(&seen)?)?;
            self.seen = seen;
        }
        Ok(())
    }

    /// Does the folder hold what it held when the book was last saved?
    pub fn is_current(&mut self) -> Result<bool> {
        self.check_there()?;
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
        Ok(every_folder(&now) == self.seen.folders
            && known.clone().count() == marks.len()
            && known.into_iter().all(|(at, m)| marks.get(at) == Some(m)))
    }

    fn note_write(
        &self,
        there: &BTreeMap<String, String>,
        want: &BTreeMap<String, String>,
        had: &BTreeSet<String>,
        folders: &BTreeSet<String>,
    ) -> Result<bool> {
        let mut note = Writing::new();
        for at in there.keys().chain(want.keys()) {
            let (old, new) = (there.get(at), want.get(at));
            if old != new {
                let mark = |t: Option<&String>| t.map(|t| mark_of(t.as_bytes()));
                note.insert(at.clone(), [mark(old), mark(new)]);
            }
        }
        for at in had.symmetric_difference(folders) {
            note.insert(format!("{at}/"), [None, None]);
        }
        for at in note.keys() {
            may_write(&self.root, at)?;
        }
        let writing = self.storage_path().join(WRITING);
        if !note.is_empty() {
            atomic::write(&writing, &serde_json::to_vec_pretty(&note)?)
                .context("noting what is about to be written")?;
        }
        Ok(!note.is_empty())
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
        self.publish(false, |path, text, _| write(path, text))
    }

    fn publish(
        &mut self,
        taking_copy: bool,
        mut write: impl FnMut(&Path, Option<&str>, Option<&str>) -> Result<()>,
    ) -> Result<Vec<String>> {
        // A folder with only the book file in it gets the whole project.
        self.check_there()?;
        let there = self.reader.read(&self.root)?;
        let intended = working(&self.book.state());
        let want = &intended;
        let (had, folders) = (every_folder(&there), every_folder(want));
        let (there, want) = (every_file(&there), every_file(want));
        if self.book.merged || taking_copy {
            self.check_seen(&there, &had)?;
        }
        let writing = self.storage_path().join(WRITING);
        let noted = self.note_write(&there, &want, &had, &folders)?;
        // Somebody may type between the look and the write. Their words win.
        // And a copy of the project that came in its place says the same.
        let root = self.root.clone();
        let still = |at: &str| -> Result<()> {
            self.check_there()?;
            let now = bytes_at(&root.join(at)).with_context(|| format!("reading {at}"))?;
            if now.as_deref() != there.get(at).map(|t| t.as_bytes()) {
                bail!("{at} was changed just now");
            }
            Ok(())
        };
        let mut done = Vec::new();
        // A project may have no scene yet, and a chapter neither.
        create_project_folder(&self.root, Path::new("manuscript"))?;
        for at in folders.difference(&had) {
            put_folder(&self.root, at, &folders)?;
        }
        // New words first: a power loss in between leaves too much, not too
        // little.
        for (at, text) in &want {
            if there.get(at) != Some(text) {
                still(at)?;
                write(
                    &self.root.join(at),
                    Some(text),
                    there.get(at).map(String::as_str),
                )?;
                done.push(at.clone());
            }
        }
        for at in there.keys().filter(|at| !want.contains_key(*at)) {
            still(at)?;
            write(&self.root.join(at), None, there.get(at).map(String::as_str))?;
            done.push(at.clone());
        }
        for at in had.difference(&folders) {
            self.check_there()?;
            put_folder(&self.root, at, &folders)?;
        }
        self.look()?;
        self.persist()?;
        self.book.merged = false;
        // A later edit is still due to be taken in.
        self.remember(&intended)?;
        if noted {
            fs::remove_file(&writing)?;
        }
        Ok(done)
    }

    /// Every plain copy that isn't what WrOS wrote there.
    pub fn edited_copies(&self) -> Result<Vec<Edited>> {
        let mut out = Vec::new();
        let state = self.book.state();
        let current = copies(&state);
        for (at, text) in &self.seen.copy_texts {
            let Some((place, wrote)) = current.get(text).filter(|_| !text.is_empty()) else {
                continue;
            };
            let Some(mark) = self.seen.copies.get(at) else {
                continue;
            };
            no_copy_link(&self.root, at)?;
            let Some(now) = read_regular(&self.root.join(at))
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok())
            else {
                continue;
            };
            if mark_of(now.as_bytes()) != *mark && (at != place || now != *wrote) {
                out.push(Edited {
                    text: text.clone(),
                    file: at.clone(),
                    typst: now,
                    original: mark_of(state.texts[text].typst.as_bytes()),
                });
            }
        }
        Ok(out)
    }

    /// Is this file a plain copy, just as WrOS wrote it?
    pub fn is_plain_copy(&self, at: &str) -> bool {
        let now = read_regular(&self.root.join(at));
        let mark = self.seen.copies.get(at);
        now.is_ok_and(|now| mark == Some(&mark_of(&now)))
    }

    /// Write the plain copies that changed.
    fn write_copies(&mut self) -> Result<Seen> {
        let done = self.write_changed_copies();
        if done.is_err() {
            self.settle_copies();
        }
        done
    }

    /// The copies are written before it's noted what they say. If WrOS stopped
    /// in between, one that says what the book says is its own, not somebody's
    /// work.
    fn settle_copies(&mut self) {
        for (text, (at, wrote)) in copies(&self.book.state()) {
            let mark = mark_of(wrote.as_bytes());
            if self.seen.copies.get(&at) != Some(&mark)
                && read_regular(&self.root.join(&at)).is_ok_and(|now| mark_of(&now) == mark)
            {
                self.seen.copies.insert(at.clone(), mark);
                self.seen.copy_texts.insert(at, text);
            }
        }
    }

    fn write_changed_copies(&self) -> Result<Seen> {
        let mut seen = Seen {
            working: self.seen.working.clone(),
            folders: self.seen.folders.clone(),
            ..Seen::default()
        };
        let current = copies(&self.book.state());
        for (text, (at, new)) in &current {
            no_copy_link(&self.root, at)?;
            let mark = mark_of(new.as_bytes());
            let relative = Path::new(at);
            let parent = relative.parent().context("missing copy folder")?;
            let (_held, dir) = create_project_folder(&self.root, parent)?;
            let path = dir.join(relative.file_name().context("missing copy name")?);
            let before = self.seen.copies.get(at);
            let changed_owner = self.seen.copy_texts.get(at).is_some_and(|old| old != text);
            if before != Some(&mark) || changed_owner || !path.exists() {
                let Ok(there) = bytes_at(&path) else {
                    // It may be somebody's work. The next change tries again.
                    seen.keep_copy(&self.seen, at);
                    continue;
                };
                let mut read = there.as_deref().map(Fingerprint::of_bytes);
                let there_mark = there.as_deref().map(mark_of);
                if let Some(there) = there.as_deref()
                    && there_mark.as_ref() != before
                    && (changed_owner || there_mark.as_ref() != Some(&mark))
                {
                    // Somebody worked in it. It waits until they were asked.
                    // Without its text there's nobody to ask, and the place is
                    // another one's now.
                    let owner = self.seen.copy_texts.get(at);
                    if before.is_some() && owner.is_none_or(|old| current.contains_key(old)) {
                        seen.keep_copy(&self.seen, at);
                        continue;
                    }
                    // A book made again has new IDs for the same words.
                    if !std::str::from_utf8(there).is_ok_and(|old| same_words(old, new)) {
                        set_aside(&path)?;
                        read = None;
                    }
                }
                if save_regular_guarded(&path, new, read)? != SaveOutcome::Written {
                    // Somebody saved in it just now. They're asked too.
                    seen.keep_copy(&self.seen, at);
                    continue;
                }
            }
            seen.copies.insert(at.clone(), mark);
            seen.copy_texts.insert(at.clone(), text.clone());
        }
        for (at, mark) in &self.seen.copies {
            no_copy_link(&self.root, at)?;
            if seen.copies.contains_key(at) {
                continue;
            }
            let relative = Path::new(at);
            let parent = relative.parent().context("missing copy folder")?;
            let (_held, dir) = match project_folder(&self.root, parent) {
                Ok(held) => held,
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            let file = dir.join(relative.file_name().context("missing copy name")?);
            match bytes_at(&file) {
                Ok(None) => {}
                Ok(Some(bytes)) if mark_of(&bytes) == *mark && remove_same(&file, mark)? => {
                    // Folders with nothing left in them go too.
                    prune_folders(
                        &self.root,
                        parent.to_str().context("invalid copy folder")?,
                        |_| false,
                    )?;
                }
                _ => seen.keep_copy(&self.seen, at),
            }
        }
        Ok(seen)
    }

    fn check_offer(&self, edited: &Edited) -> Result<()> {
        self.check_there()?;
        no_copy_link(&self.root, &edited.file)?;
        let state = self.book.state();
        let same_text = self.seen.copy_texts.get(&edited.file) == Some(&edited.text)
            && state.texts.get(&edited.text).is_some_and(|text| {
                !text.gone && mark_of(text.typst.as_bytes()) == edited.original
            });
        if !same_text
            || !bytes_at(&self.root.join(&edited.file))?
                .is_some_and(|bytes| bytes == edited.typst.as_bytes())
        {
            return Err(StaleCopy.into());
        }
        Ok(())
    }

    /// The changed copy goes into the book and into the project's folder. The
    /// folder must hold what the book has: take it in first. If this fails,
    /// open the book file again; the copy is still there to ask about.
    pub fn take_copy(
        &mut self,
        edited: &Edited,
        mut write: impl FnMut(&Path, Option<&str>) -> Result<()>,
    ) -> Result<Vec<String>> {
        self.take_copy_checked(edited, |path, text, _| write(path, text))
    }

    /// Also pass the expected old text so the caller can guard publication.
    pub fn take_copy_checked(
        &mut self,
        edited: &Edited,
        write: impl FnMut(&Path, Option<&str>, Option<&str>) -> Result<()>,
    ) -> Result<Vec<String>> {
        self.check_offer(edited)?;
        let words = without_head(&edited.typst, &edited.file);
        self.book.take_copy(&edited.text, words)?;
        // From here on it's the book's own words, so it may be written over.
        let mark = mark_of(edited.typst.as_bytes());
        self.seen.copies.insert(edited.file.clone(), mark);
        self.publish(true, write)
    }

    /// The changed copy stays out of the book. It's kept beside the new one.
    pub fn leave_copy(&mut self, edited: &Edited) -> Result<()> {
        self.check_offer(edited)?;
        for (at, _) in copies(&self.book.state()).into_values() {
            no_copy_link(&self.root, &at)?;
        }
        let relative = Path::new(&edited.file);
        let parent = relative.parent().context("missing copy folder")?;
        let (_held, dir) = project_folder(&self.root, parent)?;
        set_aside(&dir.join(relative.file_name().context("missing copy name")?))?;
        self.seen.copies.remove(&edited.file);
        self.seen.copy_texts.remove(&edited.file);
        self.seen = self.write_copies()?;
        let path = self.storage_path().join(SEEN);
        atomic::write(&path, &serde_json::to_vec_pretty(&self.seen)?)
    }
}

/// Each working file and what it says.
pub(crate) fn every_file(w: &Working) -> BTreeMap<String, String> {
    let prose = w.prose().into_iter().map(|(at, p)| (at, p.raw()));
    let files = w.files.iter().map(|(a, t)| (a.clone(), t.clone()));
    prose.chain(files).collect()
}

/// The folder of each chapter, with scenes in it or without. Scenes can also
/// be in none.
fn every_folder(w: &Working) -> BTreeSet<String> {
    let places = w.folders.iter().map(|f| f.place.clone());
    places.filter(|p| p != "manuscript").collect()
}

/// Make the folder of a chapter in `want`, or take away one that isn't: left
/// there empty, it would be a new chapter. One with anything in it stays.
fn put_folder(root: &Path, place: &str, want: &BTreeSet<String>) -> Result<()> {
    if want.contains(place) {
        create_project_folder(root, Path::new(place)).with_context(|| format!("making {place}"))?;
        return Ok(());
    }
    prune_folders(root, place, |at| at == "manuscript" || want.contains(at))
}

/// The part it was in goes too, if nothing else is in there.
fn prune_folders(root: &Path, mut place: &str, keep: impl Fn(&str) -> bool) -> Result<()> {
    while !place.is_empty() && !keep(place) {
        let (above, name) = place.rsplit_once('/').unwrap_or(("", place));
        let (_held, dir) = match project_folder(root, Path::new(above)) {
            Ok(held) => held,
            Err(e) if e.kind() == ErrorKind::NotFound => break,
            Err(e) => return Err(e).with_context(|| format!("looking for {place}")),
        };
        match fs::remove_dir(dir.join(name)) {
            Err(e) if e.kind() != ErrorKind::NotFound => break,
            _ => place = above,
        }
    }
    Ok(())
}

/// A book from elsewhere says where its words go, and it could say anything.
/// They stay in the project's folder, with the files the book is for. A folder
/// ends in `/`.
fn may_write(root: &Path, at: &str) -> Result<()> {
    let place = at.strip_suffix('/');
    if !place.map_or_else(|| is_file_of_a_project(at), is_chapter_of_a_project) {
        bail!("the book has a file for {at}, and that isn't a place for it");
    }
    no_copy_link(root, place.unwrap_or(at))
}

fn no_copy_link(root: &Path, at: &str) -> Result<()> {
    if at.split('/').any(|part| matches!(part, "" | "." | ".."))
        || cfg!(windows) && at.contains(['\\', ':'])
    {
        bail!("The file must be inside the project.");
    }
    let mut path = root.to_path_buf();
    for part in at.split('/') {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_symlink() => {
                bail!("{at} is behind a link to somewhere else, so it can't be written");
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => break,
            Err(e) => return Err(e).with_context(|| format!("looking for {at}")),
        }
    }
    Ok(())
}

/// How a file begins. Nothing, if there is no such file.
fn first_bytes(path: &Path) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    match open_regular(path) {
        Ok(file) => file.take(32).read_to_end(&mut out)?,
        Err(e) if is_missing(&e) => 0,
        Err(e) => return Err(e),
    };
    Ok(out)
}

/// What a file holds, or `None` if there is no such file.
pub(crate) fn bytes_at(path: &Path) -> Result<Option<Vec<u8>>> {
    match read_regular(path) {
        Ok(now) => Ok(Some(now)),
        Err(e) if is_missing(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

pub(crate) fn read_regular(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open_regular(path)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn is_missing(e: &anyhow::Error) -> bool {
    e.downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == ErrorKind::NotFound)
}

/// Remove a file that still says this. Another program can save in it between
/// a look and the end of it, so it's moved out of the way first, and what was
/// moved is looked at. `false`: somebody wrote in it, and it's back.
fn remove_same(path: &Path, mark: &str) -> Result<bool> {
    let away = atomic::temp_path(path);
    atomic::publish_new(path, &away)?;
    if read_regular(&away).is_ok_and(|b| mark_of(&b) == mark) {
        fs::remove_file(&away)?;
        return Ok(true);
    }
    atomic::publish_new(&away, path).with_context(|| {
        let (path, away) = (path.display(), away.display());
        format!("another program keeps saving {path}. An earlier version of it is {away}")
    })?;
    Ok(false)
}

fn same_words(a: &str, b: &str) -> bool {
    let words = |t: &str| -> Vec<String> {
        let lines = t.lines().filter(|l| {
            !crate::doc::scene_in(l)
                .is_some_and(|id| id.len() == 10 && id.bytes().all(|b| b.is_ascii_alphanumeric()))
        });
        lines.map(str::to_string).collect()
    };
    words(a) == words(b)
}

/// Rename a file that isn't ours to a name that's free.
fn set_aside(path: &Path) -> Result<()> {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    for n in 1..1000 {
        let to = path.with_file_name(format!("{stem}.changed-{n}.typ"));
        match atomic::publish_new(path, &to) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            result => return result.with_context(|| format!("keeping {}", path.display())),
        }
    }
    bail!("too many changed copies of {}", path.display())
}

#[cfg(all(test, target_os = "linux"))]
thread_local! {
    static UNLOCKED_DRIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn try_storage_lock(file: &File) -> std::result::Result<(), fs::TryLockError> {
    #[cfg(all(test, target_os = "linux"))]
    if UNLOCKED_DRIVE.get() {
        return Err(fs::TryLockError::Error(ErrorKind::Unsupported.into()));
    }
    file.try_lock()
}

fn lock(root: &Path) -> Result<Storage> {
    let (directory, path) = create_project_folder(root, Path::new(DIR))
        .context("Opening the project's storage folder")?;
    // A drive that cannot lock a file still needs to keep an old worker
    // and its replacement from writing in the same process.
    #[cfg(target_os = "linux")]
    let local = LocalWriter::hold(&directory)?;
    let file = grimoire_core::book_copy::open_project_lock(&path.join("lock"))?;
    match try_storage_lock(&file) {
        Err(fs::TryLockError::WouldBlock) => Err(Busy.into()),
        // A drive without locks has one writer, or has to do without.
        _ => Ok(Storage {
            path,
            _directory: directory,
            _lock: Alone(file),
            #[cfg(target_os = "linux")]
            local,
        }),
    }
}

/// Definitions a copy needs to stand by itself, on one line at its top.
fn head_of(at: &str) -> String {
    let up = "../".repeat(at.matches('/').count().saturating_sub(1));
    format!("#import \"{up}wros.typ\": *; #show: wros\n")
}

fn without_head<'a>(copy: &'a str, at: &str) -> &'a str {
    let head = head_of(at);
    let Some(rest) = copy.strip_prefix(head.trim_end()) else {
        return copy;
    };
    match rest.strip_prefix(';') {
        Some(words) => words.trim_start_matches([' ', '\t']),
        None if rest.is_empty() => rest,
        None if rest.starts_with('\n') || rest.starts_with("\r\n") => {
            rest.strip_prefix("\r\n").unwrap_or(&rest[1..])
        }
        None => copy,
    }
}

/// Where the copy of a text is. A folder named like a copy gets a longer name,
/// so that *Maps* and *Maps.typ* can stand side by side.
fn copy_at(place: &str) -> String {
    let mut at = COPIES.to_string();
    let mut names = place.split('/').peekable();
    while let Some(name) = names.next() {
        at.push('/');
        at.push_str(name);
        let mut stem = name;
        while let Some(shorter) = stem.strip_suffix(".d") {
            stem = shorter;
        }
        if names.peek().is_some() && stem.ends_with(".typ") {
            at.push_str(".d");
        }
    }
    at + ".typ"
}

/// Each text that isn't gone, by ID: the place of its copy, and what it says.
pub(crate) fn copies(state: &State) -> BTreeMap<String, (String, String)> {
    let mut out: BTreeMap<String, (String, String)> = BTreeMap::new();
    for (id, t) in state.texts.iter().filter(|(_, t)| !t.gone) {
        let place = match t.kind {
            Kind::Page => t.place.strip_suffix(".md").unwrap_or(&t.place),
            Kind::Chapter => &t.place,
        };
        let at = copy_at(place);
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
