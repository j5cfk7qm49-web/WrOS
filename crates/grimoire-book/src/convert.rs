//! An old project becomes a new one, in a new folder. The old folder stays as
//! it is, with one small note in it that says where the new one went.

use crate::store::{COPIES, Store, bytes_at, had_one, is_there, project_of, read_regular};
use crate::working::Reader;
use anyhow::{Context, Result, bail};
#[cfg(not(test))]
use grimoire_core::paths::data_dir;
use grimoire_core::{atomic, book_copy, project::Project, projects_shelf, recovery};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(test)]
use tests::data_dir;

/// The note in the old project's folder.
const NOTE: &str = ".grimoire/moved-to-new-format.json";
/// The list this computer keeps, for when the note is gone.
const LIST: &str = "moved-to-new-format.json";
const MARKER: &str = ".wros-converting";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Moved {
    old: PathBuf,
    /// The old project's own ID, if it has one: its folder may be renamed.
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    source: Option<SourceDirectory>,
    new: PathBuf,
    /// Written before anything is made. The power can go at any moment, so then
    /// only the new folder itself says whether it appeared.
    #[serde(default)]
    trying: bool,
    /// Where it's made until then.
    #[serde(default)]
    hidden: Option<PathBuf>,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    staging: Option<SourceDirectory>,
    /// The ID of the new project, once it has one. Another project may get the
    /// folder's name first.
    #[serde(default)]
    project: Option<String>,
}

/// A local folder keeps this identity if it is renamed on the same drive.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SourceDirectory {
    device: u64,
    inode: u64,
    born: Option<std::time::SystemTime>,
}

/// The drive can have another number after a restart. The folder keeps its own.
impl PartialEq for SourceDirectory {
    fn eq(&self, other: &Self) -> bool {
        (self.inode, self.born) == (other.inode, other.born)
    }
}

impl Eq for SourceDirectory {}

fn source_directory(old: &Path) -> Option<SourceDirectory> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = fs::symlink_metadata(old).ok()?;
        if !meta.is_dir() {
            return None;
        }
        Some(SourceDirectory {
            device: meta.dev(),
            inode: meta.ino(),
            born: meta.created().ok(),
        })
    }
    #[cfg(not(unix))]
    {
        let _ = old;
        None
    }
}

impl Moved {
    fn same_source(&self, old: &Path, id: Option<&str>) -> bool {
        match self.id.as_deref() {
            Some(known) => id == Some(known) && !self.is_beside(old),
            None => match &self.source {
                Some(source) => source_directory(old).as_ref() == Some(source),
                None => !cfg!(unix) && self.old == old,
            },
        }
    }

    /// A folder that was copied by hand has the same ID as the one that moved,
    /// which is still in its place.
    fn is_beside(&self, old: &Path) -> bool {
        self.source.as_ref().is_some_and(|known| {
            source_directory(&self.old).as_ref() == Some(known)
                && source_directory(old).as_ref() != Some(known)
        })
    }

    fn is_a_try_at(&self, old: &Path) -> bool {
        if !self.trying {
            return false;
        }
        // A rename keeps the source's identity even if another project takes its name.
        if self
            .source
            .as_ref()
            .is_some_and(|known| source_directory(old).as_ref() == Some(known))
        {
            return true;
        }
        ((self.source.is_none() && self.old == old) || matches!(self.old.try_exists(), Ok(false)))
            && self.same_source(old, projects_shelf::project_id_of(old).as_deref())
    }

    fn clear_staging(&self) -> Result<()> {
        let Some(path) = &self.hidden else {
            return Ok(());
        };
        let missing = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
        let clearing = || {
            format!(
                "The unfinished copy in {} could not be cleared.",
                path.display()
            )
        };
        match path.symlink_metadata() {
            Ok(meta) if !meta.is_dir() => return Ok(()),
            Err(e) if missing(&e) => return Ok(()),
            found => {
                found.with_context(clearing)?;
            }
        }
        let ours = if let Some(staging) = &self.staging {
            source_directory(path).as_ref() == Some(staging)
        } else if let Some(token) = &self.token {
            match path.join(format!("{MARKER}-{token}")).symlink_metadata() {
                Ok(meta) => meta.is_file(),
                Err(e) if missing(&e) => false,
                Err(e) => return Err(e).with_context(clearing),
            }
        } else {
            // An older attempt had no wrapper.
            self.project.is_some() && project_of(path) == self.project
        };
        if ours {
            fs::remove_dir_all(path).with_context(clearing)?;
        }
        Ok(())
    }

