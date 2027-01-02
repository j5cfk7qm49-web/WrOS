//! Words that couldn't be saved the normal way.
//!
//! Autosave writes a scene a couple of seconds after you stop typing, so most
//! of the time there is nothing here. This is for the rest: a save that failed
//! (a full disk, a file another program has locked), a crash, a terminal closed
//! while a save was refused. The scene's full text goes to
//! `.grimoire/recovery/<same path as the scene>`, and the next launch offers it
//! back beside what's on disk. When the project's folder isn't there at all, [`away`] keeps the
//! words on this computer until it is.

use anyhow::{Context, Result};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use crate::project::{self, Kind, Project};

pub mod away;

pub fn dir(root: &Path) -> PathBuf {
    root.join(".grimoire").join("recovery")
}

/// Where a scene's copy is kept. `None` for a scene outside the book, which
/// has no place in the book's recovery folder.
fn file_for(root: &Path, scene: &Path) -> Option<PathBuf> {
    let rel = scene.strip_prefix(root).ok()?;
    if rel.as_os_str().is_empty() || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return None;
    }
    Some(dir(root).join(rel))
}

/// Confirm every directory component from `root` down to `target_dir` is a
/// real directory (never a symlink). When `create` is true, creates missing
/// directories one component at a time and re-checks each.
fn verify_real_dir_chain(root: &Path, target_dir: &Path, create: bool) -> Result<bool> {
    let rel = target_dir
        .strip_prefix(root)
        .with_context(|| format!("{} isn't inside this project", target_dir.display()))?;
    let mut cur = root.to_path_buf();
    for comp in rel.components() {
        let Component::Normal(part) = comp else {
            anyhow::bail!("recovery path {} is unavailable", target_dir.display());
        };
        cur.push(part);
        match fs::symlink_metadata(&cur) {
            Ok(m) => {
                let ft = m.file_type();
                if ft.is_symlink() || !ft.is_dir() {
                    anyhow::bail!("recovery path {} is unavailable", cur.display());
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if !create {
                    return Ok(false);
                }
                match fs::create_dir(&cur) {
                    Ok(()) => {}
                    Err(ce) if ce.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(ce) => {
                        return Err(ce).with_context(|| format!("creating {}", cur.display()));
                    }
                }
                let m = fs::symlink_metadata(&cur)
                    .with_context(|| format!("checking {}", cur.display()))?;
                let ft = m.file_type();
                if ft.is_symlink() || !ft.is_dir() {
                    anyhow::bail!("recovery path {} is unavailable", cur.display());
                }
            }
            Err(e) => {
                return Err(e).with_context(|| format!("checking {}", cur.display()));
            }
        }
    }
    Ok(true)
}

fn is_safe_recovery_file(root: &Path, file: &Path) -> bool {
    let base = dir(root);
    let Ok(rel) = file.strip_prefix(&base) else {
        return false;
    };
    if rel.as_os_str().is_empty() || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return false;
    }
    let Some(parent) = file.parent() else {
        return false;
    };
    if !matches!(verify_real_dir_chain(root, parent, false), Ok(true)) {
        return false;
    }
    matches!(
        fs::symlink_metadata(file),
        Ok(m) if !m.file_type().is_symlink() && m.file_type().is_file()
    )
}

/// Remove a recovery copy only if every directory below `root` is a real
/// directory and the leaf is a regular file (never following a link or
/// replaced directory). With `expected`, only while it holds exactly those words: other words stay
/// to be offered themselves, and a copy that can't be checked is an error.
fn try_remove_safe_recovery_file(
    root: &Path,
    file: &Path,
    expected: Option<&str>,
) -> io::Result<()> {
    let base = dir(root);
    let rel_under_base = file
        .strip_prefix(&base)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "outside recovery folder"))?;
    if rel_under_base.as_os_str().is_empty()
        || !rel_under_base
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unsafe recovery file path",
        ));
    }
    #[cfg(unix)]
    {
        remove_safe_unix(root, file, expected)
    }
    #[cfg(not(unix))]
    {
        if is_safe_recovery_file(root, file) {
            if let Some(expected) = expected
                && words_of(&fs::read(file)?)? != expected
            {
                return Ok(());
            }
            fs::remove_file(file)
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unsafe recovery file path",
            ))
        }
    }
}

/// The folder `dirs` below `root`, opened one real directory at a time.
#[cfg(unix)]
fn open_real_dirs(
    root: &Path,
    dirs: &[&std::ffi::OsStr],
) -> io::Result<std::os::unix::io::OwnedFd> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::io::{FromRawFd, OwnedFd};

    let root_c = CString::new(root.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "nul in path"))?;
    #[cfg(target_os = "linux")]
    let dir_open_mode = libc::O_PATH;
    #[cfg(not(target_os = "linux"))]
    let dir_open_mode = libc::O_RDONLY;
    // SAFETY: valid NUL-terminated path, checked for < 0 before wrapping in OwnedFd.
    let mut dir_fd = unsafe {
        let fd = libc::open(
            root_c.as_ptr(),
            dir_open_mode | libc::O_DIRECTORY | libc::O_CLOEXEC,
        );
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        OwnedFd::from_raw_fd(fd)
    };
    for part in dirs {
        let part_c = CString::new(part.as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "nul in path"))?;
        use std::os::unix::io::AsRawFd;
        // SAFETY: dir_fd is an open directory fd, part_c is NUL-terminated; O_NOFOLLOW rejects symlinks.
        let next = unsafe {
            let fd = libc::openat(
                dir_fd.as_raw_fd(),
                part_c.as_ptr(),
                dir_open_mode | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            );
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            OwnedFd::from_raw_fd(fd)
        };
        dir_fd = next;
    }
    Ok(dir_fd)
}

#[cfg(unix)]
fn remove_safe_unix(root: &Path, file: &Path, expected: Option<&str>) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::io::{FromRawFd, OwnedFd};

    let rel = file
        .strip_prefix(root)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "outside project"))?;
    let parts: Vec<&std::ffi::OsStr> = rel
        .components()
        .map(|c| match c {
            Component::Normal(p) => Ok(p),
            _ => Err(io::Error::new(io::ErrorKind::InvalidInput, "unsafe path")),
        })
        .collect::<io::Result<Vec<_>>>()?;
    let Some((leaf, dirs)) = parts.split_last() else {
        return Ok(());
    };
    let dir_fd = open_real_dirs(root, dirs)?;
    let leaf_c = CString::new(leaf.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "nul in path"))?;
    use std::os::unix::io::AsRawFd;
    // SAFETY: dir_fd is the verified parent directory fd; AT_SYMLINK_NOFOLLOW checks the leaf without following links.
    unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        if libc::fstatat(
            dir_fd.as_raw_fd(),
            leaf_c.as_ptr(),
            &mut st,
            libc::AT_SYMLINK_NOFOLLOW,
        ) != 0
        {
            return Err(io::Error::last_os_error());
        }
        if (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a regular file",
            ));
        }
        let Some(expected) = expected else {
            return match libc::unlinkat(dir_fd.as_raw_fd(), leaf_c.as_ptr(), 0) {
                0 => Ok(()),
                _ => Err(io::Error::last_os_error()),
            };
        };
        // Another window can keep new words under this name at any moment. Take the file out from
        // under it first, so the words checked are the ones removed. It waits among the copies set
        // aside, which still say which scene they belong to, in case this stops here.
        let base = dir(root);
        let under = file.strip_prefix(&base).map_err(io::Error::other)?;
        let aside = fresh_set_aside(root);
        let taken = aside.join(set_aside_scene(under).as_deref().unwrap_or(under));
        let parent = taken.parent().unwrap_or(&aside);
        verify_real_dir_chain(root, parent, true).map_err(io::Error::other)?;
        sync_folders(root, parent)?;
        // Empty once this is settled. A folder that still holds a copy isn't removed.
        let tidy = || {
            tidy_set_aside(root, parent);
            tidy_set_aside(root, file.parent().unwrap_or(parent));
        };
        let names: Vec<_> = parent
            .strip_prefix(root)
            .map_err(io::Error::other)?
            .iter()
            .collect();
        let taken_fd = open_real_dirs(root, &names)?;
        let (dir, taken, leaf) = (dir_fd.as_raw_fd(), taken_fd.as_raw_fd(), leaf_c.as_ptr());
        if libc::renameat(dir, leaf, taken, leaf) != 0 {
            let error = io::Error::last_os_error();
            tidy();
            return Err(error);
        }
        let held = (|| {
            use std::io::Read;
            let fd = libc::openat(
                taken,
                leaf,
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            );
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            let mut bytes = Vec::new();
            fs::File::from(OwnedFd::from_raw_fd(fd)).read_to_end(&mut bytes)?;
            words_of(&bytes)
        })();
        if held.as_ref().is_ok_and(|text| text == expected) {
            if libc::unlinkat(taken, leaf, 0) != 0 {
                return Err(io::Error::last_os_error());
            }
            tidy();
            return Ok(());
        }
        // Back under its own name, unless newer words have that by now or this drive has no links.
        // Then it stays set aside, and is offered for its scene all the same.
        if libc::linkat(taken, leaf, dir, leaf, 0) == 0 {
            if sync_folders(root, file.parent().unwrap_or(&base)).is_ok() {
                libc::unlinkat(taken, leaf, 0);
                tidy();
            }
        } else {
            let _ = sync_folders(root, parent);
        }
        held.map(|_| ())
    }
}

/// The words in a recovery copy. A power cut can leave half a letter at the end of one, and the rest
/// of it is still worth having. `None` for what no recovery copy is.
fn words(bytes: &[u8]) -> Option<String> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Some(text.to_owned()),
        Err(e) if e.error_len().is_none() => {
            let whole = &bytes[..e.valid_up_to()];
            Some(String::from_utf8_lossy(whole).into_owned())
        }
        Err(_) => None,
    }
}

/// The same, for a copy that has to be compared before it's removed.
fn words_of(bytes: &[u8]) -> io::Result<String> {
    words(bytes).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "it isn't text"))
}

fn read_safe_recovery_file(root: &Path, file: &Path) -> Option<(String, Option<SystemTime>)> {
    if !is_safe_recovery_file(root, file) {
        return None;
    }
    #[cfg(unix)]
    {
        use std::io::Read;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(file)
            .ok()?;
        let meta = f.metadata().ok()?;
        if !meta.file_type().is_file() {
            return None;
        }
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes).ok()?;
        Some((words(&bytes)?, meta.modified().ok()))
    }
    #[cfg(not(unix))]
    {
        let meta = fs::symlink_metadata(file).ok()?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return None;
        }
        let bytes = fs::read(file).ok()?;
        Some((words(&bytes)?, meta.modified().ok()))
    }
}

/// Keep the text of scene `i` safe until it can be saved for real: in the project, or on this
/// computer when the project can't take it.
pub fn keep_somewhere(p: &Project, i: usize) -> Result<()> {
    if p.recovery_identity.is_at(&p.root) == Some(false) {
        return away::keep(p, i);
    }
    let n = &p.nodes[i];
    keep(&p.root, &n.path, &n.file_text()).or_else(|refused| {
        // Why the project couldn't is what the writer can do something about.
        away::keep(p, i).map_err(|_| refused)
    })
}

/// Keep this scene's text safe in the project until it can be saved for real.
pub fn keep(root: &Path, scene: &Path, text: &str) -> Result<()> {
    let file = file_for(root, scene)
        .with_context(|| format!("{} isn't inside this project", scene.display()))?;
    // What was made in the empty place of a drive would be hidden when it's back.
    anyhow::ensure!(project::is_here(root), project::AWAY);
    if let Some(d) = file.parent() {
        verify_real_dir_chain(root, d, true)?;
    }
    match fs::symlink_metadata(&file) {
        Ok(m) if !m.file_type().is_symlink() && m.file_type().is_file() => {}
        Ok(_) => anyhow::bail!("recovery path {} is unavailable", file.display()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("checking {}", file.display())),
    }
    crate::atomic::write_copy(&file, text.as_bytes(), scene)?;
    ours().insert(file, text.to_owned());
    Ok(())
}

