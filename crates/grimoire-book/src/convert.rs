//! An old project becomes a new one, in a new folder. The old folder stays as
//! it is, with one small note in it that says where the new one went.

use crate::store::{COPIES, Store, had_one, is_there};
use crate::working::Reader;
use anyhow::{Context, Result, bail};
use grimoire_core::{atomic, book_copy, paths, project::Project, projects_shelf, recovery};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// The note in the old project's folder.
const NOTE: &str = ".grimoire/moved-to-new-format.json";
/// The list this computer keeps, for when the note is gone.
const LIST: &str = "moved-to-new-format.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Moved {
    old: PathBuf,
    /// The old project's own ID, if it has one: its folder may be renamed.
    #[serde(default)]
    id: Option<String>,
    new: PathBuf,
    /// Written before the new folder appears. The power can go in between, so
    /// then only the new folder itself says that it did.
    #[serde(default)]
    trying: bool,
}

impl Moved {
    fn happened(&self) -> bool {
        !self.trying || is_there(&self.new)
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
    let path = paths::data_dir().join(LIST);
    match fs::read(&path) {
        Ok(b) => Ok((
            path,
            serde_json::from_slice(&b).context("reading the list")?,
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((path, Vec::new())),
        Err(e) => Err(e.into()),
    }
}

/// Did this project move? Looks only at the note, so it's quick enough to ask
/// at every turn.
pub fn has_moved(old: &Path) -> bool {
    old.join(NOTE).is_file()
}

/// Where this project went, if it was moved before.
pub fn moved_to(old: &Path) -> Option<PathBuf> {
    let note = fs::read(old.join(NOTE)).ok();
    if let Some(m) = note.and_then(|b| serde_json::from_slice::<Moved>(&b).ok()) {
        return Some(m.new);
    }
    let id = projects_shelf::project_id_of(old);
    let same = |m: &Moved| (m.old == old || (id.is_some() && m.id == id)) && m.happened();
    list().ok()?.1.into_iter().rev().find(same).map(|m| m.new)
}

/// Everything that has to be settled first. Nobody could tell afterwards which
/// words were meant.
pub fn unsettled(p: &Project) -> Result<Vec<Unsettled>> {
    let mut out = Vec::new();
    let mut say = |what: String, why: &str| {
        out.push(Unsettled {
            what,
            why: why.into(),
        });
    };
    for one in recovery::pending(p) {
        let at = one.scene.strip_prefix(&p.root).unwrap_or(&one.scene);
        say(
            at.display().to_string(),
            "has recovered words to decide about",
        );
    }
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

/// Makes a hidden folder go when it isn't wanted any more.
struct Hidden(PathBuf);

impl Drop for Hidden {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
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

/// The same name every time, so the next try clears what a power loss left.
fn hidden_for(new: &Path) -> PathBuf {
    let name = new.file_name().unwrap_or_default().to_string_lossy();
    new.with_file_name(format!(".{name}.moving"))
}

/// Make the new project. It appears in one step, after every word was
/// compared; stopped before that, nothing is left.
pub fn convert(old: &Path, stop: &AtomicBool, step: &mut dyn FnMut(Step)) -> Result<PathBuf> {
    let old = &std::path::absolute(old)?;
    if is_there(old) {
        bail!("this project is in the new format already");
    }
    if let Some(new) = moved_to(old) {
        bail!("this project was moved already, to {}", new.display());
    }
    // Read before anything is made: a list that can't be read can't be added to.
    list()?;
    let new = place_for(old)?;
    let hidden = Hidden(hidden_for(&new));
    let at = &hidden.0;
    let _ = fs::remove_dir_all(at);
    book_copy::copy_book_without_sync_identity(old, at, stop, &mut |p| {
        step(Step::Copying { files: p.files });
    })?;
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
    drop(Store::create(at)?);
    stopped()?;
    step(Step::Checking);
    same_words(old, at)?;
    stopped()?;
    // In the list first, so that a power loss right after the new folder
    // appears can't lead to a second one.
    let mut moved = Moved {
        old: old.clone(),
        id: projects_shelf::project_id_of(old),
        new: new.clone(),
        trying: true,
    };
    remember(&moved)?;
    book_copy::rename_new(at, &new)?;
    atomic::sync_parent(&new);
    moved.trying = false;
    // It's there now, and the list says so already. The old folder's note is
    // for other computers, and it may be a folder nobody can write in.
    let _ = remember(&moved);
    let _ = leave_note(&moved);
    Ok(new)
}

fn leave_note(moved: &Moved) -> Result<()> {
    fs::create_dir_all(moved.old.join(".grimoire"))?;
    atomic::write(&moved.old.join(NOTE), &serde_json::to_vec_pretty(moved)?)
}

/// Hold the list while it's read, changed and written back: two projects can
/// be moved at the same moment, in two windows. It takes a moment, so whoever
/// comes second waits.
fn hold_list() -> Result<File> {
    let dir = paths::data_dir();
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
    all.retain(|m| m.happened() && m.new != moved.new);
    all.push(moved.clone());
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
        let disk = fs::read(old.join(&at))?;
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