    fn clear_unpublished_note(&self, old: &Path) -> Result<()> {
        if self.token.is_some()
            && note(old).is_some_and(|pending| pending.trying && pending.token == self.token)
        {
            let path = old.join(NOTE);
            match fs::remove_file(&path) {
                Ok(()) => atomic::sync_parent(&path),
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    fn happened(&self) -> bool {
        if !self.trying {
            return true;
        }
        // One that can't be read just now may well be it.
        let same = |id| self.project == Some(id);
        self.project.is_some() && is_there(&self.new) && project_of(&self.new).is_none_or(same)
    }
}

/// What stands in the way: a file, and what's the matter with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsettled {
    pub what: String,
    pub why: String,
}

/// How far it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Copying { files: u64 },
    Building,
    Checking,
}

/// Is this a project that keeps its words only in the folder?
pub fn is_old(root: &Path) -> bool {
    projects_shelf::is_book(root) && !is_there(root) && !had_one(root)
}

fn list() -> Result<(PathBuf, Vec<Moved>)> {
    let path = data_dir().join(LIST);
    match bytes_at(&path)? {
        Some(b) => Ok((
            path,
            serde_json::from_slice(&b).context("reading the list")?,
        )),
        None => Ok((path, Vec::new())),
    }
}

/// Did this project move? Looks only at the note, so it's quick enough to ask
/// at every turn.
pub fn has_moved(old: &Path) -> bool {
    old.join(NOTE).is_file()
}

fn note(old: &Path) -> Option<Moved> {
    serde_json::from_slice(&read_regular(&old.join(NOTE)).ok()?).ok()
}

/// Can the same computer resume a move that stopped before publishing?
pub fn can_move(old: &Path) -> bool {
    is_old(old)
        && (!has_moved(old)
            || note(old).is_some_and(|pending| pending.is_a_try_at(old) && !pending.happened()))
        // Somebody may have deleted the note.
        && moved_to(old).is_none()
}

/// Where this project went, if it was moved before.
pub fn moved_to(old: &Path) -> Option<PathBuf> {
    if let Some(moved) = note(old).filter(Moved::happened) {
        return Some(moved.new);
    }
    let id = projects_shelf::project_id_of(old);
    let same = |m: &Moved| m.same_source(old, id.as_deref()) && m.happened();
    list().ok()?.1.into_iter().rev().find(same).map(|m| m.new)
}

/// Everything that has to be settled first. Nobody could tell afterwards which
/// words were meant.
pub fn unsettled(p: &Project) -> Result<Vec<Unsettled>> {
    let mut out: Vec<_> = unsettled_recovery(p).collect();
    let mut say = |what: String, why: &str| {
        out.push(Unsettled {
            what,
            why: why.into(),
        });
    };
    for (at, why) in Reader::default().read(&p.root)?.left {
        say(at, &why);
    }
    if fs::symlink_metadata(p.root.join(COPIES)).is_ok() {
        say(
            format!("{COPIES}/"),
            "needs another name: WrOS keeps its plain copies in a folder called that",
        );
    }
    let mut dirs = vec![p.root.join("manuscript")];
    while let Some(dir) = dirs.pop() {
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with(".grimoire-moving-") {
                let at = e.path();
                let at = at.strip_prefix(&p.root).unwrap_or(&at);
                say(
                    at.display().to_string(),
                    "was being moved when WrOS stopped",
                );
            } else if e.file_type().is_ok_and(|t| t.is_dir()) {
                dirs.push(e.path());
            }
        }
    }
    Ok(out)
}

fn unsettled_recovery(p: &Project) -> impl Iterator<Item = Unsettled> + '_ {
    recovery::pending(p).into_iter().map(|one| {
        let at = one.scene.strip_prefix(&p.root).unwrap_or(&one.scene);
        Unsettled {
            what: at.display().to_string(),
            why: "has recovered words to decide about".into(),
        }
    })
}

fn require_settled(first: Option<Unsettled>) -> Result<()> {
    if let Some(first) = first {
        bail!("Settle this before moving: {} {}", first.what, first.why);
    }
    Ok(())
}