/// Keep words that no scene's own recovery copy can take: a Source draft, or a note that is open.
/// They are offered under `name`.
pub fn keep_apart(p: &Project, name: &str, text: &str) -> Result<()> {
    let root = &p.root;
    let here = || -> Result<()> {
        anyhow::ensure!(
            project::is_here(root) && !p.root_was_replaced(),
            project::AWAY
        );
        let folder = fresh_set_aside(root).join(NO_SCENE);
        verify_real_dir_chain(root, &folder, true)?;
        write_apart(&folder.join(format!("{name}.md")), text)?;
        make_sure(root, &folder)?;
        Ok(())
    };
    here().or_else(|_| away::keep_apart(p, name, text).map(|_| ()))
}

fn write_apart(path: &Path, text: &str) -> Result<()> {
    let tmp = crate::atomic::stage_private(path, text.as_bytes())?;
    if let Err(e) = crate::atomic::publish_new(&tmp, path) {
        let _ = fs::remove_file(tmp);
        return Err(e.into());
    }
    Ok(())
}

/// The words this window kept last under each recovery name, or took up from there.
fn ours() -> std::sync::MutexGuard<'static, std::collections::HashMap<PathBuf, String>> {
    use std::sync::{LazyLock, Mutex, PoisonError};
    static OURS: LazyLock<Mutex<std::collections::HashMap<PathBuf, String>>> =
        LazyLock::new(Mutex::default);
    OURS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The writer took these words back into the scene, so its next save settles the copy.
pub fn taken_up(root: &Path, item: &Pending) {
    if let Some(file) = file_for(root, &item.scene) {
        ours().insert(file, item.text.clone());
    }
}

/// The scene saved properly, so the copy this window kept for it is out of date. Words that are
/// neither those nor what the scene says now are another window's, left there when it closed. They
/// are set aside, to be offered the next time.
pub fn clear(root: &Path, scene: &Path) {
    away::clear(root, scene);
    let Some(file) = file_for(root, scene) else {
        return;
    };
    let kept = ours().remove(&file);
    if matches!(file.symlink_metadata(), Err(e) if absent(&e)) {
        return;
    }
    let saved = fs::read_to_string(scene).ok();
    for text in kept.iter().chain(&saved) {
        let _ = try_remove_safe_recovery_file(root, &file, Some(text));
    }
    // One that can't be set aside stays where it is.
    let _ = keep_unlisted(root, scene, &[]);
}

/// Where copies the writer chose to decide about later are kept, each under the time it was set
/// aside and then the scene's own path. No scene lives in a hidden folder, and saves only ever
/// touch the plain path, so such a copy stays until it is restored or sent to the Trash. An
/// older version that doesn't know the folder offers it as words whose scene is gone, which also
/// keeps them.
const SET_ASIDE: &str = ".set-aside";

/// Where a scene that must match nothing is said to be. WrOS never makes this folder, and no scene
/// is ever loaded from a hidden one.
const NO_SCENE: &str = ".grimoire/no-scene";

/// The scene a set-aside copy belongs to, from its place in the recovery folder, or `None` for an
/// ordinary recovery copy.
fn set_aside_scene(rel: &Path) -> Option<PathBuf> {
    let mut parts = rel.components();
    if parts.next()?.as_os_str() != SET_ASIDE {
        return None;
    }
    let stamp = parts.next()?.as_os_str().to_str()?;
    let scene = parts.as_path();
    (stamp.bytes().all(|b| b.is_ascii_digit() || b == b'-') && !scene.as_os_str().is_empty())
        .then(|| scene.to_path_buf())
}

/// The writer will decide about this copy later: keep it out of the way of the scene's own saves.
/// A copy already set aside stays where it is. The words are written again rather than moved, so
/// they are on disk under the new name before the old one goes, and a folder swapped for a link
/// meanwhile can't have a live scene moved out from under the writer.
pub fn decide_later(root: &Path, item: &Pending) -> Result<()> {
    // Another window can have dealt with a copy that was listed as set aside, or moved it along with
    // its scene.
    if item.set_aside && item.file.symlink_metadata().is_ok() {
        return Ok(());
    }
    // Another window that saves the scene clears the file. The words listed are still here.
    let cleared =
        matches!(item.file.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound);
    if !cleared && !is_safe_recovery_file(root, &item.file) {
        anyhow::bail!("recovery path {} is unavailable", item.file.display());
    }
    let base = dir(root);
    // No move can start or be under way from here on, so where the scene is now is where it stays.
    let _turn = take_turn(root)?;
    let rel = place_now(root, item)?;
    if item.set_aside && is_set_aside(root, &rel, &item.text) {
        return Ok(());
    }
    for _ in 1..1000 {
        let to = fresh_set_aside(root).join(&rel);
        let parent = to.parent().context("the recovery copy has no folder")?;
        verify_real_dir_chain(root, parent, true)?;
        let staged = crate::atomic::stage_like(&to, item.text.as_bytes(), &item.scene)?;
        let kept = (|| {
            if let Some(when) = item.when {
                // Listed by when the words were kept, not when they were set aside.
                fs::OpenOptions::new()
                    .write(true)
                    .open(&staged)?
                    .set_modified(when)?;
            }
            crate::atomic::publish_new(&staged, &to)?;
            // Each new folder's name has to be on disk too, up to the recovery folder.
            for folder in to.ancestors().skip(1).take_while(|f| f.starts_with(&base)) {
                #[cfg(unix)]
                fs::File::open(folder)?.sync_all()?;
                #[cfg(not(unix))]
                let _ = folder;
            }
            Ok::<_, io::Error>(())
        })();
        match kept {
            Ok(()) => {
                return settle(root, item)
                    .with_context(|| format!("setting aside {}", item.file.display()));
            }
            Err(e) => {
                let _ = fs::remove_file(&staged);
                if e.kind() != io::ErrorKind::AlreadyExists {
                    return Err(e)
                        .with_context(|| format!("setting aside {}", item.file.display()));
                }
            }
        }
    }
    anyhow::bail!("too many copies set aside for {}", item.title)
}

/// Where a listed copy's scene is by now, below the project. Another window can have moved it since,
/// and another scene can be at its old path. If it can't be told, the words belong to no scene.
fn place_now(root: &Path, item: &Pending) -> Result<PathBuf> {
    let rel = item.scene.strip_prefix(root)?.to_path_buf();
    let now = which(&item.scene);
    if now == item.scene_is {
        return Ok(rel);
    }
    let nodes = Project::load(root)?.nodes;
    let scenes = nodes.iter().filter(|n| n.kind == Kind::Scene);
    // A save makes the scene a new file, and so does deleting it and making another with the same
    // name and title. The two can't be told apart, so neither counts as the scene.
    if item.scene_is.is_some() {
        // These include the ones in the Trash. The words go along there, and come back with it.
        let mut same = scenes.filter(|n| which(&n.path) == item.scene_is);
        let (moved, other) = (same.next(), same.next());
        if let (Some(moved), None) = (moved, other) {
            return Ok(moved.path.strip_prefix(root)?.to_path_buf());
        }
        // Nothing is there now, so nothing can be given them by mistake. Two names for one file
        // can't be told apart.
        if now.is_none() && other.is_none() {
            return Ok(rel);
        }
    }
    let name = rel.file_name().context("the recovery copy has no name")?;
    Ok(Path::new(NO_SCENE).join(name))
}

/// Whether these very words are set aside for the scene at `rel`.
fn is_set_aside(root: &Path, rel: &Path, words: &str) -> bool {
    set_aside_with(root, rel, words).is_some()
}

fn set_aside_with(root: &Path, rel: &Path, words: &str) -> Option<PathBuf> {
    set_aside_folders(root)
        .unwrap_or_default()
        .into_iter()
        .map(|dir| dir.join(rel))
        .find(|at| read_safe_recovery_file(root, at).is_some_and(|(text, _)| text == words))
}

/// Held while scenes move with the words kept for them, and while words are set aside. Another window
/// does the same. It takes moments, unless a program was stopped in the middle of it.
pub(crate) struct Turn(Option<fs::File>);

impl Drop for Turn {
    fn drop(&mut self) {
        // A program WrOS starts has every open file for an instant, so closing it isn't enough.
        if let Some(folder) = &self.0 {
            let _ = folder.unlock();
        }
    }
}

pub(crate) fn take_turn(root: &Path) -> Result<Turn> {
    // Not the recovery folder: another window can be about to make that. Without this one there is
    // nothing of WrOS's yet, and some drives have no locks.
    let Ok(folder) = fs::File::open(root.join(".grimoire")) else {
        return Ok(Turn(None));
    };
    for _ in 0..40 {
        match folder.try_lock() {
            Ok(()) => return Ok(Turn(Some(folder))),
            Err(fs::TryLockError::WouldBlock) => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(fs::TryLockError::Error(_)) => return Ok(Turn(None)),
        }
    }
    anyhow::bail!("another window is busy with recovered words · try again in a moment")
}

/// Another window can have kept words for `scene` since `listed` was read, and saving the scene
/// clears them. Set them aside, to be offered the next time. An error means they can't be, so the
/// scene must not be saved over them.
pub fn keep_unlisted(root: &Path, scene: &Path, listed: &[Pending]) -> Result<()> {
    let Some(file) = file_for(root, scene) else {
        return Ok(());
    };
    // Taken before the words are read: if a move brings another scene here after that, they don't
    // seem to be that one's.
    let is = which(scene);
    let Some((text, when)) = read_safe_recovery_file(root, &file) else {
        anyhow::ensure!(
            matches!(file.symlink_metadata(), Err(e) if absent(&e)),
            "words kept for {} can't be read",
            scene.display()
        );
        return Ok(());
    };
    if listed.iter().any(|i| i.scene == scene && i.text == text) {
        return Ok(());
    }
    let mut found = orphan(scene.to_path_buf(), file, text, when);
    found.scene_is = is;
    decide_later(root, &found)
}

/// Each time something was set aside, as a folder that mirrors the project.
/// An error when it can't be told: what isn't listed may still be there.
pub(crate) fn set_aside_folders(root: &Path) -> Result<Vec<PathBuf>> {
    let base = dir(root).join(SET_ASIDE);
    if !verify_real_dir_chain(root, &base, false)? {
        return Ok(Vec::new());
    }
    let mut folders = Vec::new();
    for entry in fs::read_dir(&base)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            folders.push(entry.path());
        }
    }
    Ok(folders)
}

/// A folder among those set aside that nothing else has used or will.
fn fresh_set_aside(root: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    dir(root).join(SET_ASIDE).join(format!(
        "{}-{}-{}-{}",
        now.as_secs(),
        std::process::id(),
        now.subsec_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

/// Put the names in `folder`, and in each folder above it, on disk: a power cut can otherwise take
/// a copy with the new folder it was moved into.
#[cfg(unix)]
fn sync_folders(root: &Path, folder: &Path) -> io::Result<()> {
    let base = dir(root);
    for folder in folder.ancestors().take_while(|f| f.starts_with(&base)) {
        fs::File::open(folder)?.sync_all()?;
    }
    Ok(())
}

/// Move a copy between two folders below `root`, each opened one real directory at a time, so a
/// folder swapped for a link meanwhile can't send a live scene along instead.
#[cfg(unix)]
fn move_copy(root: &Path, old: &Path, new: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::io::AsRawFd;

    let open = |at: &Path| -> io::Result<_> {
        let rel = at.strip_prefix(root).map_err(io::Error::other)?;
        let names: Vec<_> = rel.iter().collect();
        let (leaf, dirs) = names
            .split_last()
            .ok_or_else(|| io::Error::other("no file name"))?;
        let leaf = CString::new(leaf.as_bytes()).map_err(io::Error::other)?;
        Ok((open_real_dirs(root, dirs)?, leaf))
    };
    let (from, to) = (open(old)?, open(new)?);
    let (old_folder, new_folder) = (old.parent().unwrap_or(root), new.parent().unwrap_or(root));
    sync_folders(root, new_folder)?;
    // SAFETY: both descriptors are open directories and both names are NUL-terminated.
    let moved = unsafe {
        libc::renameat(
            from.0.as_raw_fd(),
            from.1.as_ptr(),
            to.0.as_raw_fd(),
            to.1.as_ptr(),
        )
    };
    if moved != 0 {
        return Err(io::Error::last_os_error());
    }
    sync_folders(root, new_folder)?;
    sync_folders(root, old_folder)
}

#[cfg(not(unix))]
fn move_copy(_root: &Path, old: &Path, new: &Path) -> io::Result<()> {
    fs::rename(old, new)
}

/// Remove `from` and the set-aside folders above it, as far as they are empty.
fn tidy_set_aside(root: &Path, from: &Path) {
    let base = dir(root).join(SET_ASIDE);
    for folder in from.ancestors().take_while(|f| f.starts_with(&base)) {
        if fs::remove_dir(folder).is_err() {
            break;
        }
    }
}

/// Scenes or folders moved or were renamed: the copies to decide about later go with them. Each
/// takes a folder of its own first, still under its old path, so a swap can't mix two copies and
/// nothing can land on another. One that gets no further is still offered.
///
/// `folders` are those that were there before anything moved. What another window has set aside since
/// is for the scenes as they are now.
pub(crate) fn follow_from(root: &Path, renames: &[(PathBuf, PathBuf)], folders: &[PathBuf]) {
    follow(root, renames, &UnderWay::new(), folders);
}

#[cfg(test)]
fn follow_all(root: &Path, renames: &[(PathBuf, PathBuf)]) {
    follow_from(root, renames, &set_aside_folders(root).unwrap_or_default());
}

fn follow(root: &Path, renames: &[(PathBuf, PathBuf)], under_way: &UnderWay, folders: &[PathBuf]) {
    let mut moves: Vec<_> = renames
        .iter()
        .filter_map(|(from, to)| Some((from.strip_prefix(root).ok()?, to.strip_prefix(root).ok()?)))
        .collect();
    // A scene before the folder it is in, or it would leave with the folder.
    moves.sort_by_key(|(from, _)| std::cmp::Reverse(from.components().count()));
    let mut staged = Vec::new();
    for folder in folders {
        for (from, to) in &moves {
            for waiting in [folder.join(from), folder.join(under_way.place(from))] {
                // Not under its old path, where another scene can be by now.
                let own = fresh_set_aside(root).join(under_way.place(from));
                if carry(root, &waiting, &own) {
                    staged.push((own, to));
                }
            }
        }
    }
    // What still waits where something is arriving belongs to a scene that went without WrOS.
    for folder in folders {
        for (_, to) in &moves {
            release_from(root, folder, to);
        }
    }
    // The scenes have to be on disk where they are now before their words follow. After a power cut
    // those would be another scene's otherwise. If they can't be, the words are offered without one.
    let sure = |rel: &&Path| make_sure(root, root.join(rel).parent().unwrap_or(root)).is_ok();
    if !staged.is_empty() && !moves.iter().flat_map(|(from, to)| [from, to]).all(sure) {
        return;
    }
    for (own, to) in staged {
        carry(root, &own, &fresh_set_aside(root).join(to));
    }
}

/// Move a copy, or a folder of them, between two set-aside folders. False if it is still where it
/// was, or was never there.
fn carry(root: &Path, old: &Path, new: &Path) -> bool {
    let (Some(from), Some(to)) = (old.parent(), new.parent()) else {
        return false;
    };
    if old.symlink_metadata().is_err()
        || !matches!(verify_real_dir_chain(root, from, false), Ok(true))
        || !matches!(verify_real_dir_chain(root, to, true), Ok(true))
    {
        return false;
    }
    let moved = move_copy(root, old, new).is_ok() || new.symlink_metadata().is_ok();
    tidy_set_aside(root, if moved { from } else { to });
    moved
}

/// One move under way, told from every other, so none can take the copies another left waiting.
struct UnderWay(String);

impl UnderWay {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        Self(format!(
            "moving-{}-{}-{}",
            std::process::id(),
            now.as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }

    /// Where the copies for `rel` wait while it moves and something else takes its path. It names
    /// no scene, so if this stops halfway they are offered as words whose scene is gone.
    fn place(&self, rel: &Path) -> PathBuf {
        Path::new(NO_SCENE).join(&self.0).join(rel)
    }
}

/// Move scenes or folders, with `files` doing the moving, and the words kept for them. At no point,
/// even if it stops halfway, can those be offered as another scene's. The ones kept for an earlier
/// scene where something arrives go to the Trash first, and the ones of a scene whose path is taken
/// wait under a name of their own meanwhile. If either can't be done, nothing moves.
pub(crate) fn while_moving<T>(
    renames: &[(PathBuf, PathBuf)],
    files: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let Some(root) = renames
        .first()
        .and_then(|(from, _)| project::book_root(from.parent()?))
    else {
        return files();
    };
    let mut moves: Vec<_> = renames
        .iter()
        .filter(|(from, to)| from != to)
        .filter_map(|(from, to)| {
            Some((from.strip_prefix(&root).ok()?, to.strip_prefix(&root).ok()?))
        })
        .collect();
    moves.sort_by_key(|(from, _)| std::cmp::Reverse(from.components().count()));
    let _turn = take_turn(&root)?;
    let at = |rel: &Path| which(&root.join(rel));
    let were: Vec<_> = moves.iter().map(|(from, _)| at(from)).collect();
    let under_way = UnderWay::new();
    let mut folders = Vec::new();
    let moved = make_way(&root, &moves, &under_way).and_then(|()| {
        folders = set_aside_folders(&root)?;
        files()
    });
    if moved.is_ok() {
        follow(&root, renames, &under_way, &folders);
        return moved;
    }
    // Everything that is back where it was gets its words back. A move that couldn't be undone
    // can have left another scene there, and then they go on waiting as words of none.
    let folders = set_aside_folders(&root).unwrap_or_default();
    for ((from, _), was) in moves.iter().zip(were) {
        if was.is_some() && at(from) == was {
            for folder in &folders {
                carry(
                    &root,
                    &folder.join(under_way.place(from)),
                    &folder.join(from),
                );
            }
        }
    }
    moved
}

/// Which file or folder is at a path, whatever it is called.
#[cfg(unix)]
pub(crate) type Which = (u64, u64);
#[cfg(not(unix))]
pub(crate) type Which = SystemTime;

#[cfg(unix)]
pub(crate) fn which(path: &Path) -> Option<Which> {
    use std::os::unix::fs::MetadataExt;
    let info = path.symlink_metadata().ok()?;
    Some((info.dev(), info.ino()))
}

#[cfg(not(unix))]
pub(crate) fn which(path: &Path) -> Option<Which> {
    path.symlink_metadata().ok()?.created().ok()
}

/// Is it the same one, maybe after a restart? The disk can have another number
/// by then. Nothing moves from one disk to another here.
pub(crate) fn same_which(one: Which, other: Which) -> bool {
    #[cfg(unix)]
    return one.1 == other.1;
    #[cfg(not(unix))]
    return one == other;
}

fn make_way(root: &Path, moves: &[(&Path, &Path)], under_way: &UnderWay) -> Result<()> {
    let folders = set_aside_folders(root).context("looking for words kept for these scenes")?;
    for folder in &folders {
        for (from, _) in moves {
            let waiting = folder.join(from);
            let gone = || matches!(waiting.symlink_metadata(), Err(e) if absent(&e));
            if gone() {
                continue;
            }
            // Some drives take names that differ only in capitals for one and the same.
            let taken = moves.iter().any(|(_, to)| {
                to.starts_with(from)
                    || from.starts_with(to)
                    || crate::names::same_file(&root.join(from), &root.join(to))
            });
            let place = fresh_set_aside(root).join(under_way.place(from));
            anyhow::ensure!(
                // Another window can have settled it meanwhile.
                // And its new name has to be on disk before anything else moves.
                !taken
                    || (carry(root, &waiting, &place)
                        && make_sure(root, place.parent().unwrap_or(root)).is_ok()
                        && make_sure(root, waiting.parent().unwrap_or(root)).is_ok())
                    || gone() && place.symlink_metadata().is_err(),
                "words kept for {} can't be moved with it",
                from.display()
            );
        }
    }
    for folder in &folders {
        for (_, to) in moves {
            anyhow::ensure!(
                release_from(root, folder, to),
                "words kept for an earlier {} can't be moved out of its way",
                to.display()
            );
        }
    }
    Ok(())
}

fn absent(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

/// Send the copies one folder holds for `rel`, a scene or a folder of them, to the Trash. False if
/// one is still there.
fn release_from(root: &Path, folder: &Path, rel: &Path) -> bool {
    let mut released = true;
    let at = folder.join(rel);
    let mut files = Vec::new();
    match at.symlink_metadata() {
        Ok(info) if info.is_dir() => released = collect(&at, &mut files).is_ok(),
        Ok(_) => files.push(at),
        Err(e) => return absent(&e),
    }
    for file in files {
        let Ok(rel) = file.strip_prefix(folder) else {
            continue;
        };
        let scene = root.join(rel);
        if let Some((text, when)) = read_safe_recovery_file(root, &file) {
            let _ = keep_orphan(root, &orphan(scene, file.clone(), text, when));
        }
        if matches!(file.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound) {
            continue;
        }
        // The Trash can't take it, or something put other words there meanwhile. It waits as if its scene were in a place where none can be, and
        // is offered as words whose scene is gone, never as this one's.
        let Some(name) = rel.file_name() else {
            continue;
        };
        let into = fresh_set_aside(root).join(NO_SCENE).join(name);
        if into
            .parent()
            .is_some_and(|p| matches!(verify_real_dir_chain(root, p, true), Ok(true)))
            && move_copy(root, &file, &into).is_ok()
        {
            tidy_set_aside(root, file.parent().unwrap_or(folder));
        } else {
            released = false;
        }
    }
    released
}

/// A new scene is starting at `scene`. Copies still waiting there belong to one that had this path
/// before, so they go to the Trash, where their words can be read and taken from.
pub(crate) fn release(root: &Path, scene: &Path) -> Result<()> {
    let Ok(rel) = scene.strip_prefix(root) else {
        return Ok(());
    };
    for folder in set_aside_folders(root)
        .with_context(|| format!("looking for words kept for an earlier {}", rel.display()))?
    {
        anyhow::ensure!(
            release_from(root, &folder, rel),
            "words kept for an earlier {} can't be moved out of its way",
            rel.display()
        );
    }
    Ok(())
}

/// These words are safe somewhere else now, so the recovery copy can go.
/// A copy kept since then under the same name holds other words, and stays to be offered itself.
/// One that can't be read any more can't be checked, so it stays and this fails.
pub fn settle(root: &Path, item: &Pending) -> io::Result<()> {
    match try_remove_safe_recovery_file(root, &item.file, Some(&item.text)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Whether the process that was writing `file` can still be at it: another window in the middle of a
/// save. Numbers are used again after a restart, so one that belongs to another program, or to a
/// process younger than the file, isn't it.
#[cfg(target_os = "linux")]
pub(crate) fn still_saving(pid: u32, written: SystemTime) -> bool {
    let proc = Path::new("/proc").join(pid.to_string());
    let Ok(name) = fs::read_to_string(proc.join("comm")) else {
        return false;
    };
    if fs::read_to_string("/proc/self/comm").is_ok_and(|own| own != name) {
        return false;
    }
    let started = || -> Option<SystemTime> {
        // Its start in clock ticks since boot is the 22nd field. The name before it can hold spaces.
        let stat = fs::read_to_string(proc.join("stat")).ok()?;
        let ticks: u64 = stat.rsplit_once(") ")?.1.split(' ').nth(19)?.parse().ok()?;
        let boot: u64 = fs::read_to_string("/proc/stat")
            .ok()?
            .lines()
            .find_map(|line| line.strip_prefix("btime "))?
            .trim()
            .parse()
            .ok()?;
        // SAFETY: sysconf takes no pointers.
        let rate = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).ok()?;
        let since = std::time::Duration::from_secs(boot + ticks / rate.max(1));
        SystemTime::UNIX_EPOCH.checked_add(since)
    };
    // The start is only known to about a second.
    started().is_none_or(|started| started <= written + std::time::Duration::from_secs(2))
}

/// When a file was last written or given another name. In the middle of a save the hidden name holds
/// the scene's old file, which can have been written long before the save began.
#[cfg(target_os = "linux")]
fn last_changed(file: &Path) -> io::Result<SystemTime> {
    use std::os::unix::fs::MetadataExt;
    let info = file.symlink_metadata()?;
    let seconds = u64::try_from(info.ctime()).unwrap_or(0);
    let nanos = u32::try_from(info.ctime_nsec()).unwrap_or(0);
    let named = SystemTime::UNIX_EPOCH + std::time::Duration::new(seconds, nanos);
    Ok(info.modified()?.max(named))
}

#[cfg(not(target_os = "linux"))]
fn still_saving(_pid: u32, _written: SystemTime) -> bool {
    true
}

#[cfg(not(target_os = "linux"))]
fn last_changed(file: &Path) -> io::Result<SystemTime> {
    file.symlink_metadata()?.modified()
}

/// Put the names in `folder` on disk, and those of the folders it is in, up to the project. Syncing a
/// file saves its words but not its name. A folder that isn't there has none to save.
pub fn make_sure(root: &Path, folder: &Path) -> io::Result<()> {
    #[cfg(test)]
    if FAIL_DIRECTORY_SYNC.get() {
        return Err(io::Error::other("directory sync failed"));
    }
    #[cfg(unix)]
    for folder in folder.ancestors().take_while(|f| f.starts_with(root)) {
        match fs::File::open(folder).and_then(|f| f.sync_all()) {
            Err(e) if absent(&e) => {}
            // Some drives have no such thing, and nothing more can be done there.
            Err(e)
                if matches!(
                    e.raw_os_error(),
                    Some(libc::EINVAL | libc::EOPNOTSUPP | libc::ENOSYS)
                ) => {}
            done => done?,
        }
    }
    #[cfg(not(unix))]
    let _ = (root, folder);
    Ok(())
}

/// Take in what saves cut off by a crash left hidden beside their scenes: the new text, or the
/// version it had just replaced, which can be another program's. Each goes into its scene's
/// history, or to the Trash if the scene is gone, and only then is the hidden file removed.
/// Returns how many held something the scene doesn't.
pub fn adopt_interrupted_saves(p: &Project) -> usize {
    // Only where it can be told which processes are running.
    if !cfg!(target_os = "linux") || !Path::new("/proc/self").exists() {
        return 0;
    }
    // Folders with no scene left in them too: the save can have been of the last one.
    let folders: std::collections::BTreeSet<_> = p
        .nodes
        .iter()
        .filter_map(|n| {
            if n.path.is_dir() {
                Some(n.path.as_path())
            } else {
                n.path.parent()
            }
        })
        .collect();
    let mut adopted = 0;
    for folder in folders {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let file = entry.path();
            let Some((scene, pid)) = crate::atomic::staged_scene(&file) else {
                continue;
            };
            // Another window can be in the middle of one. If it takes long, this waits for the next
            // time the project opens.
            #[cfg(target_os = "linux")]
            let turn = crate::sync::swap_turn(&file);
            #[cfg(target_os = "linux")]
            if matches!(turn, crate::sync::SwapTurn::Busy) {
                continue;
            }
            if !entry.file_type().is_ok_and(|t| t.is_file())
                || !last_changed(&file).is_ok_and(|written| !still_saving(pid, written))
            {
                continue;
            }
            let Ok(text) = fs::read_to_string(&file) else {
                continue;
            };
            let kept = if text.trim().is_empty() {
                Ok(false)
            } else if let Some(scene) = &scene {
                match fs::read_to_string(scene) {
                    Ok(saved) if saved == text => Ok(false),
                    Ok(_) => crate::history::snapshot(&p.root, scene, &text, None).map(|_| true),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        crate::sync::park_in_trash(&p.root, scene, &text).map(|to| {
                            project::note_trash_origin(&p.root, &to, scene);
                            true
                        })
                    }
                    Err(e) => Err(e.into()),
                }
            } else {
                // Use the staged file's permissions and give the words no invented origin.
                crate::sync::park_unidentified_save(&p.root, &file, &text).map(|_| true)
            };
            // The copy has to be on disk, name and all, before this one goes. If that can't be made
            // sure of, the next start tries again.
            if let Ok(kept) = kept
                && (!kept
                    || (scene.as_ref().is_none_or(|scene| {
                        make_sure(&p.root, &crate::history::dir_for(&p.root, scene)).is_ok()
                    }) && make_sure(&p.root, &project::trash_dir(&p.root)).is_ok()))
            {
                let _ = fs::remove_file(&file);
                adopted += usize::from(kept);
            }
        }
    }
    adopted
}

/// A recovered copy that differs from what's saved.
#[derive(Debug, Clone, PartialEq)]
pub struct Pending {
    pub scene: PathBuf,
    pub title: String,
    pub file: PathBuf,
    pub text: String,
    pub saved_words: usize,
    pub recovered_words: usize,
    pub when: Option<SystemTime>,
    /// The writer chose to decide about it later, so saves leave it alone.
    pub set_aside: bool,
    /// Which file the scene was when this was listed.
    scene_is: Option<Which>,
}

/// Recovered copies worth offering. A copy identical to the saved scene is
/// just deleted. One whose scene no longer exists (moved or deleted since) is
/// offered too, with nothing saved to set beside it: [`keep_orphan`] puts it
/// somewhere safe.
pub fn pending(p: &Project) -> Vec<Pending> {
    let base = dir(&p.root);
    if !matches!(verify_real_dir_chain(&p.root, &base, false), Ok(true)) {
        return Vec::new();
    }
    let mut files = Vec::new();
    // What can be listed is offered.
    let _ = collect(&base, &mut files);
    files.sort();
    let mut out = Vec::new();
    for file in files {
        let Ok(rel) = file.strip_prefix(&base) else {
            continue;
        };
        let owner = set_aside_scene(rel);
        let set_aside = owner.is_some();
        let scene = p.root.join(owner.as_deref().unwrap_or(rel));
        let Some((text, when)) = read_safe_recovery_file(&p.root, &file) else {
            continue;
        };
        let Some(node) = p
            .nodes
            .iter()
            .find(|n| n.kind == Kind::Scene && n.path == scene)
        else {
            // One that belongs to no scene is offered whatever is at the path it was given.
            if scene.starts_with(p.root.join(NO_SCENE))
                || matches!(scene.symlink_metadata(), Err(e) if absent(&e))
            {
                out.push(Pending {
                    set_aside,
                    ..orphan(scene, file, text, when)
                });
            }
            continue;
        };
        // Unless another window has saved the scene since it was read here.
        if text == node.file_text() && node.seen == crate::sync::Fingerprint::read(&scene) {
            let _ = try_remove_safe_recovery_file(&p.root, &file, Some(&text));
            continue;
        }
        let (front, body) = project::split_frontmatter(&text);
        // The scene can have been renamed since, or be another one that moved here when the copy
        // couldn't be moved away. The prompt shows both names.
        let kept_from = front
            .as_deref()
            .and_then(|f| project::front_scalar(f, "title"))
            .filter(|t| set_aside && !t.trim().is_empty() && *t != node.title);
        // Only if it is still what was read here: another window can have put another scene there.
        // Looked at before and after reading it, so that this is the very file that was read.
        let is = which(&scene);
        let still = node.seen == crate::sync::Fingerprint::read(&scene) && is == which(&scene);
        out.push(Pending {
            scene_is: is.filter(|_| still),
            scene,
            title: match kept_from {
                Some(from) => format!("{} (kept from “{from}”)", node.title),
                None => node.title.clone(),
            },
            when,
            file,
            saved_words: node.words(),
            recovered_words: crate::notes::count_words(&body),
            text,
            set_aside,
        });
    }
    // Several copies of one scene are listed together, newest first.
    out.sort_by(|a, b| a.scene.cmp(&b.scene).then_with(|| b.when.cmp(&a.when)));
    out
}

/// A copy whose scene is gone: titled from its own front matter, or its name.
fn orphan(scene: PathBuf, file: PathBuf, text: String, when: Option<SystemTime>) -> Pending {
    let (front, body) = project::split_frontmatter(&text);
    let title = front
        .as_deref()
        .and_then(|f| project::front_scalar(f, "title"))
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| {
            let stem = scene
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            stem.trim_start_matches(|c: char| c.is_ascii_digit() || c == '-')
                .replace('-', " ")
        });
    Pending {
        scene,
        title,
        when,
        file,
        saved_words: 0,
        recovered_words: crate::notes::count_words(&body),
        text,
        set_aside: false,
        scene_is: None,
    }
}

/// Keep the words of a copy whose scene is gone: a new file in the Trash,
/// named for the scene with "recovered" on it, never over anything already
/// there. Restoring it from the Trash puts it where the scene was. The
/// recovery copy goes once the words are safely written. Returns the new file.
pub fn keep_orphan(root: &Path, item: &Pending) -> Result<PathBuf> {
    use std::io::Write;
    let trash = project::trash_dir(root);
    fs::create_dir_all(&trash).with_context(|| format!("creating {}", trash.display()))?;
    let stem = item
        .scene
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "scene".into());
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut n = 1;
    // Its name can be as long as a name gets, and this one has more in it.
    const LONGEST: usize = 200;
    let stem = crate::names::cut(&stem, LONGEST);
    let (target, mut f) = loop {
        let count = if n == 1 {
            String::new()
        } else {
            format!("{n}-")
        };
        let target = trash.join(format!("{stamp}-{count}{stem}-recovered.md"));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
        {
            Ok(f) => break (target, f),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e).with_context(|| format!("writing {}", target.display())),
        }
    };
    if let Err(e) = f.write_all(item.text.as_bytes()).and_then(|_| f.sync_all()) {
        drop(f);
        let _ = fs::remove_file(&target);
        return Err(e).with_context(|| format!("writing {}", target.display()));
    }
    // The name has to be on disk too before the recovery copy goes, and so does a new Trash's.
    make_sure(root, &trash).with_context(|| format!("making sure of {}", target.display()))?;
    // Its scene can have been in the Trash itself, or nowhere, and nothing goes back to there.
    if !item.scene.starts_with(root.join(".grimoire")) {
        project::note_trash_origin(root, &target, &item.scene);
    }
    settle(root, item).with_context(|| {
        format!(
            "kept in Trash at {}, but couldn't remove the recovery copy {}",
            target.display(),
            item.file.display()
        )
    })?;
    Ok(target)
}

/// Every copy below `dir`, never through a link. An error once all that can be listed has been, if
/// some couldn't.
fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    let mut all = Ok(());
    for entry in fs::read_dir(dir)? {
        let kind = entry.and_then(|e| Ok((e.path(), e.file_type()?)));
        match kind {
            Ok((path, kind)) if kind.is_dir() => all = collect(&path, out).and(all),
            Ok((path, kind)) => {
                if kind.is_file() && path.extension().and_then(|s| s.to_str()) == Some("md") {
                    out.push(path);
                }
            }
            Err(e) => all = Err(e),
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(tag: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("grimoire-recovery-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("manuscript/01-Act-One")).unwrap();
        fs::write(
            d.join("manuscript/01-Act-One/01-Gravel.md"),
            "---\ntitle: Gravel\n---\n\nThe lot was empty.\n",
        )
        .unwrap();
        d
    }

    /// A power cut can leave half a letter at the end of a copy.
    #[test]
    fn a_copy_that_ends_in_half_a_letter_is_still_offered() {
        let d = book("half");
        let scene = d.join("manuscript/01-Act-One/01-Gravel.md");
        let copy = file_for(&d, &scene).unwrap();
        fs::create_dir_all(copy.parent().unwrap()).unwrap();
        fs::write(&copy, b"The last thing she wrote was caf\xc3").unwrap();
        let p = Project::load(&d).unwrap();
        let found = pending(&p);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].text, "The last thing she wrote was caf");
        settle(&d, &found[0]).unwrap();
        assert!(pending(&p).is_empty(), "it goes once it's dealt with");
        fs::remove_dir_all(&d).unwrap();
    }

    /// A scene's name can be as long as a drive allows, and the copy's is longer.
    #[test]
    fn a_scene_with_the_longest_name_has_a_place_in_the_trash() {
        let d = book("long-name");
        let name = format!("{}.md", "n".repeat(252));
        let scene = d.join("manuscript/01-Act-One").join(name);
        keep(&d, &scene, "Words with no scene.\n").unwrap();
        let found = pending(&Project::load(&d).unwrap());
        assert_eq!(found.len(), 1);
        let kept = keep_orphan(&d, &found[0]).unwrap();
        assert_eq!(fs::read_to_string(kept).unwrap(), "Words with no scene.\n");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_save_only_clears_the_words_its_own_window_kept() {
        let d = book("clear-own");
        let scene = d.join("manuscript/01-Act-One/01-Gravel.md");
        fs::write(&scene, "Saved.").unwrap();
        let file = file_for(&d, &scene).unwrap();
        let offered = || -> Vec<String> {
            let mut all: Vec<_> = pending(&Project::load(&d).unwrap())
                .into_iter()
                .map(|item| item.text)
                .collect();
            all.sort();
            all
        };
        // Its own go, and so do any the scene has.
        keep(&d, &scene, "Mine.").unwrap();
        clear(&d, &scene);
        assert!(!file.exists() && offered().is_empty());
        fs::write(&file, "Saved.").unwrap();
        clear(&d, &scene);
        assert!(!file.exists() && offered().is_empty());
        // Those another window left when it crashed are still offered, even over its own.
        keep(&d, &scene, "Mine again.").unwrap();
        fs::write(&file, "Theirs.").unwrap();
        clear(&d, &scene);
        assert!(!file.exists());
        assert_eq!(offered(), ["Theirs."]);
        // Words the writer took back into the scene are settled by saving it.
        fs::write(&file, "Taken up.").unwrap();
        let listed = pending(&Project::load(&d).unwrap());
        let item = listed.iter().find(|item| item.text == "Taken up.").unwrap();
        taken_up(&d, item);
        clear(&d, &scene);
        assert!(!file.exists());
        assert_eq!(offered(), ["Theirs."]);
    }

    #[test]
    fn words_to_decide_about_later_survive_saves_and_a_second_crash() {
        let d = book("later");
        let p = Project::load(&d).unwrap();
        let scene = d.join("manuscript/01-Act-One/01-Gravel.md");
        keep(&d, &scene, "First crash.\n").unwrap();
        let found = pending(&p);
        assert!(!found[0].set_aside);
        let kept_at = found[0].when;
        decide_later(&d, &found[0]).unwrap();
        assert!(!found[0].file.exists());

        // A file with two names in the project doesn't say which of them the words were for.
        #[cfg(unix)]
        {
            let (moved, twin) = (
                scene.with_file_name("03-Moved.md"),
                scene.with_file_name("02-Twin.md"),
            );
            keep(
                &d,
                &scene,
                "Whose are these?
",
            )
            .unwrap();
            let listed = pending(&Project::load(&d).unwrap());
            let item = listed.iter().find(|i| !i.set_aside).unwrap();
            fs::hard_link(&scene, &twin).unwrap();
            fs::rename(&scene, &moved).unwrap();
            assert!(place_now(&d, item).unwrap().starts_with(NO_SCENE));
            fs::remove_file(&twin).unwrap();
            assert_eq!(d.join(place_now(&d, item).unwrap()), moved);
            fs::rename(&moved, &scene).unwrap();
            clear(&d, &scene);
        }

        // Another window can settle it while the question is still open here. It is kept again, once.
        let listed = pending(&p).remove(0);
        assert!(listed.set_aside);
        decide_later(&d, &listed).unwrap();
        assert_eq!(pending(&p).len(), 1);
        fs::remove_file(&listed.file).unwrap();
        decide_later(&d, &listed).unwrap();
        decide_later(&d, &listed).unwrap();
        assert_eq!(pending(&p).len(), 1);
        // The same words kept for another scene aren't this one's.
        let one = pending(&p).remove(0);
        let other = scene.with_file_name("09-Other.md");
        fs::write(&other, "Another.").unwrap();
        keep(&d, &other, &one.text).unwrap();
        let theirs = pending(&Project::load(&d).unwrap());
        decide_later(&d, theirs.iter().find(|i| i.scene == other).unwrap()).unwrap();
        fs::remove_file(&one.file).unwrap();
        decide_later(&d, &one).unwrap();
        let mut scenes: Vec<_> = pending(&Project::load(&d).unwrap())
            .into_iter()
            .map(|i| i.scene)
            .collect();
        scenes.sort();
        assert_eq!(scenes, [scene.clone(), other.clone()]);
        for item in pending(&Project::load(&d).unwrap()) {
            if item.scene == other {
                settle(&d, &item).unwrap();
            }
        }
        fs::remove_file(&other).unwrap();

        // An ordinary save clears its own copy, and a second crash writes a new one.
        clear(&d, &scene);
        keep(&d, &scene, "Second crash.\n").unwrap();
        let found = pending(&p);
        let mut texts: Vec<_> = found
            .iter()
            .map(|i| (i.text.as_str(), i.set_aside, i.title.as_str()))
            .collect();
        texts.sort_unstable();
        assert_eq!(
            texts,
            [
                ("First crash.\n", true, "Gravel"),
                ("Second crash.\n", false, "Gravel")
            ]
        );
        assert!(found.iter().all(|i| i.scene == scene));
        // Set aside with the time they were kept, and nothing half-written beside them.
        let aside = found.iter().find(|i| i.set_aside).unwrap();
        assert_eq!(aside.when, kept_at);
        let folder = fs::read_dir(aside.file.parent().unwrap()).unwrap();
        assert_eq!(folder.count(), 1);

        // Asked again, both can wait again. Neither lands on the other.
        for item in &found {
            decide_later(&d, item).unwrap();
        }
        let again = pending(&p);
        assert_eq!(again.len(), 2);
        assert!(again.iter().all(|i| i.set_aside));
        for item in &again {
            settle(&d, item).unwrap();
        }
        assert!(pending(&p).is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn words_kept_after_the_list_was_made_are_not_cleared_with_it() {
        let d = book("later-newer");
        let p = Project::load(&d).unwrap();
        let scene = d.join("manuscript/01-Act-One/01-Gravel.md");
        keep(&d, &scene, "Listed.").unwrap();
        let listed = pending(&p);
        keep(&d, &scene, "Kept since.").unwrap();
        settle(&d, &listed[0]).unwrap();
        decide_later(&d, &listed[0]).unwrap();
        let mut texts: Vec<_> = pending(&p).into_iter().map(|i| i.text).collect();
        texts.sort_unstable();
        assert_eq!(texts, ["Kept since.", "Listed."]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn words_set_aside_follow_their_scene_and_never_join_another() {
        let d = book("later-moves");
        let (one, two) = (
            d.join("manuscript/01-Act-One/01-Gravel.md"),
            d.join("manuscript/01-Act-One/02-Dust.md"),
        );
        fs::write(&two, "---\ntitle: Dust\n---\n\nDry.\n").unwrap();
        for (scene, words) in [(&one, "Gravel's."), (&two, "Dust's.")] {
            keep(&d, scene, words).unwrap();
        }
        for item in pending(&Project::load(&d).unwrap()) {
            decide_later(&d, &item).unwrap();
        }
        let offered = || {
            let mut found: Vec<_> = pending(&Project::load(&d).unwrap())
                .into_iter()
                .map(|i| (i.scene, i.text))
                .collect();
            found.sort();
            found
        };
        let swapped = vec![
            (one.clone(), "Dust's.".into()),
            (two.clone(), "Gravel's.".into()),
        ];

        // The two scenes trade places, and then their folder is renamed.
        let tmp = d.join("manuscript/tmp.md");
        fs::rename(&one, &tmp).unwrap();
        fs::rename(&two, &one).unwrap();
        fs::rename(&tmp, &two).unwrap();
        follow_all(
            &d,
            &[(one.clone(), two.clone()), (two.clone(), one.clone())],
        );
        assert_eq!(offered(), swapped);
        let (from, to) = (
            d.join("manuscript/01-Act-One"),
            d.join("manuscript/01-Act-Two"),
        );
        fs::rename(&from, &to).unwrap();
        follow_all(&d, &[(from, to.clone())]);
        assert_eq!(
            offered(),
            [
                (to.join("01-Gravel.md"), "Dust's.".into()),
                (to.join("02-Dust.md"), "Gravel's.".to_string())
            ]
        );

        // A folder and the scenes in it move at once. Then another copy is set aside for a path
        // that has one, and both move on together.
        let back = d.join("manuscript/01-Act-One");
        fs::rename(&to, &back).unwrap();
        let cross = |from: &str, into: &str| (to.join(from), back.join(into));
        let (gravel, dust) = ("01-Gravel.md", "02-Dust.md");
        fs::rename(back.join(gravel), &tmp).unwrap();
        fs::rename(back.join(dust), back.join(gravel)).unwrap();
        fs::rename(&tmp, back.join(dust)).unwrap();
        follow_all(
            &d,
            &[
                (to.clone(), back.clone()),
                cross(gravel, dust),
                cross(dust, gravel),
            ],
        );
        let (gravel, dust) = (back.join(gravel), back.join(dust));
        assert_eq!(
            offered(),
            [
                (gravel.clone(), "Gravel's.".into()),
                (dust.clone(), "Dust's.".to_string())
            ]
        );
        keep(&d, &dust, "Dust's too.").unwrap();
        for item in pending(&Project::load(&d).unwrap()) {
            decide_later(&d, &item).unwrap();
        }
        for (from, into) in [(&dust, &tmp), (&tmp, &dust)] {
            fs::rename(from, into).unwrap();
            follow_all(&d, &[(from.clone(), into.clone())]);
        }
        assert_eq!(offered().len(), 3);
        follow_all(&d, &[(dust.clone(), gravel.clone()), (gravel, dust)]);
        let folders = fs::read_dir(dir(&d).join(SET_ASIDE)).unwrap().count();
        assert_eq!((offered().len(), folders), (3, 3));
        fs::rename(&back, &to).unwrap();
        follow_all(&d, &[(back, to.clone())]);
        for item in pending(&Project::load(&d).unwrap()) {
            if item.text == "Dust's too." {
                settle(&d, &item).unwrap();
            }
        }

        // A scene goes without WrOS, and another is moved to its path. Then the same for a folder.
        let (lost, other) = (to.join("03-Lost.md"), to.join("04-Other.md"));
        for (scene, words) in [(&lost, "Lost's."), (&other, "Other's.")] {
            fs::write(scene, "Saved.").unwrap();
            keep(&d, scene, words).unwrap();
        }
        for item in pending(&Project::load(&d).unwrap()) {
            decide_later(&d, &item).unwrap();
        }
        fs::rename(&other, &lost).unwrap();
        follow_all(&d, &[(other, lost.clone())]);
        let texts = |offered: Vec<(PathBuf, String)>| -> Vec<_> {
            offered.into_iter().map(|(_, text)| text).collect()
        };
        assert!(offered().contains(&(lost.clone(), "Other's.".into())));
        assert!(!texts(offered()).contains(&"Lost's.".into()));
        let (three, four) = (d.join("manuscript/03"), d.join("manuscript/04"));
        for (folder, words) in [(&three, "Three's."), (&four, "Four's.")] {
            fs::create_dir(folder).unwrap();
            fs::write(folder.join("01.md"), "Saved.").unwrap();
            keep(&d, &folder.join("01.md"), words).unwrap();
        }
        for item in pending(&Project::load(&d).unwrap()) {
            decide_later(&d, &item).unwrap();
        }
        fs::remove_dir_all(&three).unwrap();
        fs::rename(&four, &three).unwrap();
        follow_all(&d, &[(four, three.clone())]);
        assert!(offered().contains(&(three.join("01.md"), "Four's.".into())));
        assert!(!texts(offered()).contains(&"Three's.".into()));
        let trash = project::trash_dir(&d);
        let in_trash = |words: &str| {
            fs::read_dir(&trash)
                .unwrap()
                .any(|e| fs::read_to_string(e.unwrap().path()).is_ok_and(|text| text == words))
        };
        assert!(in_trash("Lost's.") && in_trash("Three's."));

        // Words whose scene was itself in the Trash don't go back there.
        let gone = trash.join("1-gone.md");
        fs::write(&gone, "Saved.").unwrap();
        follow_all(&d, &[(three.join("01.md"), gone.clone())]);
        fs::remove_file(&gone).unwrap();
        let mut checked = 0;
        for item in pending(&Project::load(&d).unwrap()) {
            if item.text == "Four's." || item.text == "Other's." {
                checked += 1;
                let kept = keep_orphan(&d, &item).unwrap();
                let from = project::trashed_from(&d, &kept);
                let was = (item.text == "Other's.").then(|| lost.clone());
                assert_eq!(from, was);
            }
        }
        assert_eq!(checked, 2);
        fs::remove_file(&lost).unwrap();
        fs::remove_dir_all(&three).unwrap();

        // The first is deleted, and a new scene takes its path.
        let again = to.join("01-Gravel.md");
        fs::remove_file(&again).unwrap();
        fs::write(&again, "Another scene.").unwrap();
        crate::history::set_aside(&d, &again).unwrap();
        assert_eq!(
            offered(),
            [(to.join("02-Dust.md"), "Gravel's.".to_string())]
        );
        let trash = project::trash_dir(&d);
        let kept: Vec<_> = fs::read_dir(trash)
            .unwrap()
            .filter_map(|e| fs::read_to_string(e.unwrap().path()).ok())
            .collect();
        assert!(kept.iter().any(|text| text == "Dust's."), "{kept:?}");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn words_never_pass_to_a_new_scene_even_when_the_trash_cannot_take_them() {
        let d = book("later-no-trash");
        let folder = d.join("manuscript/01-Act-One");
        let scene = folder.join("02-Dust.md");
        fs::write(&scene, "Saved.").unwrap();
        keep(&d, &scene, "Dust's.").unwrap();
        decide_later(&d, &pending(&Project::load(&d).unwrap())[0]).unwrap();
        fs::remove_file(&scene).unwrap();
        // A plain file where the Trash goes.
        fs::write(project::trash_dir(&d), "in the way").unwrap();
        let retired = std::cell::Cell::new(false);
        let made = project::create_with(&folder, "Dust", false, &|path| {
            assert!(!path.exists(), "before there is a scene to mistake it for");
            crate::history::set_aside(&d, path)?;
            retired.set(true);
            Ok(())
        })
        .unwrap();
        assert!(retired.get());
        assert_eq!(made, scene);
        let found = pending(&Project::load(&d).unwrap());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].text, "Dust's.");
        assert_eq!(found[0].title, "Dust");
        // Even in a project that came with a file there.
        fs::create_dir_all(d.join(NO_SCENE)).unwrap();
        fs::write(d.join(NO_SCENE).join("02-Dust.md"), "Planted.").unwrap();
        assert_eq!(pending(&Project::load(&d).unwrap()), found);
        assert_eq!(found[0].scene, d.join(NO_SCENE).join("02-Dust.md"));
        // Once the Trash can take them, they go there, and come back from it to the manuscript.
        fs::remove_file(project::trash_dir(&d)).unwrap();
        let kept = keep_orphan(&d, &found[0]).unwrap();
        assert_eq!(project::trashed_from(&d, &kept), None);
        assert!(pending(&Project::load(&d).unwrap()).is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn a_scene_is_not_made_where_older_words_cannot_be_moved_away() {
        use std::os::unix::fs::PermissionsExt;
        let d = book("later-stuck");
        let folder = d.join("manuscript/01-Act-One");
        let (dust, other) = (folder.join("02-Dust.md"), folder.join("03-Other.md"));
        fs::write(&dust, "---\ntitle: Dust\n---\n\nSaved.\n").unwrap();
        fs::write(&other, "---\ntitle: Other\n---\n\nSaved.\n").unwrap();
        keep(&d, &dust, "---\ntitle: Dust\n---\n\nDust's.\n").unwrap();
        decide_later(&d, &pending(&Project::load(&d).unwrap())[0]).unwrap();
        fs::remove_file(&dust).unwrap();
        let locked = dir(&d).join(SET_ASIDE);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
        fs::remove_file(&other).unwrap();
        let retire = |path: &Path| crate::history::set_aside(&d, path);
        assert!(project::create_with(&folder, "Dust", false, &retire).is_err());
        assert!(!dust.exists());
        // Nor where they can't even be listed, at the top or further down.
        let inside = fs::read_dir(&locked)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let below = inside.join("manuscript/01-Act-One");
        for hidden in [&locked, &below] {
            let mode = fs::metadata(hidden).unwrap().permissions();
            fs::set_permissions(hidden, fs::Permissions::from_mode(0o111)).unwrap();
            let made = if hidden == &locked {
                project::create_with(&folder, "Dust", false, &retire)
            } else {
                crate::history::set_aside(&d, &folder).map(|()| folder.clone())
            };
            fs::set_permissions(hidden, mode).unwrap();
            assert!(made.is_err(), "{}", hidden.display());
        }
        assert!(!dust.exists());
        // One that moved here can't be stopped, so the prompt says whose words they are.
        fs::write(&dust, "---\ntitle: Other\n---\n\nSaved.\n").unwrap();
        follow_all(&d, &[(other, dust)]);
        let found = pending(&Project::load(&d).unwrap());
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Other (kept from “Dust”)");
        let _ = fs::remove_dir_all(&d);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn r5_interrupted_saves_keep_their_long_scene_names() {
        let d = tempfile::tempdir().unwrap();
        let folder = d.path().join("manuscript");
        fs::create_dir(&folder).unwrap();
        let prefix = "a".repeat(100);
        let a = folder.join(format!("{prefix}.md"));
        let b = folder.join(format!("{prefix}b.md"));
        fs::write(&a, "Words of A.").unwrap();
        fs::write(&b, "Words of B.").unwrap();

        let stage = crate::atomic::temp_path(&b);
        let name = stage.file_name().unwrap().to_str().unwrap();
        let (before, tail) = name.rsplit_once('.').unwrap();
        let (stem_pid, count) = before.rsplit_once('.').unwrap();
        let (stem, _) = stem_pid.rsplit_once('.').unwrap();
        let stage = stage.with_file_name(format!("{stem}.4999999.{count}.{tail}"));
        fs::write(&stage, "B after editing.").unwrap();
        let legacy = folder.join(format!(".~lock.{prefix}.4999998.0.tmp"));
        fs::write(&legacy, "Words with no known scene.").unwrap();

        let p = Project::load(d.path()).unwrap();
        assert_eq!(adopt_interrupted_saves(&p), 2);
        assert!(crate::history::versions(d.path(), &a).is_empty());
        assert_eq!(
            crate::history::versions(d.path(), &b)[0].text,
            "B after editing."
        );
        let trash = project::trash_dir(d.path());
        assert!(fs::read_dir(&trash).unwrap().flatten().any(|item| {
            fs::read_to_string(item.path()).is_ok_and(|t| t == "Words with no known scene.")
        }));
        assert!(!stage.exists());
        assert!(!legacy.exists());
    }

    /// On a drive that can't swap two files, a save moves its new words aside
    /// once more before it gives them the scene's name. The power goes there:
    /// the old version comes back, and the new one has a hidden name of a
    /// hidden name.
    #[cfg(target_os = "linux")]
    #[test]
    fn new_words_that_were_moved_aside_twice_go_into_the_history_too() {
        let d = tempfile::tempdir().unwrap();
        let folder = d.path().join("manuscript");
        fs::create_dir(&folder).unwrap();
        let scene = folder.join("01-Lamp.md");
        fs::write(&scene, "Wren lit the lamp.\n").unwrap();
        // No process has this number: Linux stops at 4,194,304.
        let dead = |path: &Path| {
            let name = path.file_name().unwrap().to_str().unwrap();
            let own = format!(".{}.", std::process::id());
            path.with_file_name(name.replace(&own, ".4999999."))
        };
        for times in [1, 2] {
            let mut left = scene.clone();
            for _ in 0..times {
                left = dead(&crate::atomic::temp_path(&left));
            }
            let words = format!("The words of an evening, aside {times} times.\n");
            fs::write(&left, &words).unwrap();

            let p = Project::load(d.path()).unwrap();
            adopt_interrupted_saves(&p);
            assert!(
                crate::history::versions(d.path(), &scene)
                    .iter()
                    .any(|v| v.text == words),
                "the new words are only in {}, where nobody looks",
                left.display()
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn what_a_crash_leaves_of_a_save_goes_into_the_history() {
        let d = book("interrupted-save");
        let folder = d.join("manuscript/01-Act-One");
        let scene = folder.join("01-Gravel.md");
        let saved = fs::read_to_string(&scene).unwrap();
        // No process has these numbers: Linux stops at 4,194,304.
        let left = |name: &str, pid: u64| folder.join(format!(".~lock.{name}.{pid}.tmp"));
        fs::write(left("01-Gravel.md", 4_999_991), "Another program's words.").unwrap();
        fs::write(left("01-Gravel.md.4999992", 3), "And a later save's.").unwrap();
        fs::write(left("01-Gravel.md", 4_999_993), &saved).unwrap();
        fs::write(left("09-Gone.md", 4_999_994), "Its scene has gone.").unwrap();
        let empty = d.join("manuscript/02-Act-Two");
        fs::create_dir(&empty).unwrap();
        fs::write(
            empty.join(".~lock.01-Only.md.4999996.tmp"),
            "The only one in its folder.",
        )
        .unwrap();
        // Ones that are being written, or aren't a scene's, are left alone.
        let own = left("01-Gravel.md", std::process::id().into());
        let other = folder.join(".~lock.notes.txt.4999995.tmp");
        fs::write(&own, "Half a sa").unwrap();
        // One from before a restart can have a number that this process, or another program, has
        // now. A scene's old file that was just swapped out is as old, but only by when it was
        // written.
        let now = SystemTime::now();
        let yesterday = now - std::time::Duration::from_secs(86_400);
        assert!(still_saving(std::process::id(), now));
        assert!(!still_saving(std::process::id(), yesterday));
        let swapped = folder.join(format!(".~lock.01-Gravel.md.{}.1.tmp", std::process::id()));
        fs::write(&swapped, "Just swapped out.").unwrap();
        fs::File::options()
            .write(true)
            .open(&swapped)
            .unwrap()
            .set_modified(yesterday)
            .unwrap();
        fs::write(&other, "Not a scene.").unwrap();

        let p = Project::load(&d).unwrap();
        // Nothing is touched while another window has its turn in that folder.
        let turn = crate::sync::swap_turn(&scene);
        assert_eq!(adopt_interrupted_saves(&p), 1);
        drop(turn);
        assert_eq!(adopt_interrupted_saves(&p), 3);
        assert_eq!(fs::read_dir(&empty).unwrap().count(), 0);
        assert_eq!(fs::read_to_string(&scene).unwrap(), saved);
        let mut texts: Vec<_> = crate::history::versions(&d, &scene)
            .into_iter()
            .map(|v| v.text)
            .collect();
        texts.sort();
        assert_eq!(texts, ["And a later save's.", "Another program's words."]);
        let trash = project::trash_dir(&d);
        let gone = fs::read_dir(&trash)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| fs::read_to_string(p).unwrap() == "Its scene has gone.")
            .unwrap();
        assert_eq!(
            project::trashed_from(&d, &gone),
            Some(folder.join("09-Gone.md"))
        );
        let hidden: Vec<_> = fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| crate::atomic::is_temp(p))
            .collect();
        assert_eq!(hidden.len(), 3);
        assert!([own, other, swapped].iter().all(|p| hidden.contains(p)));
        assert_eq!(adopt_interrupted_saves(&Project::load(&d).unwrap()), 0);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_project_folder_named_like_the_one_for_later_keeps_its_own_copies() {
        let d = book("later-namesake");
        let scene = d.join("set-aside/2026/manuscript/01-Act-One/01-Gravel.md");
        fs::create_dir_all(scene.parent().unwrap()).unwrap();
        fs::write(&scene, "Its own.").unwrap();
        keep(&d, &scene, "Its unsaved words.").unwrap();
        fs::remove_file(&scene).unwrap();
        let found = pending(&Project::load(&d).unwrap());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].text, "Its unsaved words.");
        assert!(found[0].scene == scene && !found[0].set_aside);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_copy_taken_to_be_checked_still_belongs_to_its_scene() {
        // As it is left if WrOS stops while checking it, or can't put it back.
        let d = book("later-stopped");
        let p = Project::load(&d).unwrap();
        let scene = d.join("manuscript/01-Act-One/01-Gravel.md");
        keep(&d, &scene, "Kept.").unwrap();
        let listed = pending(&p);
        let left = dir(&d).join(".set-aside/1766460000-4242-000000007/manuscript/01-Act-One");
        fs::create_dir_all(&left).unwrap();
        fs::rename(&listed[0].file, left.join("01-Gravel.md")).unwrap();
        let found = pending(&p);
        assert_eq!(found.len(), 1);
        assert_eq!((&found[0].scene, found[0].text.as_str()), (&scene, "Kept."));
        // Settled, it leaves nothing behind.
        settle(&d, &found[0]).unwrap();
        assert!(pending(&p).is_empty());
        #[cfg(unix)]
        assert!(!dir(&d).join(".set-aside").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_chapter_called_manuscript_is_not_taken_for_the_project() {
        let d = book("later-manuscript");
        let act = d.join("manuscript/01-Act-One");
        fs::create_dir(act.join("manuscript")).unwrap();
        let settings = crate::project_files::path(&d, crate::project_files::FileKind::Settings);
        fs::write(
            &settings,
            "title = \"Later\"
",
        )
        .unwrap();
        assert_eq!(project::book_root(&act), Some(d.clone()));
        // Without a settings file, the folder WrOS keeps its own files in tells.
        fs::remove_file(settings).unwrap();
        fs::create_dir_all(d.join(".grimoire")).unwrap();
        assert_eq!(project::book_root(&act), Some(d.clone()));
        // Without either, the nearest one is as good a guess as any.
        fs::remove_dir_all(d.join(".grimoire")).unwrap();
        assert_eq!(project::book_root(&act), Some(act));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn words_another_window_sets_aside_during_a_move_stay_with_their_scene() {
        let d = book("later-meanwhile");
        let (one, two) = (
            d.join("manuscript/01-Act-One/01-Gravel.md"),
            d.join("manuscript/01-Act-One/02-Dust.md"),
        );
        fs::write(&two, "---\ntitle: Dust\n---\n\nDry.\n").unwrap();
        let trade = || -> Result<()> {
            let tmp = d.join("manuscript/tmp.md");
            fs::rename(&one, &tmp)?;
            fs::rename(&two, &one)?;
            Ok(fs::rename(&tmp, &two)?)
        };
        let swap = [(one.clone(), two.clone()), (two.clone(), one.clone())];
        let listed = |scene: &Path, words: &str| {
            keep(&d, scene, words).unwrap();
            let found = pending(&Project::load(&d).unwrap());
            found.into_iter().find(|item| item.text == words).unwrap()
        };
        let offered = |words: &str| {
            let found = pending(&Project::load(&d).unwrap());
            found.into_iter().find(|item| item.text == words).unwrap()
        };

        // The other window has them on its list, and the writer decides there during the move.
        let item = listed(&one, "Gravel's.");
        let mut other = None;
        while_moving(&swap, || {
            trade()?;
            let root = d.clone();
            let window = std::thread::spawn(move || decide_later(&root, &item));
            std::thread::sleep(std::time::Duration::from_millis(200));
            assert!(!window.is_finished(), "it waits for its turn");
            other = Some(window);
            Ok(())
        })
        .unwrap();
        other.unwrap().join().unwrap().unwrap();
        assert_eq!(offered("Gravel's.").scene, two);

        // Or decides after it, by a list from before.
        let item = listed(&two, "Gravel's too.");
        while_moving(&swap, trade).unwrap();
        decide_later(&d, &item).unwrap();
        assert_eq!(offered("Gravel's too.").scene, one);
        assert_eq!(offered("Gravel's.").scene, one);

        let item = listed(&two, "Dust's.");
        decide_later(&d, &item).unwrap();
        assert_eq!(offered("Dust's.").scene, two);
        // Saved since in the other window, or deleted and made anew: that can't be told, so the words
        // are offered without a scene.
        let item = listed(&two, "Dust's, saved since.");
        let text = fs::read_to_string(&two).unwrap();
        project::write_atomic(&two, &format!("{text}More.\n")).unwrap();
        decide_later(&d, &item).unwrap();
        let nowhere = d.join(NO_SCENE);
        assert!(offered("Dust's, saved since.").scene.starts_with(&nowhere));

        // One that says what the scene said when this window read it stays once that has changed.
        let item = listed(&two, "Dust again.");
        decide_later(&d, &item).unwrap();
        let text = fs::read_to_string(&two).unwrap();
        project::write_atomic(&two, "Dust again.").unwrap();
        let read = Project::load(&d).unwrap();
        project::write_atomic(&two, &text).unwrap();
        assert!(pending(&read).iter().any(|item| item.text == "Dust again."));
        assert_eq!(offered("Dust again.").scene, two);

        // This window read the project before the other moved the scenes. It can't tell either.
        keep(&d, &two, "Dust's, by an old list.").unwrap();
        let read = Project::load(&d).unwrap();
        while_moving(&swap, trade).unwrap();
        for item in pending(&read) {
            if item.text == "Dust's, by an old list." {
                decide_later(&d, &item).unwrap();
            }
        }
        while_moving(&swap, trade).unwrap();
        assert!(
            offered("Dust's, by an old list.")
                .scene
                .starts_with(&nowhere)
        );

        // A scene that went to the Trash meanwhile has its words back when it comes back itself.
        // One made at its old path, with its very title, isn't it.
        let item = listed(&two, "Dust's, deleted.");
        let gone = project::trash(&d, &two).unwrap();
        let text = fs::read_to_string(&gone).unwrap();
        fs::write(&two, &text).unwrap();
        decide_later(&d, &item).unwrap();
        assert_eq!(offered("Dust's, deleted.").scene, gone);
        fs::remove_file(&two).unwrap();
        assert_eq!(project::restore(&d, &gone).unwrap(), two);
        assert_eq!(offered("Dust's, deleted.").scene, two);

        // Another one there that isn't it, with the scene itself gone, doesn't get them.
        let item = listed(&two, "Dust's last.");
        let new = "---\ntitle: Newcomer\n---\n\nNew.\n";
        project::write_atomic(&two, new).unwrap();
        decide_later(&d, &item).unwrap();
        assert!(offered("Dust's last.").scene.starts_with(d.join(NO_SCENE)));

        // A file where the scene's folder was means the scene is gone, and its words are offered.
        fs::remove_dir_all(one.parent().unwrap()).unwrap();
        fs::write(one.parent().unwrap(), "a file").unwrap();
        assert_eq!(pending(&Project::load(&d).unwrap()).len(), 8);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn restoring_onto_older_words_does_not_wait_for_itself() {
        let d = book("later-restore");
        let scene = d.join("manuscript/01-Act-One/02-Dust.md");
        fs::write(&scene, "---\ntitle: Dust\n---\n\nDry.\n").unwrap();
        let gone = project::trash(&d, &scene).unwrap();
        // Words of others that were here before it, left without their scenes.
        for n in 0..3 {
            let words = dir(&d).join(SET_ASIDE).join(format!("{n}"));
            let file = words.join("manuscript/01-Act-One/02-Dust.md");
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, format!("Older {n}.")).unwrap();
        }
        let start = std::time::Instant::now();
        assert_eq!(project::restore(&d, &gone).unwrap(), scene);
        assert!(start.elapsed().as_millis() < 1500, "{:?}", start.elapsed());
        assert!(pending(&Project::load(&d).unwrap()).is_empty());
        // Where they came from is on record all the same.
        let trash = project::trash_dir(&d);
        let older: Vec<_> = fs::read_dir(&trash)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| fs::read_to_string(p).is_ok_and(|text| text.starts_with("Older")))
            .collect();
        assert_eq!(older.len(), 3);
        for file in older {
            assert_eq!(project::trashed_from(&d, &file), Some(scene.clone()));
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_scene_moved_in_two_steps_keeps_its_words() {
        let d = book("later-steps");
        let folder = d.join("manuscript/01-Act-One");
        for entry in fs::read_dir(&folder).unwrap() {
            fs::remove_file(entry.unwrap().path()).unwrap();
        }
        let scene = |name: &str, title: &str| {
            let file = folder.join(name);
            fs::write(
                &file,
                format!(
                    "---
title: {title}
---

Saved.
"
                ),
            )
            .unwrap();
            file
        };
        // One has no number, so moving another past it numbers them all first.
        scene("00-Other.md", "Other");
        let moving = scene("03-X.md", "X");
        scene("Y.md", "Y");
        keep(&d, &moving, "X's.").unwrap();
        decide_later(&d, &pending(&Project::load(&d).unwrap())[0]).unwrap();
        project::move_item(&d, &moving, false).unwrap();
        let found = pending(&Project::load(&d).unwrap());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].text, "X's.");
        let now = fs::read_to_string(&found[0].scene).unwrap();
        assert!(now.contains("title: X"), "{now}");
        // Into the Trash and back too.
        let gone = project::trash(&d, &found[0].scene).unwrap();
        let back = project::restore(&d, &gone).unwrap();
        let found = pending(&Project::load(&d).unwrap());
        assert_eq!((found.len(), &found[0].scene), (1, &back));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_move_that_stops_anywhere_never_gives_one_scene_the_words_of_another() {
        let d = book("later-moving");
        let (one, two) = (
            d.join("manuscript/01-Act-One/01-Gravel.md"),
            d.join("manuscript/01-Act-One/02-Dust.md"),
        );
        fs::write(&two, "---\ntitle: Dust\n---\n\nDry.\n").unwrap();
        for (scene, words) in [(&one, "Gravel's."), (&two, "Dust's.")] {
            keep(&d, scene, words).unwrap();
        }
        for item in pending(&Project::load(&d).unwrap()) {
            decide_later(&d, &item).unwrap();
        }
        let offered = || {
            let mut found: Vec<_> = pending(&Project::load(&d).unwrap())
                .into_iter()
                .map(|i| (i.text, i.scene))
                .collect();
            found.sort();
            found
        };
        let start = [
            ("Dust's.".to_string(), two.clone()),
            ("Gravel's.".to_string(), one.clone()),
        ];
        assert_eq!(offered(), start);
        let swap = [(one.clone(), two.clone()), (two.clone(), one.clone())];
        let nowhere = |found: Vec<(String, PathBuf)>| {
            found.len() == 2 && found.iter().all(|(_, s)| s.starts_with(d.join(NO_SCENE)))
        };

        // A move that fails puts everything back.
        let failed: Result<()> = while_moving(&swap, || {
            assert!(nowhere(offered()));
            anyhow::bail!("no room")
        });
        assert!(failed.is_err());
        assert_eq!(offered(), start);

        // One that fails and can't be undone, with the scenes left at each other's place, gives
        // neither the other's.
        let trade = || {
            let tmp = d.join("manuscript/tmp.md");
            fs::rename(&one, &tmp).unwrap();
            fs::rename(&two, &one).unwrap();
            fs::rename(&tmp, &two).unwrap();
        };
        let failed: Result<()> = while_moving(&swap, || {
            trade();
            anyhow::bail!("and no way back")
        });
        assert!(failed.is_err());
        assert!(nowhere(offered()));
        // Nor does trying again, whether that works or not.
        let again: Result<()> = while_moving(&swap, || anyhow::bail!("nor now"));
        assert!(again.is_err());
        assert!(nowhere(offered()));
        while_moving(&swap, || {
            trade();
            Ok(())
        })
        .unwrap();
        assert!(nowhere(offered()));
        for item in pending(&Project::load(&d).unwrap()) {
            settle(&d, &item).unwrap();
        }
        for (scene, words) in [(&one, "Gravel's."), (&two, "Dust's.")] {
            keep(&d, scene, words).unwrap();
        }
        for item in pending(&Project::load(&d).unwrap()) {
            decide_later(&d, &item).unwrap();
        }
        assert_eq!(offered(), start);

        // While the files move, and if it stops there, the words belong to no scene. Then each
        // scene has its own.
        while_moving(&swap, || {
            let tmp = d.join("manuscript/tmp.md");
            fs::rename(&one, &tmp)?;
            fs::rename(&two, &one)?;
            fs::rename(&tmp, &two)?;
            assert!(nowhere(offered()));
            Ok(())
        })
        .unwrap();
        let swapped = [
            ("Dust's.".to_string(), one.clone()),
            ("Gravel's.".to_string(), two.clone()),
        ];
        assert_eq!(offered(), swapped);

        // Dust goes without WrOS. While Gravel's own old words can't be moved out of the way,
        // nothing takes that path.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let kept = pending(&Project::load(&d).unwrap())
                .into_iter()
                .find(|i| i.scene == two)
                .unwrap();
            let folder = kept.file.parent().unwrap().to_path_buf();
            fs::remove_file(&two).unwrap();
            let lock = |mode| {
                fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
            };
            lock(0o555);
            let moved = crate::review_notes::tracked_rename(&one, &two);
            lock(0o755);
            assert!(format!("{:#}", moved.unwrap_err()).contains("out of its way"));
            assert!(one.exists() && !two.exists());
            // Once they can, the arriving scene has only its own.
            crate::review_notes::tracked_rename(&one, &two).unwrap();
            assert_eq!(offered(), [("Dust's.".to_string(), two.clone())]);

            // On some drives a new name can be the same file: other capitals, say. Its own words
            // aren't taken for an earlier scene's.
            let alias = two.with_file_name("02-dust.md");
            fs::hard_link(&two, &alias).unwrap();
            while_moving(&[(two.clone(), alias.clone())], || {
                assert!(offered()[0].1.starts_with(d.join(NO_SCENE)));
                Ok(fs::remove_file(&two)?)
            })
            .unwrap();
            assert_eq!(offered(), [("Dust's.".to_string(), alias.clone())]);

            // If the last step can't be done, they wait as words of no scene too.
            let long = d.join("manuscript").join("x".repeat(300));
            follow_all(&d, &[(alias, long)]);
            assert!(offered()[0].1.starts_with(d.join(NO_SCENE)));
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn listed_words_are_kept_even_if_another_window_cleared_their_file() {
        let d = book("later-cleared");
        let scene = d.join("manuscript/01-Act-One/01-Gravel.md");
        keep(&d, &scene, "Listed.").unwrap();
        let listed = pending(&Project::load(&d).unwrap());
        clear(&d, &scene);
        assert!(!listed[0].file.exists());
        decide_later(&d, &listed[0]).unwrap();
        let found = pending(&Project::load(&d).unwrap());
        assert_eq!((found.len(), found[0].text.as_str()), (1, "Listed."));
        settle(&d, &found[0]).unwrap();
        let kept = keep_orphan(&d, &listed[0]).unwrap();
        assert_eq!(fs::read_to_string(kept).unwrap(), "Listed.");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_copy_that_can_no_longer_be_read_is_never_cleared() {
        let d = book("later-unreadable");
        let scene = d.join("manuscript/01-Act-One/01-Gravel.md");
        keep(&d, &scene, "Listed.").unwrap();
        let listed = pending(&Project::load(&d).unwrap());
        let damaged = b"words \xff and more";
        fs::write(&listed[0].file, damaged).unwrap();
        assert!(settle(&d, &listed[0]).is_err());
        assert!(decide_later(&d, &listed[0]).is_err());
        assert_eq!(fs::read(&listed[0].file).unwrap(), damaged);
        let folder = listed[0].file.parent().unwrap();
        assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn words_set_aside_for_a_scene_that_goes_are_still_offered_under_its_name() {
        let d = book("later-gone");
        let scene = d.join("manuscript/01-Act-One/01-Gravel.md");
        keep(&d, &scene, "Unsaved.\n").unwrap();
        decide_later(&d, &pending(&Project::load(&d).unwrap())[0]).unwrap();
        fs::remove_file(&scene).unwrap();
        let found = pending(&Project::load(&d).unwrap());
        assert_eq!(found.len(), 1);
        assert_eq!((&found[0].scene, found[0].set_aside), (&scene, true));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_kept_copy_that_differs_is_offered_and_an_identical_one_is_dropped() {
        let d = book("offer");
        let p = Project::load(&d).unwrap();
        let scene = d.join("manuscript/01-Act-One/01-Gravel.md");

        keep(
            &d,
            &scene,
            "---\ntitle: Gravel\n---\n\nThe lot was empty except for the truck.\n",
        )
        .unwrap();
        let found = pending(&p);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Gravel");
        assert_eq!((found[0].saved_words, found[0].recovered_words), (4, 8));

        // Saved for real: the kept copy now matches and quietly goes away.
        keep(
            &d,
            &scene,
            &p.nodes
                .iter()
                .find(|n| n.path == scene)
                .unwrap()
                .file_text(),
        )
        .unwrap();
        assert!(pending(&p).is_empty());
        assert!(!file_for(&d, &scene).unwrap().exists());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn words_whose_scene_is_gone_are_offered_and_kept_in_the_trash() {
        let d = book("rv-orphan");
        let gone = d.join("manuscript/01-Act-One/02-Rain.md");
        let text = "---\ntitle: \"Rain, at Last\"\n---\n\nAda Quill ran for the bus.\n";
        keep(&d, &gone, text).unwrap();
        let p = Project::load(&d).unwrap();
        let found = pending(&p);
        assert_eq!(found.len(), 1, "an orphan is still offered");
        let o = &found[0];
        assert_eq!(o.scene, gone);
        assert_eq!(o.title, "Rain, at Last");
        assert_eq!((o.saved_words, o.recovered_words), (0, 6));

        // Something already wears the name it would take: never written over.
        let trash = project::trash_dir(&d);
        let first = keep_orphan(&d, o).unwrap();
        assert!(first.starts_with(&trash), "{}", first.display());
        let name = first.file_name().unwrap().to_string_lossy().to_string();
        assert!(
            name.contains("02-Rain") && name.contains("recovered"),
            "{name}"
        );
        assert_eq!(fs::read_to_string(&first).unwrap(), text);
        assert!(!o.file.exists(), "the recovery copy is done with");
        assert!(pending(&p).is_empty());

        keep(&d, &gone, "---\ntitle: Rain\n---\n\nA second try.\n").unwrap();
        let again = pending(&p);
        let second = keep_orphan(&d, &again[0]).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read_to_string(&first).unwrap(), text, "untouched");
        assert!(
            fs::read_to_string(&second)
                .unwrap()
                .contains("A second try.")
        );
        // And restoring it from the Trash puts it where the scene was.
        let back = project::restore(&d, &first).unwrap();
        assert_eq!(back, gone);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_scene_outside_the_book_never_touches_anything() {
        let d = book("rv-outside");
        let elsewhere = std::env::temp_dir().join(format!(
            "grimoire-recovery-rv-elsewhere-{}.md",
            std::process::id()
        ));
        fs::write(&elsewhere, "Ada's own file.").unwrap();
        assert!(keep(&d, &elsewhere, "other words").is_err());
        clear(&d, &elsewhere);
        assert_eq!(fs::read_to_string(&elsewhere).unwrap(), "Ada's own file.");
        fs::remove_file(&elsewhere).unwrap();
        fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn linked_recovery_never_deletes_manuscript() {
        use std::os::unix::fs::symlink;

        // 1. Directory link recovery/manuscript -> manuscript
        let d = book("link-manuscript");
        let scene = d.join("manuscript/01-Act-One/01-Gravel.md");
        let original = fs::read_to_string(&scene).unwrap();
        let rec = dir(&d);
        fs::create_dir_all(&rec).unwrap();
        symlink(d.join("manuscript"), rec.join("manuscript")).unwrap();

        let p = Project::load(&d).unwrap();
        assert!(
            pending(&p).is_empty(),
            "linked manuscript must not be offered"
        );
        assert_eq!(
            fs::read_to_string(&scene).unwrap(),
            original,
            "pending must not delete live scene through directory link"
        );
        assert!(
            keep(&d, &scene, "recovery attempt").is_err(),
            "keep must reject linked ancestor directory"
        );
        assert_eq!(
            fs::read_to_string(&scene).unwrap(),
            original,
            "keep must leave live bytes untouched"
        );
        clear(&d, &scene);
        assert_eq!(
            fs::read_to_string(&scene).unwrap(),
            original,
            "clear must not remove live scene through directory link"
        );
        fs::remove_dir_all(&d).unwrap();

        // 2. Linked recovery root: .grimoire/recovery -> project root
        let d2 = book("link-root");
        let scene2 = d2.join("manuscript/01-Act-One/01-Gravel.md");
        let original2 = fs::read_to_string(&scene2).unwrap();
        fs::create_dir_all(d2.join(".grimoire")).unwrap();
        symlink(&d2, dir(&d2)).unwrap();

        let p2 = Project::load(&d2).unwrap();
        assert!(
            pending(&p2).is_empty(),
            "linked recovery root must be rejected"
        );
        assert_eq!(fs::read_to_string(&scene2).unwrap(), original2);
        assert!(keep(&d2, &scene2, "recovery attempt").is_err());
        assert_eq!(fs::read_to_string(&scene2).unwrap(), original2);
        clear(&d2, &scene2);
        assert_eq!(fs::read_to_string(&scene2).unwrap(), original2);
        fs::remove_dir_all(&d2).unwrap();

        // 3. Symlink loop inside recovery
        let d3 = book("link-loop");
        let scene3 = d3.join("manuscript/01-Act-One/01-Gravel.md");
        let original3 = fs::read_to_string(&scene3).unwrap();
        let rec3 = dir(&d3);
        fs::create_dir_all(&rec3).unwrap();
        symlink(&rec3, rec3.join("loop")).unwrap();

        let p3 = Project::load(&d3).unwrap();
        assert!(
            pending(&p3).is_empty(),
            "symlink loop must not recurse or crash"
        );
        assert_eq!(fs::read_to_string(&scene3).unwrap(), original3);
        fs::remove_dir_all(&d3).unwrap();
    }

    #[test]
    fn clearing_removes_the_copy() {
        let d = book("clear");
        let scene = d.join("manuscript/01-Act-One/01-Gravel.md");
        keep(&d, &scene, "anything").unwrap();
        assert!(file_for(&d, &scene).unwrap().exists());
        clear(&d, &scene);
        assert!(!file_for(&d, &scene).unwrap().exists());
        fs::remove_dir_all(&d).unwrap();
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static FAIL_DIRECTORY_SYNC: std::cell::Cell<bool> = const {std::cell::Cell::new(false)};
}