/// Where the new project goes: beside the old one.
pub fn place_for(old: &Path) -> Result<PathBuf> {
    let (dir, name) = (old.parent(), old.file_name());
    let (dir, name) = dir
        .zip(name)
        .context("this project has no folder beside it")?;
    let name = format!("{} (new)", name.to_string_lossy());
    Ok(projects_shelf::free_destination(dir, &name))
}

/// Where it's made: beside it, under a hidden name that nothing has yet.
fn hidden_for(new: &Path) -> PathBuf {
    let (dir, name) = (new.parent(), new.file_name().unwrap_or_default());
    let name = format!(".{}.moving", name.to_string_lossy());
    projects_shelf::free_destination(dir.unwrap_or(Path::new("")), &name)
}

#[cfg(all(test, target_os = "linux"))]
thread_local! {
    static NO_FOLDER_LOCK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Make the new project. It appears in one step, after every word was
/// compared; stopped before that, nothing is left.
pub fn convert(old: &Path, stop: &AtomicBool, step: &mut dyn FnMut(Step)) -> Result<PathBuf> {
    let old = &std::path::absolute(old)?;
    // Hold the old directory across the whole move. A second window
    // must not mistake an active staging folder for an abandoned one.
    #[cfg(target_os = "linux")]
    let _moving = {
        let held = crate::alone::Alone::new(File::open(old)?);
        #[cfg(test)]
        let held = match NO_FOLDER_LOCK.get() {
            true => Err(fs::TryLockError::Error(
                std::io::ErrorKind::Unsupported.into(),
            )),
            false => held,
        };
        match held {
            Err(fs::TryLockError::WouldBlock) => bail!("This project is already being moved."),
            // A drive without locks has one writer, or has to do without.
            held => held.ok(),
        }
    };
    if is_there(old) {
        bail!("this project is in the new format already");
    }
    if had_one(old) {
        bail!("This project already used the new format. Its project file is missing.");
    }
    if let Some(new) = moved_to(old) {
        bail!("this project was moved already, to {}", new.display());
    }
    let project = Project::load(old)?;
    require_settled(unsettled(&project)?.into_iter().next())?;
    // A pending name alone could belong to somebody else.
    // The list may be lost while the note in the project is still there.
    let left = note(old).filter(|m| !m.happened());
    let before = list()?.1.into_iter().chain(left);
    let before = before.filter(|m| m.is_a_try_at(old));
    for pending in before {
        pending.clear_staging()?;
        pending.clear_unpublished_note(old)?;
    }
    let new = place_for(old)?;
    let mut moved = Moved {
        old: old.clone(),
        id: projects_shelf::project_id_of(old),
        source: source_directory(old),
        staging: None,
        hidden: Some(hidden_for(&new)),
        token: Some(crate::fresh_id()),
        new,
        trying: true,
        project: None,
    };
    remember(&moved)?;
    if let Err(e) = make(&mut moved, stop, step) {
        moved.clear_staging()?;
        moved.clear_unpublished_note(old)?;
        give_up(&moved)?;
        return Err(e);
    }
    moved.trying = false;
    let ours = note(old).is_some_and(|pending| pending.trying && pending.token == moved.token);
    if moved.clear_staging().is_ok() {
        moved.hidden = None;
        moved.token = None;
        moved.staging = None;
    }
    // The pending note already blocks sync. The finished note also remembers
    // the destination if the new project is moved away later.
    let _ = remember(&moved);
    if ours {
        let _ = atomic::write(&old.join(NOTE), &serde_json::to_vec_pretty(&moved)?);
    }
    Ok(moved.new)
}

fn make(moved: &mut Moved, stop: &AtomicBool, step: &mut dyn FnMut(Step)) -> Result<()> {
    let hidden = moved.hidden.clone().context("it has no place yet")?;
    fs::create_dir(&hidden)?;
    let token = moved.token.as_deref().context("missing conversion ID")?;
    let marker = hidden.join(format!("{MARKER}-{token}"));
    File::create_new(&marker)?;
    moved.staging = source_directory(&hidden);
    // A failed cleanup may remove the marker before something else stops it.
    remember(moved)?;
    let project = hidden.join("project");
    let at = project.as_path();
    let old = &moved.old.clone();
    let files = book_copy::ConversionFiles::read(old, stop)?;
    // Anything that gets saved from here is caught by the inventory recheck.
    let source = Project::load(old)?;
    require_settled(unsettled(&source)?.into_iter().next())?;
    book_copy::copy_book_without_sync_identity(old, at, stop, &mut |p| {
        step(Step::Copying { files: p.files });
    })?;
    #[cfg(test)]
    tests::AFTER_COPY.with(|flag| assert!(!flag.replace(false), "interrupted after copying"));
    // It's a project of its own from here on.
    for own in [".grimoire/project-id", ".grimoire/book-id"] {
        match fs::remove_file(at.join(own)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    let stopped = || -> Result<()> {
        if stop.load(Ordering::Relaxed) {
            bail!("stopped. Nothing was changed");
        }
        Ok(())
    };
    stopped()?;
    step(Step::Building);
    moved.project = Some(Store::create(at)?.book.project());
    stopped()?;
    step(Step::Checking);
    files.check(old, at, stop)?;
    same_words(old, at)?;
    grimoire_core::project::keep_title(&source, at)?;
    #[cfg(test)]
    tests::AFTER_COMPARE.with(|add| {
        if let Some(add) = add.take() {
            add(old);
        }
    });
    stopped()?;
    // In the list first, so that a power loss right after the new folder
    // appears can't lead to a second one.
    remember(moved)?;
    // A window whose save had to wait may leave a recovery copy during the checks.
    require_settled(unsettled_recovery(&source).next())?;
    stopped()?;
    leave_pending_note(moved)?;
    stopped()?;
    book_copy::rename_new(at, &moved.new)?;
    atomic::sync_parent(&moved.new);
    #[cfg(test)]
    tests::AFTER_PUBLISH.with(|flag| assert!(!flag.replace(false), "interrupted after publishing"));
    Ok(())
}

fn leave_pending_note(moved: &Moved) -> Result<()> {
    let (held, folder) = book_copy::create_project_folder(&moved.old, Path::new(".grimoire"))?;
    let path = folder.join("moved-to-new-format.json");
    let mut stage = tempfile::NamedTempFile::new_in(&folder)?;
    stage.write_all(&serde_json::to_vec_pretty(moved)?)?;
    stage.as_file().sync_all()?;
    stage.persist_noclobber(&path)?;
    #[cfg(target_os = "linux")]
    held.sync_all()?;
    #[cfg(not(target_os = "linux"))]
    drop(held);
    Ok(())
}

/// Hold the list while it's read, changed and written back: two projects can
/// be moved at the same moment, in two windows. It takes a moment, so whoever
/// comes second waits.
fn hold_list() -> Result<File> {
    let dir = data_dir();
    fs::create_dir_all(&dir)?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(format!("{LIST}.lock")))?;
    // Without locks on that drive the list is written all the same.
    let _ = file.lock();
    Ok(file)
}

fn remember(moved: &Moved) -> Result<()> {
    let _held = hold_list()?;
    let (path, mut all) = list()?;
    // Two attempts can plan the same new name before either publishes it.
    all.retain(|m| !m.is_a_try_at(&moved.old));
    all.push(moved.clone());
    atomic::write(&path, &serde_json::to_vec_pretty(&all)?)
}

/// It came to nothing, and nothing is left of it.
fn give_up(moved: &Moved) -> Result<()> {
    let _held = hold_list()?;
    let (path, mut all) = list()?;
    all.retain(|m| !m.is_a_try_at(&moved.old));
    atomic::write(&path, &serde_json::to_vec_pretty(&all)?)
}

/// Open the new book again, from the disk, and compare every file and every
/// word with the old project.
fn same_words(old: &Path, new: &Path) -> Result<()> {
    let store = Store::open(new)?;
    let (was, now) = (Reader::default().read(old)?, store.book.working());
    if was.words() != now.words() {
        bail!("the new project doesn't have the same words. Nothing was changed");
    }
    for (at, page) in was.prose() {
        let there = now.prose().get(&at).map(|p| p.raw());
        let disk = read_regular(&old.join(&at))?;
        if there != Some(page.raw()) || page.raw().as_bytes() != disk {
            bail!("{at} isn't the same in the new project. Nothing was changed");
        }
    }
    if was.prose().len() != now.prose().len() || was.files != now.files {
        bail!("the new project doesn't have the same files. Nothing was changed");
    }
    Ok(())
}

#[cfg(test)]
#[path = "convert_tests.rs"]
mod tests;
