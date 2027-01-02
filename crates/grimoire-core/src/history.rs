//! Scene history: dated copies of a scene, kept as you work.
//!
//! Autosave writes every couple of seconds, which is far too often to keep
//! every version, so a new copy is kept at most every few minutes — plus the
//! scene as it was on disk before this session first changed it, and a copy
//! before anything drastic (restoring an old version, replacing across the
//! book). Copies live at `.grimoire/history/<scene path>/<date>_<time>.md`:
//! ordinary Markdown files, readable without Grimoire.

use anyhow::{Context, Result};
use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::project;

/// How far apart ordinary snapshots are kept.
pub const GAP: Duration = Duration::from_secs(5 * 60);

const STAMP: &str = "%Y-%m-%d_%H%M%S";

pub fn dir_for(root: &Path, scene: &Path) -> PathBuf {
    root.join(".grimoire")
        .join("history")
        .join(crate::names::nfc(&raw_rel(root, scene)))
}

/// The scene's place in the book as spelled on disk. History is kept under
/// the composed (NFC) spelling so a Mac that hands over `e` + accent and a
/// Linux machine that wrote `é` share one scene's versions; this is the
/// spelling older history may have been kept under.
fn raw_rel(root: &Path, scene: &Path) -> PathBuf {
    let rel = scene.strip_prefix(root).unwrap_or(scene);
    // Only a scene has an ending to take off. A folder called `Vol. 1` hasn't.
    if rel.extension().is_some_and(|e| e == "md") {
        rel.with_extension("")
    } else {
        rel.to_path_buf()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    pub file: PathBuf,
    pub when: DateTime<Local>,
    pub text: String,
}

impl Version {
    pub fn body(&self) -> String {
        project::split_frontmatter(&self.text).1
    }

    pub fn words(&self) -> usize {
        crate::notes::count_words(&self.body())
    }
}

/// Every kept version of a scene, newest first.
pub fn versions(root: &Path, scene: &Path) -> Vec<Version> {
    stamped(root, scene)
        .into_iter()
        .filter_map(|(file, when)| {
            let text = fs::read_to_string(&file).ok()?;
            Some(Version { file, when, text })
        })
        .collect()
}

/// How many copies one page of history holds, and how much text it reads before it stops early.
pub const PAGE: usize = 100;
const PAGE_BYTES: usize = 16 * 1024 * 1024;

/// The next page of kept versions older than `after`, newest first, and whether older ones remain.
/// Copies that can't be read are passed over, as in [`versions`].
pub fn page(root: &Path, scene: &Path, after: Option<&Path>) -> (Vec<Version>, bool) {
    page_within(root, scene, after, PAGE, PAGE_BYTES)
}

fn page_within(
    root: &Path,
    scene: &Path,
    after: Option<&Path>,
    count: usize,
    bytes: usize,
) -> (Vec<Version>, bool) {
    let listed = stamped(root, scene);
    let start = match after {
        None => 0,
        // By place in the order, so it still works if that copy has gone since.
        Some(last) => {
            let Some(when) = stamp_of(last) else {
                return (Vec::new(), false);
            };
            let last = (last.to_path_buf(), when);
            listed.partition_point(|copy| newest_first(copy, &last).is_le())
        }
    };
    let mut out: Vec<Version> = Vec::new();
    let mut read = 0;
    for (file, when) in listed.into_iter().skip(start) {
        if out.len() >= count || read >= bytes {
            // Only another copy that can be read counts.
            if is_text(&file) {
                return (out, true);
            }
            continue;
        }
        if let Ok(text) = fs::read_to_string(&file) {
            read += text.len();
            out.push(Version { file, when, text });
        }
    }
    (out, false)
}

/// Whether `read_to_string` would work on this file, without holding all of it.
fn is_text(file: &Path) -> bool {
    use std::io::Read;
    let Ok(mut file) = fs::File::open(file) else {
        return false;
    };
    let mut buffer = [0u8; 16 * 1024];
    let mut held = 0;
    loop {
        match file.read(&mut buffer[held..]) {
            Ok(0) => return held == 0,
            Ok(read) => {
                let full = held + read;
                let good = match std::str::from_utf8(&buffer[..full]) {
                    Ok(_) => full,
                    // Cut off part way through a character: the rest comes with the next read.
                    Err(e) if e.error_len().is_none() => e.valid_up_to(),
                    Err(_) => return false,
                };
                buffer.copy_within(good..full, 0);
                held = full - good;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
}

/// The first of these that can be read, reading no more than it must.
fn newest(kept: &[(PathBuf, DateTime<Local>)]) -> Option<Version> {
    kept.iter().find_map(|(file, when)| {
        let text = fs::read_to_string(file).ok()?;
        Some(Version {
            file: file.clone(),
            when: *when,
            text,
        })
    })
}

/// Every kept version's file and time, newest first, without reading them.
fn stamped(root: &Path, scene: &Path) -> Vec<(PathBuf, DateTime<Local>)> {
    let composed = dir_for(root, scene);
    let spelled = root
        .join(".grimoire")
        .join("history")
        .join(raw_rel(root, scene));
    let mut dirs = vec![composed.clone()];
    // The other spelling only counts when it's a different folder: on a Mac
    // (and in Box) both spellings open the same one, which would list every
    // version twice.
    if spelled != composed && !crate::names::same_file(&spelled, &composed) {
        dirs.push(spelled);
    }
    let mut out: Vec<(PathBuf, DateTime<Local>)> = dirs
        .iter()
        .filter_map(|d| fs::read_dir(d).ok())
        .flat_map(|rd| rd.flatten())
        .filter_map(|e| {
            let file = e.path();
            let when = stamp_of(&file)?;
            Some((file, when))
        })
        .collect();
    out.sort_by(newest_first);
    out
}

/// When a copy was kept, from its name.
fn stamp_of(file: &Path) -> Option<DateTime<Local>> {
    let stem = file.file_stem()?.to_string_lossy().to_string();
    // `2026-09-16_214107` or, for two in one second, `…_214107-2`.
    let stamp = stem.split('-').take(3).collect::<Vec<_>>().join("-");
    let naive = NaiveDateTime::parse_from_str(&stamp, STAMP).ok()?;
    // An hour that the clocks skip here can have gone by elsewhere.
    [naive, naive + chrono::Duration::hours(1)]
        .iter()
        .find_map(|t| Local.from_local_datetime(t).earliest())
}

/// The order copies are listed in.
fn newest_first(
    a: &(PathBuf, DateTime<Local>),
    b: &(PathBuf, DateTime<Local>),
) -> std::cmp::Ordering {
    let sequence = |file: &Path| {
        file.file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.split('-').nth(3))
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(1)
    };
    b.1.cmp(&a.1)
        .then_with(|| sequence(&b.0).cmp(&sequence(&a.0)))
        .then_with(|| b.0.cmp(&a.0))
}

/// Keep a copy of `text` unless the newest copy already says exactly that, or
/// (when `gap` is given) the newest copy is more recent than the gap.
/// Returns whether a copy was written.
pub fn snapshot(root: &Path, scene: &Path, text: &str, gap: Option<Duration>) -> Result<bool> {
    snapshot_at(root, scene, text, gap, Local::now())
}

fn snapshot_at(
    root: &Path,
    scene: &Path,
    text: &str,
    gap: Option<Duration>,
    now: DateTime<Local>,
) -> Result<bool> {
    snapshot_at_with_hook(root, scene, text, gap, now, &|_| {})
}

fn snapshot_at_with_hook(
    root: &Path,
    scene: &Path,
    text: &str,
    gap: Option<Duration>,
    now: DateTime<Local>,
    before_first_publish: &dyn Fn(&Path),
) -> Result<bool> {
    // Every keystroke-pause lands here: read only the newest copy, not the
    // whole history.
    let kept = stamped(root, scene);
    // The clock can have gone back since the newest one: a flight west, or a laptop that had the
    // wrong time. The last one up to now counts.
    let last = newest(&kept[kept.partition_point(|(_, when)| *when > now)..]);
    if last.is_none() && newest(&kept).is_some_and(|v| v.text == text) {
        return Ok(false);
    }
    if let Some(v) = &last {
        if v.text == text {
            return Ok(false);
        }
        if let Some(gap) = gap {
            let age = now
                .signed_duration_since(v.when)
                .to_std()
                .unwrap_or_default();
            if age < gap {
                return Ok(false);
            }
        }
    }
    project::own_dir(root, "history")?;
    let dir = dir_for(root, scene);
    fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let stamp = now.format(STAMP).to_string();
    publish_no_clobber(&dir, &stamp, text, scene, before_first_publish)?;
    Ok(true)
}

/// Write `text` to a synced hidden sibling in `dir`, then publish it at
/// `{stamp}.md` (or `{stamp}-2.md`, ...) without replacing any existing file.
/// Whoever can't read the scene can't read the copy.
fn publish_no_clobber(
    dir: &Path,
    stamp: &str,
    text: &str,
    scene: &Path,
    before_first_publish: &dyn Fn(&Path),
) -> Result<()> {
    let mut file = dir.join(format!("{stamp}.md"));
    let staged = crate::atomic::stage_like(&file, text.as_bytes(), scene)?;
    before_first_publish(&file);
    let mut n = 1u64;
    loop {
        match crate::atomic::publish_complete(&staged, &file) {
            Ok(()) => {
                crate::atomic::sync_parent(&file);
                return Ok(());
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                n += 1;
                file = dir.join(format!("{stamp}-{n}.md"));
            }
            // A drive that can do neither. The name is taken with an empty file
            // then, and only that one is replaced.
            Err(e) => {
                match fs::File::create_new(&file) {
                    Ok(reservation) => {
                        match crate::atomic::rename_reserved(&staged, &file, reservation) {
                            Ok(()) => {
                                crate::atomic::sync_parent(&file);
                                return Ok(());
                            }
                            Err(error) if crate::atomic::move_stopped(&error) => {
                                return Err(error.into());
                            }
                            Err(_) => {}
                        }
                    }
                    Err(taken) if taken.kind() == io::ErrorKind::AlreadyExists => {
                        n += 1;
                        file = dir.join(format!("{stamp}-{n}.md"));
                        continue;
                    }
                    Err(_) => {}
                }
                return Err(e).with_context(|| {
                    format!(
                        "WrOS couldn't publish the history version. The complete version is at {}.",
                        staged.display()
                    )
                });
            }
        }
    }
}

/// What is under way while scenes or folders move. If it stops halfway, the
/// next start goes on from here.
const MOVING: &str = ".moving";

#[derive(serde::Deserialize, serde::Serialize)]
enum Moving {
    /// The scenes have moved or not. From where, to where, and which file or
    /// folder each is.
    Scenes(Vec<(PathBuf, PathBuf, Option<crate::recovery::Which>)>),
    /// They have, and now it's their histories' turn. `true`: those have all
    /// left where they were, and there's room where they go.
    Histories(Vec<Carried>, bool),
    /// Scenes as above, while histories of an earlier move still wait for room.
    Both(
        Vec<Carried>,
        Vec<(PathBuf, PathBuf, Option<crate::recovery::Which>)>,
    ),
}

#[derive(Clone, serde::Deserialize, serde::Serialize)]
struct Carried {
    from: PathBuf,
    /// Where it waits, so that two can trade places.
    over: PathBuf,
    to: PathBuf,
    scene: bool,
    /// Left over from an earlier move. What is at `to` by now is its own.
    #[serde(default)]
    waited: bool,
}

fn is_scene(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "md")
}

/// A note `Ada.md` and a folder `Ada` beside it share `dir`. The dated copies
/// in it are the note's, and the folders in it are the folder's. This is what
/// one of the two has there, and whether that's all there is.
fn own(dir: &Path, scene: bool) -> io::Result<(Vec<PathBuf>, bool)> {
    use io::ErrorKind::{NotADirectory, NotFound};
    let all: Vec<_> = match fs::read_dir(dir) {
        Ok(all) => all
            .map(|e| e.map(|e| e.path()))
            .collect::<io::Result<_>>()?,
        Err(e) if matches!(e.kind(), NotFound | NotADirectory) => Vec::new(),
        Err(e) => return Err(e),
    };
    let (own, others): (Vec<_>, Vec<_>) = all.into_iter().partition(|p| p.is_dir() != scene);
    Ok((own, others.is_empty()))
}

/// Does one of the two have a history there? One that can't be read just now may
/// be one.
fn has(dir: &Path, scene: bool) -> bool {
    own(dir, scene).map_or(true, |(own, _)| !own.is_empty())
}

#[cfg(test)]
thread_local! {
    /// How many more steps of a move there's power for.
    static POWER: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// How many more notes about a move there's room for on the disk.
    static ROOM: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Has the power gone, in a test?
fn no_power() -> bool {
    #[cfg(test)]
    if let Some(left) = POWER.get() {
        POWER.set(Some(left.saturating_sub(1)));
        return left == 0;
    }
    false
}

/// Give what one of the two has in `from` the folder `to`. What can't go stays.
fn carry(from: &Path, to: &Path, scene: bool) {
    if from == to || no_power() {
        return;
    }
    let Ok((own, all)) = own(from, scene) else {
        return;
    };
    if own.is_empty() {
        return;
    }
    if let Some(parent) = to.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if all && !to.exists() && fs::rename(from, to).is_ok() {
        return;
    }
    let _ = fs::create_dir_all(to);
    for entry in own {
        let mut free = to.join(entry.file_name().unwrap_or_default());
        // What was kept there since, under the same name, stays beside it.
        if !scene && free.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            carry(&entry, &free, true);
            carry(&entry, &free, false);
            let _ = fs::remove_dir(&entry);
            continue;
        }
        // Another one can be from the same second.
        let stamp = entry.file_stem().unwrap_or_default().to_string_lossy();
        let stamp = stamp.split('-').take(3).collect::<Vec<_>>().join("-");
        let mut n = 2u64;
        while scene && free.symlink_metadata().is_ok() {
            free = to.join(format!("{stamp}-{n}.md"));
            n += 1;
        }
        let _ = fs::rename(&entry, free);
    }
    let _ = fs::remove_dir(from);
}

/// Move scenes or folders, with `files` doing the moving, and their histories.
/// [`crate::recovery::take_turn`] is the caller's.
pub(crate) fn while_moving<T>(
    renames: &[(PathBuf, PathBuf)],
    files: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let root = (renames.first()).and_then(|(from, _)| project::book_root(from.parent()?));
    let Some(root) = root.filter(|root| root.join(".grimoire/history").is_dir()) else {
        return files();
    };
    finish(&root);
    // A retry may still be unable to separate two histories. Do not
    // overwrite the only record of which temporary folder belongs to whom.
    if let Ok(bytes) = crate::atomic::read_ordinary(&root.join(".grimoire/history").join(MOVING))
        && matches!(
            serde_json::from_slice(&bytes),
            Ok(Moving::Histories(_, false))
        )
    {
        anyhow::bail!("Some history could not move. Check access to the project and try again.");
    }
    // What isn't there doesn't move, and has nothing to tell it by later.
    let moves: Vec<_> = (renames.iter())
        .map(|(from, to)| (from.clone(), to.clone(), crate::recovery::which(from)))
        .filter(|(from, _, is)| is.is_some() || from.symlink_metadata().is_ok())
        .collect();
    let follow = !carried(&root, renames).is_empty();
    // The note about histories that wait for room stays if this one can't be
    // written. Then the move is only less safe from a power cut.
    let waiting = still_waiting(&root);
    let noted = follow || !waiting.is_empty();
    if noted {
        let rel = |path: &Path| path.strip_prefix(&root).unwrap_or(path).to_path_buf();
        let moves = moves.iter().map(|(from, to, is)| (rel(from), rel(to), *is));
        if !waiting.is_empty() {
            note(&root, &Moving::Both(waiting, moves.collect()));
        } else if !note(&root, &Moving::Scenes(moves.collect())) {
            drop_note(&root);
        }
    }
    let done = files();
    if noted {
        // The next note says that the scenes have moved.
        flush(renames.iter().flat_map(|(from, to)| [from, to]));
    }
    if done.is_ok() {
        follow_all(&root, renames);
    } else {
        // Some can be where they were going all the same.
        follow_all(&root, &have_moved(moves));
    }
    done
}

/// Put the names of these on the disk.
fn flush<'a>(all: impl Iterator<Item = &'a PathBuf>) {
    let folders: std::collections::BTreeSet<_> = all.filter_map(|path| path.parent()).collect();
    for folder in folders {
        crate::atomic::sync_parent(&folder.join(MOVING));
    }
}

/// Put where histories are on the disk, with the folders they are in.
fn flush_histories(root: &Path, carried: &[Carried]) {
    let history = root.join(".grimoire/history");
    let all: Vec<_> = (carried.iter())
        .flat_map(|one| [&one.from, &one.over, &one.to])
        .flat_map(|path| {
            let inside = path.strip_prefix(".grimoire/history").unwrap_or(path);
            inside.ancestors().map(|dir| history.join(dir).join(MOVING))
        })
        .collect();
    flush(all.iter());
}

fn have_moved(
    moves: Vec<(PathBuf, PathBuf, Option<crate::recovery::Which>)>,
) -> Vec<(PathBuf, PathBuf)> {
    let still = |at: &Path, is: Option<crate::recovery::Which>| {
        let now = crate::recovery::which(at);
        now.is_some_and(|now| is.is_some_and(|is| crate::recovery::same_which(now, is)))
    };
    // A file that was made anew on the way has another number. Its old name is
    // free then, and no other of these is still where it goes.
    let gone = |from: &Path| {
        let there = from.symlink_metadata();
        there.is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    };
    let taken = |to: &Path| moves.iter().any(|(at, _, is)| at == to && still(at, *is));
    let moved = |from: &Path, to: &Path, is: Option<crate::recovery::Which>| {
        from != to
            && crate::recovery::which(to).is_some()
            && (still(to, is) || gone(from) && !taken(to))
    };
    (moves.iter())
        .filter(|(from, to, is)| moved(from, to, *is))
        .map(|(from, to, _)| (from.clone(), to.clone()))
        .collect()
}

/// Without this note the move is only less safe from a power cut. False when it
/// couldn't be written. An older one is still there then, and after a power cut
/// it could give a scene the history of another.
fn note(root: &Path, moving: &Moving) -> bool {
    if no_power() {
        return true;
    }
    let log = root.join(".grimoire/history").join(MOVING);
    #[cfg(test)]
    if let Some(left) = ROOM.get() {
        ROOM.set(Some(left.saturating_sub(1)));
        if left == 0 {
            return false;
        }
    }
    serde_json::to_vec(moving).is_ok_and(|bytes| crate::atomic::write(&log, &bytes).is_ok())
}

fn drop_note(root: &Path) {
    if !no_power() {
        let log = root.join(".grimoire/history").join(MOVING);
        let _ = fs::remove_file(&log);
        crate::atomic::sync_parent(&log);
    }
}

/// Histories that found no room where they go, the last time.
fn still_waiting(root: &Path) -> Vec<Carried> {
    let log = root.join(".grimoire/history").join(MOVING);
    let bytes = crate::atomic::read_ordinary(&log).unwrap_or_default();
    let (Ok(Moving::Histories(mut all, true)) | Ok(Moving::Both(mut all, _))) =
        serde_json::from_slice(&bytes)
    else {
        return Vec::new();
    };
    all.retain(|one| waits(root, one));
    all
}

/// Is some of it not where it goes yet?
fn waits(root: &Path, one: &Carried) -> bool {
    has(&root.join(&one.over), one.scene)
        || one.from != one.over && has(&root.join(&one.from), one.scene)
}

/// If the power went while scenes were moving, their histories follow now.
pub(crate) fn finish_moves(root: &Path) {
    let log = root.join(".grimoire/history").join(MOVING);
    if log.symlink_metadata().is_ok()
        && let Ok(_turn) = crate::recovery::take_turn(root)
    {
        finish(root);
    }
}

fn finish(root: &Path) {
    let log = root.join(".grimoire/history").join(MOVING);
    let Ok(bytes) = crate::atomic::read_ordinary(&log) else {
        return;
    };
    match serde_json::from_slice(&bytes) {
        Ok(Moving::Scenes(moves) | Moving::Both(_, moves)) => {
            let moves = (moves.into_iter())
                .map(|(from, to, is)| (root.join(from), root.join(to), is))
                .collect();
            follow_all(root, &have_moved(moves));
        }
        Ok(Moving::Histories(carried, waiting)) => carry_all(root, carried, waiting),
        Err(_) => {
            let _ = fs::remove_file(log);
        }
    }
}

/// Scenes or folders moved or were renamed: their history goes with them.
/// Several at once (a swap) go through temporary names, so two histories
/// trading places can't land on each other.
pub(crate) fn follow_all(root: &Path, renames: &[(PathBuf, PathBuf)]) {
    let mut all = carried(root, renames);
    // One that still waits goes where its scene is now.
    let mut waiting = still_waiting(root);
    if !waiting.is_empty() {
        let rel = |path: &Path| {
            let dir = dir_for(root, path);
            dir.strip_prefix(root).unwrap_or(&dir).to_path_buf()
        };
        let mut moves: Vec<_> = (renames.iter())
            .map(|(from, to)| (rel(from), rel(to), is_scene(from)))
            .collect();
        moves.sort_by_key(|(from, ..)| std::cmp::Reverse(from.components().count()));
        for one in &mut waiting {
            one.waited = true;
            if !has(&root.join(&one.from), one.scene) {
                one.from = one.over.clone();
            }
            one.to = (moves.iter())
                .find_map(|(from, to, scene)| {
                    let inside = one.to.strip_prefix(from).ok()?;
                    if inside.as_os_str().is_empty() {
                        return (*scene == one.scene).then(|| to.clone());
                    }
                    (!scene).then(|| to.join(inside))
                })
                .unwrap_or(std::mem::take(&mut one.to));
        }
        all.append(&mut waiting);
    }
    carry_all(root, all, false);
}

fn carried(root: &Path, renames: &[(PathBuf, PathBuf)]) -> Vec<Carried> {
    let history = root.join(".grimoire/history");
    let mut renames: Vec<_> = renames.iter().filter(|(from, to)| from != to).collect();
    // A scene before the folder it is in, or it would leave with the folder.
    renames.sort_by_key(|(from, _)| std::cmp::Reverse(from.components().count()));
    let mut out = Vec::new();
    for (from, to) in renames {
        let scene = is_scene(from);
        let has = |dir: &PathBuf| has(dir, scene);
        // Kept under the composed spelling, and also under the one on disk if an
        // older Grimoire wrote some before names were normalised.
        let (composed, spelled) = (dir_for(root, from), history.join(raw_rel(root, from)));
        let one = spelled == composed || crate::names::same_file(&spelled, &composed);
        let mut old = vec![composed.clone()];
        old.extend((!one).then_some(spelled));
        old.retain(has);
        let new = dir_for(root, to);
        if old.is_empty() {
            if !has(&new) {
                continue;
            }
            old.push(composed);
        }
        let rel = |path: &Path| path.strip_prefix(root).unwrap_or(path).to_path_buf();
        for old in old {
            // A crash can have left one there. It's another scene's.
            let i = out.len();
            let free = |n: &u32| !history.join(format!(".moving-{i}-{n}")).exists();
            let n = (1..).find(free).unwrap_or_default();
            out.push(Carried {
                from: rel(&old),
                over: rel(&history.join(format!(".moving-{i}-{n}"))),
                to: rel(&new),
                scene,
                waited: false,
            });
        }
    }
    out
}

fn carry_all(root: &Path, carried: Vec<Carried>, waiting: bool) {
    let at = |path: &Path| root.join(path);
    // Without a note they go back, each unless another is there by now.
    let go_back = || {
        for one in &carried {
            if has(&at(&one.over), one.scene) && !has(&at(&one.from), one.scene) {
                carry(&at(&one.over), &at(&one.from), one.scene);
            }
        }
    };
    let mut left = carried.clone();
    if !waiting && !carried.is_empty() {
        let waited = !still_waiting(root).is_empty();
        let noted = note(root, &Moving::Histories(carried.clone(), false));
        if !noted && waited {
            drop_note(root);
        }
        for one in &carried {
            carry(&at(&one.from), &at(&one.over), one.scene);
        }
        // The one about the scenes is right until here.
        if !noted && !waited {
            drop_note(root);
        }
        // Isolation must never take a swap partner's uncollected history.
        // Leave the staging note in place until all such sources are clear.
        for one in &mut left {
            if !has(&at(&one.from), one.scene) {
                one.from = one.over.clone();
            } else if one.from != one.over
                && carried
                    .iter()
                    .any(|other| other.to == one.from && other.scene == one.scene)
            {
                if !noted {
                    go_back();
                }
                flush_histories(root, &carried);
                return;
            }
        }
        // History already waiting at the new path belongs to something that
        // was there once and isn't now: set it aside, so this scene's own
        // history isn't stranded under a temporary name or mixed with it.
        for one in carried.iter().filter(|one| !one.waited) {
            set_aside_dir(&at(&one.to), one.scene);
            // A scene can take free version names. A folder cannot merge
            // occupied child directories. Retry isolation before publishing.
            if !one.scene && has(&at(&one.to), false) {
                if !noted {
                    go_back();
                }
                flush_histories(root, &carried);
                return;
            }
        }
        flush_histories(root, &carried);
        if !note(root, &Moving::Histories(left.clone(), true)) {
            drop_note(root);
        }
    }
    for one in &left {
        carry(&at(&one.from), &at(&one.over), one.scene);
        carry(&at(&one.over), &at(&one.to), one.scene);
    }
    flush_histories(root, &carried);
    // No room where one goes, say on a full disk. The note brings it there
    // later.
    let log = root.join(".grimoire/history").join(MOVING);
    if left.iter().any(|one| waits(root, one)) && log.symlink_metadata().is_ok() {
        return;
    }
    go_back();
    drop_note(root);
}

/// A new scene is starting at `scene`: any history left there by one that
/// used the same path before is set aside (kept, never deleted), so the new
/// scene's list starts empty.
/// The same goes for words kept for the older one. An error means those are still there, and
/// a new scene would be offered them.
pub fn set_aside(root: &Path, scene: &Path) -> Result<()> {
    crate::recovery::release(root, scene)?;
    set_aside_dir(&dir_for(root, scene), is_scene(scene));
    Ok(())
}

fn set_aside_dir(dir: &Path, scene: bool) {
    if !has(dir, scene) || no_power() {
        return;
    }
    let name = dir
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let name = crate::names::cut(&name, 200);
    let mut n = 1;
    let mut to = dir.with_file_name(format!("{name}.orphaned-{n}"));
    while to.exists() {
        n += 1;
        to = dir.with_file_name(format!("{name}.orphaned-{n}"));
    }
    carry(dir, &to, scene);
}

/// One run of a word diff, for drawing.
#[derive(Debug, Clone, PartialEq)]
pub enum Piece {
    Same(String),
    /// In the old version, gone now.
    Removed(String),
    /// New since the old version.
    Added(String),
}

/// What changed between an old version and the current text, word by word.
pub fn diff(old: &str, new: &str) -> Vec<Piece> {
    use similar::{Algorithm, ChangeTag, TextDiff};
    let d = TextDiff::configure()
        .algorithm(Algorithm::Patience)
        .timeout(Duration::from_millis(250))
        .diff_words(old, new);
    let mut out: Vec<Piece> = Vec::new();
    for c in d.iter_all_changes() {
        let v = c.value().to_string();
        let piece = match c.tag() {
            ChangeTag::Equal => Piece::Same(v),
            ChangeTag::Delete => Piece::Removed(v),
            ChangeTag::Insert => Piece::Added(v),
        };
        // Merge neighbours of the same kind so runs draw as runs.
        match (out.last_mut(), &piece) {
            (Some(Piece::Same(a)), Piece::Same(b))
            | (Some(Piece::Removed(a)), Piece::Removed(b))
            | (Some(Piece::Added(a)), Piece::Added(b)) => a.push_str(b),
            _ => out.push(piece),
        }
    }
    out
}

/// A transient change between one reviewed saved draft and the current body.
/// Byte positions are never persisted or used against an unverified revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Passage {
    pub current_range: std::ops::Range<usize>,
    pub saved: String,
    pub current: String,
}

/// Group neighbouring word-diff changes, retaining unchanged writing between
/// groups. Uses the existing history diff; this is not a new comparison engine.
pub fn passages(pieces: &[Piece], current: &str) -> Result<Vec<Passage>> {
    use anyhow::ensure;
    ensure!(
        current.len() <= 2 * 1024 * 1024 && pieces.len() <= 16384,
        "passage review exceeds 2 MiB or 16384 diff runs; no partial review"
    );
    let mut passages = Vec::new();
    let mut pending: Option<Passage> = None;
    let mut cursor = 0usize;
    let mut saved_bytes = 0usize;
    let finish = |pending: &mut Option<Passage>, passages: &mut Vec<Passage>| -> Result<()> {
        if let Some(passage) = pending.take() {
            ensure!(
                passages.len() < 4096,
                "passage review exceeds 4096 changes; no partial review"
            );
            passages.push(passage);
        }
        Ok(())
    };
    for piece in pieces {
        let (text, consumes_current, consumes_saved) = match piece {
            Piece::Same(s) => (s, true, true),
            Piece::Added(s) => (s, true, false),
            Piece::Removed(s) => (s, false, true),
        };
        if consumes_saved {
            saved_bytes = saved_bytes.saturating_add(text.len());
            ensure!(
                saved_bytes <= 2 * 1024 * 1024,
                "saved draft exceeds 2 MiB passage review bound"
            );
        }
        let end = if consumes_current {
            cursor.saturating_add(text.len())
        } else {
            cursor
        };
        if consumes_current {
            ensure!(
                current.get(cursor..end) == Some(text.as_str()),
                "diff no longer matches current source; reopen the comparison"
            );
        }
        match piece {
            Piece::Same(_) => finish(&mut pending, &mut passages)?,
            Piece::Added(_) | Piece::Removed(_) => {
                let passage = pending.get_or_insert_with(|| Passage {
                    current_range: cursor..cursor,
                    saved: String::new(),
                    current: String::new(),
                });
                if consumes_current {
                    passage.current.push_str(text);
                }
                if consumes_saved {
                    passage.saved.push_str(text);
                }
                passage.current_range.end = end;
            }
        }
        cursor = end;
    }
    ensure!(
        cursor == current.len(),
        "diff no longer covers current source; reopen the comparison"
    );
    finish(&mut pending, &mut passages)?;
    Ok(passages)
}

/// Restore exactly one reviewed change after validating the whole current body.
pub fn restore_passage(pieces: &[Piece], current: &str, selected: usize) -> Result<String> {
    let passages = passages(pieces, current)?;
    let passage = passages
        .get(selected)
        .ok_or_else(|| anyhow::anyhow!("select a changed passage first"))?;
    let mut restored = current.to_owned();
    restored.replace_range(passage.current_range.clone(), &passage.saved);
    Ok(restored)
}

#[cfg(test)]
mod passage_tests {
    use super::*;
    #[test]
    fn selective_restore_changes_only_one_group_and_preserves_unicode_and_private_text() {
        let current = "λ green retained middle words gold end. %% private %%\n";
        let saved = "λ red retained middle words blue end. %% private %%\n";
        let pieces = diff(saved, current);
        let changes = passages(&pieces, current).unwrap();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].current, "green");
        assert_eq!(changes[1].saved, "blue");
        assert_eq!(
            restore_passage(&pieces, current, 0).unwrap(),
            "λ red retained middle words gold end. %% private %%\n"
        );
        assert_eq!(
            restore_passage(&pieces, current, 1).unwrap(),
            "λ green retained middle words blue end. %% private %%\n"
        );
        assert!(restore_passage(&pieces, current, 2).is_err());
        assert!(restore_passage(&pieces, &current.replace("private", "changed"), 0).is_err());
        assert!(restore_passage(&pieces, &(current.to_owned() + "extra"), 0).is_err());
    }
    #[test]
    fn selective_restore_handles_empty_inserted_deleted_and_eof_changes() {
        for (saved, current) in [
            ("Saved λ", ""),
            ("", "Added λ"),
            ("λ end", "λ"),
            ("λ", "λ end"),
            ("α old ω", "α new ω"),
        ] {
            let pieces = diff(saved, current);
            assert_eq!(passages(&pieces, current).unwrap().len(), 1);
            assert_eq!(restore_passage(&pieces, current, 0).unwrap(), saved);
        }
        assert!(
            passages(&diff("same λ", "same λ"), "same λ")
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    fn selective_restore_refuses_oversized_partial_or_malformed_reviews() {
        assert!(
            passages(
                &[Piece::Added("x".repeat(2 * 1024 * 1024 + 1))],
                &"x".repeat(2 * 1024 * 1024 + 1)
            )
            .is_err()
        );
        assert!(passages(&[Piece::Removed("x".repeat(2 * 1024 * 1024 + 1))], "").is_err());
        assert!(passages(&vec![Piece::Same("".into()); 16385], "").is_err());
        assert!(passages(&[Piece::Same("a".into())], "λ").is_err());
        let mut pieces = Vec::new();
        for _ in 0..4097 {
            pieces.extend([
                Piece::Same("x".into()),
                Piece::Removed("a".into()),
                Piece::Added("b".into()),
            ]);
        }
        assert!(
            passages(&pieces, &"xb".repeat(4097))
                .unwrap_err()
                .to_string()
                .contains("4096")
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(target_os = "linux")]
    fn r7_interrupted_publication_leaves_no_truncated_history_version() {
        use crate::atomic::drive::{Cant, FILL_AT, that_cant};
        let d = root("short-history");
        let scene = d.join("manuscript/01-Lamp.md");
        fs::write(&scene, "A whole revision.").unwrap();
        let when = Local::now();
        let _cant = that_cant(Cant {
            claim: true,
            link: true,
            ..Default::default()
        });
        let said = snapshot_at_with_hook(&d, &scene, "A whole revision.", None, when, &|path| {
            FILL_AT.set(Some(path.to_owned()));
        });
        FILL_AT.take();
        let kept = versions(&d, &scene);
        assert!(kept.iter().all(|v| v.text == "A whole revision."));
        let whole = fs::read_dir(dir_for(&d, &scene))
            .unwrap()
            .map(|file| file.unwrap().path())
            .find(|path| fs::read_to_string(path).ok().as_deref() == Some("A whole revision."))
            .unwrap();
        // It's in the history, or the message says where it is.
        match said {
            Ok(_) => assert_eq!(kept.len(), 1),
            Err(e) => assert!(format!("{e:#}").contains(&whole.display().to_string())),
        }
    }

    #[test]
    fn review_simultaneous_history_entries_survive() {
        let d = root("race");
        let scene = d.join("chapter.md");
        let other = |path: &Path| fs::write(path, "other revision").unwrap();
        snapshot_at_with_hook(&d, &scene, "this revision", None, Local::now(), &other).unwrap();
        let all = versions(&d, &scene);
        assert!(all.iter().any(|v| v.text == "other revision"));
        assert!(all.iter().any(|v| v.text == "this revision"));
        fs::remove_dir_all(d).unwrap();
    }

    use super::*;
    use crate::atomic::drive::{Scratch, scratch};
    use chrono::Duration as Span;

    fn root(tag: &str) -> Scratch {
        let d = scratch(tag);
        fs::create_dir_all(d.join("manuscript")).unwrap();
        d
    }

    /// A scene that only its writer may read stays that way in every copy.
    #[cfg(unix)]
    #[test]
    fn a_version_of_a_private_scene_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let d = root("private");
        for want in [0o600, 0o640, 0o644] {
            let scene = d.join(format!("scene-{want:o}.md"));
            fs::write(&scene, "words").unwrap();
            fs::set_permissions(&scene, fs::Permissions::from_mode(want)).unwrap();
            assert!(snapshot(&d, &scene, "words", None).unwrap());
            let kept = newest(&stamped(&d, &scene)).unwrap().file;
            let mode = fs::metadata(kept).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, want, "as open as the scene");
        }
    }

    #[test]
    fn copies_are_spaced_out_and_never_repeat_themselves() {
        let d = root("gap");
        let scene = d.join("manuscript/01-Act-One/01-Gravel.md");
        let t0 = Local.with_ymd_and_hms(2026, 9, 16, 21, 0, 0).unwrap();
        assert!(
            snapshot_at(&d, &scene, "one", Some(GAP), t0).unwrap(),
            "the first copy is always kept"
        );
        assert!(
            !snapshot_at(&d, &scene, "one two", Some(GAP), t0 + Span::seconds(30)).unwrap(),
            "too soon"
        );
        assert!(
            snapshot_at(&d, &scene, "one two", Some(GAP), t0 + Span::minutes(6)).unwrap(),
            "after the gap"
        );
        assert!(
            !snapshot_at(&d, &scene, "one two", None, t0 + Span::minutes(7)).unwrap(),
            "identical text is never kept twice"
        );
        assert!(
            snapshot_at(&d, &scene, "one two three", None, t0 + Span::minutes(7)).unwrap(),
            "no gap: kept straight away"
        );

        let v = versions(&d, &scene);
        assert_eq!(
            v.iter().map(|v| v.text.as_str()).collect::<Vec<_>>(),
            ["one two three", "one two", "one"],
            "newest first"
        );
        assert!(
            v[0].file
                .starts_with(d.join(".grimoire/history/manuscript/01-Act-One/01-Gravel"))
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn rc36_risk_c_003() {
        let d = root("risk-c-003");
        let scene = d.join("manuscript/01-Gravel.md");
        let future = Local.with_ymd_and_hms(2027, 9, 16, 21, 0, 0).unwrap();
        let now = Local.with_ymd_and_hms(2026, 9, 16, 21, 0, 0).unwrap();

        assert!(
            snapshot_at(&d, &scene, "future draft", Some(GAP), future).unwrap(),
            "future snapshot is recorded"
        );
        assert!(
            snapshot_at(&d, &scene, "first after rollback", Some(GAP), now).unwrap(),
            "first changed save after clock rollback must be kept"
        );
        assert!(
            !snapshot_at(
                &d,
                &scene,
                "too soon after rollback",
                Some(GAP),
                now + Span::seconds(30)
            )
            .unwrap(),
            "save 30 seconds later must be suppressed"
        );
        assert!(
            snapshot_at(
                &d,
                &scene,
                "after six minutes",
                Some(GAP),
                now + Span::minutes(6)
            )
            .unwrap(),
            "save 6 minutes later must be kept"
        );

        let v = versions(&d, &scene);
        assert_eq!(
            v.iter().map(|v| v.text.as_str()).collect::<Vec<_>>(),
            ["future draft", "after six minutes", "first after rollback"],
            "future version is retained for browsing in newest-first order"
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn double_digit_snapshots_in_one_second_are_newest_first() {
        let root = root("many-snapshots");
        let scene = root.join("manuscript/scene.md");
        let now = Local::now();
        for n in 1..=12 {
            assert!(snapshot_at(&root, &scene, &format!("Draft {n}"), None, now).unwrap());
        }
        let kept = versions(&root, &scene);
        assert_eq!(kept.len(), 12);
        assert_eq!(kept[0].text, "Draft 12");
        assert_eq!(kept[11].text, "Draft 1");
        assert!(!snapshot_at(&root, &scene, "Draft 12", None, now).unwrap());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn text_is_told_from_other_files_without_reading_it_whole() {
        let d = root("history-is-text");
        fs::create_dir_all(&d).unwrap();
        let file = d.join("copy.md");
        let accents = "é".repeat(20_000);
        for (bytes, text) in [
            (Vec::new(), true),
            (accents.clone().into_bytes(), true),
            (format!("x{accents}").into_bytes(), true),
            ([accents.as_bytes(), &[0xc3]].concat(), false),
            (vec![0xff, 0xfe], false),
        ] {
            fs::write(&file, &bytes).unwrap();
            assert_eq!(is_text(&file), text);
            assert_eq!(fs::read_to_string(&file).is_ok(), text);
        }
        assert!(!is_text(&d));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn long_histories_are_read_a_page_at_a_time() {
        let d = root("risk-c-002");
        let scene = d.join("manuscript/01-Gravel.md");
        let t = Local.with_ymd_and_hms(2026, 9, 16, 21, 0, 0).unwrap();
        for n in 0..7 {
            let when = t + Span::minutes(n);
            snapshot_at(&d, &scene, &format!("draft {n}"), None, when).unwrap();
        }
        // One copy in the middle can't be read. It is passed over and nothing is lost after it.
        let blocked =
            dir_for(&d, &scene).join(format!("{}.md", (t + Span::minutes(3)).format(STAMP)));
        fs::remove_file(&blocked).unwrap();
        fs::create_dir_all(&blocked).unwrap();

        let mut seen = Vec::new();
        let mut after = None;
        loop {
            let (kept, more) = page_within(&d, &scene, after.as_deref(), 2, usize::MAX);
            assert!(kept.len() <= 2);
            after = kept.last().map(|v| v.file.clone());
            seen.extend(kept);
            if !more {
                break;
            }
        }
        assert_eq!(seen, versions(&d, &scene));
        assert_eq!(seen[0].text, "draft 6");
        assert_eq!(seen[5].text, "draft 0");

        // Big scenes end a page early instead of filling memory.
        let (kept, more) = page_within(&d, &scene, None, 100, 8);
        assert_eq!((kept.len(), more), (2, true));
        // Something unreadable after the last copy isn't another page.
        let (kept, more) = page_within(&d, &scene, Some(&seen[2].file), 3, usize::MAX);
        assert_eq!((kept.len(), more), (3, false));
        fs::create_dir_all(dir_for(&d, &scene).join("2020-01-01_000000.md")).unwrap();
        fs::write(
            dir_for(&d, &scene).join("2020-01-01_000001.md"),
            [0xff, 0xfe],
        )
        .unwrap();
        let (kept, more) = page_within(&d, &scene, Some(&seen[2].file), 3, usize::MAX);
        assert_eq!((kept.len(), more), (3, false));

        // The copy a page ended on can go before the next one is read.
        let gone = seen[1].file.clone();
        fs::remove_file(&gone).unwrap();
        let (kept, more) = page_within(&d, &scene, Some(&gone), 2, usize::MAX);
        assert_eq!((&kept[..], more), (&seen[2..4], true));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_newest_readable_copy_decides_without_reading_the_rest() {
        let d = root("rv-newest");
        let scene = d.join("manuscript/01-Gravel.md");
        let t = Local.with_ymd_and_hms(2026, 9, 16, 21, 0, 0).unwrap();
        snapshot_at(&d, &scene, "old", None, t).unwrap();
        snapshot_at(&d, &scene, "kept", None, t + Span::minutes(1)).unwrap();
        // The newest is something that can't be read: the one under it counts.
        let dir = dir_for(&d, &scene);
        fs::create_dir_all(dir.join(format!("{}.md", (t + Span::minutes(2)).format(STAMP))))
            .unwrap();
        let n = newest(&stamped(&d, &scene)).expect("one is readable");
        assert_eq!(n.text, "kept");
        assert!(!snapshot_at(&d, &scene, "kept", None, t + Span::minutes(3)).unwrap());
        assert_eq!(stamped(&d, &scene).len(), 3, "listed without reading");
        assert_eq!(versions(&d, &scene).len(), 2);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn simultaneous_snapshots_survive() {
        use std::collections::BTreeSet;
        use std::sync::Barrier;

        let d = root("maj-c-026");
        let scene = d.join("manuscript/01-Gravel.md");
        let t = Local.with_ymd_and_hms(2026, 9, 16, 21, 0, 0).unwrap();

        // 1. Two forced writes racing on the bare timestamp candidate.
        let barrier = Barrier::new(2);
        let (r1, r2) = std::thread::scope(|s| {
            let h1 = s.spawn(|| {
                snapshot_at_with_hook(&d, &scene, "draft alpha", None, t, &|_| {
                    barrier.wait();
                })
            });
            let h2 = s.spawn(|| {
                snapshot_at_with_hook(&d, &scene, "draft beta", None, t, &|_| {
                    barrier.wait();
                })
            });
            (h1.join().unwrap(), h2.join().unwrap())
        });
        assert!(r1.unwrap());
        assert!(r2.unwrap());

        let kept: BTreeSet<String> = versions(&d, &scene).into_iter().map(|v| v.text).collect();
        assert_eq!(
            kept,
            BTreeSet::from(["draft alpha".to_string(), "draft beta".to_string()]),
            "both simultaneous forced snapshots must survive"
        );
        let dir = dir_for(&d, &scene);
        let entries: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(entries.len(), 2, "no leaked staging files: {entries:?}");

        // 2. Repeat when the bare timestamp and -2 suffix already exist.
        let barrier2 = Barrier::new(2);
        let (r3, r4) = std::thread::scope(|s| {
            let h1 = s.spawn(|| {
                snapshot_at_with_hook(&d, &scene, "draft gamma", None, t, &|_| {
                    barrier2.wait();
                })
            });
            let h2 = s.spawn(|| {
                snapshot_at_with_hook(&d, &scene, "draft delta", None, t, &|_| {
                    barrier2.wait();
                })
            });
            (h1.join().unwrap(), h2.join().unwrap())
        });
        assert!(r3.unwrap());
        assert!(r4.unwrap());

        let kept2: BTreeSet<String> = versions(&d, &scene).into_iter().map(|v| v.text).collect();
        assert_eq!(
            kept2,
            BTreeSet::from([
                "draft alpha".to_string(),
                "draft beta".to_string(),
                "draft gamma".to_string(),
                "draft delta".to_string(),
            ]),
            "both simultaneous snapshots with existing suffixes must survive"
        );
        let entries2: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(entries2.len(), 4, "no leaked staging files: {entries2:?}");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn two_copies_in_the_same_second_both_survive() {
        let d = root("same-second");
        let scene = d.join("manuscript/01-Gravel.md");
        let t = Local.with_ymd_and_hms(2026, 9, 16, 21, 0, 0).unwrap();
        snapshot_at(&d, &scene, "a", None, t).unwrap();
        snapshot_at(&d, &scene, "b", None, t).unwrap();
        assert_eq!(versions(&d, &scene).len(), 2);
        fs::remove_dir_all(&d).unwrap();
    }

    /// As many keep it in Obsidian: `Ada.md` is the note about Ada, and the
    /// folder `Ada` beside it holds what belongs to her.
    #[test]
    fn a_note_and_the_folder_of_the_same_name_each_keep_their_own_history() {
        let r = root("folder-note");
        let people = r.join("characters");
        let (ada, letter) = (people.join("Ada.md"), people.join("Ada/Letter.md"));
        let wren = people.join("Wren.md");
        snapshot(&r, &ada, "Ada keeps the lamp.\n", None).unwrap();
        snapshot(&r, &letter, "Dear Ada, first draft.\n", None).unwrap();
        // The note gets another name, as the app does it. The letter stays.
        follow_all(&r, &[(ada, wren.clone())]);
        assert_eq!(versions(&r, &wren).len(), 1);
        assert_eq!(
            versions(&r, &letter).len(),
            1,
            "the letter's earlier versions went away with the note"
        );
    }

    /// The power goes after each step of a move in turn. Whatever the scenes
    /// have for names then, each has its own history the next time.
    #[test]
    fn every_scene_has_its_own_history_wherever_a_move_stops() {
        for steps in 1.. {
            let d = root("stops");
            let at = |name: &str| d.join("characters").join(name);
            let all = ["Ada.md", "Ada/Letter.md", "Bo.md", "Cy.md"];
            fs::create_dir_all(at("Ada")).unwrap();
            for name in all {
                fs::write(at(name), name).unwrap();
                snapshot(&d, &at(name), &format!("{name} once"), None).unwrap();
            }
            // One that was deleted outside WrOS.
            snapshot(&d, &at("Dee.md"), "Dee once", None).unwrap();
            let renames = [
                (at("Ada.md"), at("Bo.md")),
                (at("Bo.md"), at("Ada.md")),
                (at("Cy.md"), at("Dee.md")),
                (at("Ada"), at("Di")),
            ];
            POWER.set(Some(steps));
            project::apply_moves(&d, &renames, false).unwrap();
            let over = POWER.take() != Some(0);
            project::restore_stranded(&d);
            for name in ["Ada.md", "Bo.md", "Dee.md", "Di/Letter.md"] {
                let scene = fs::read_to_string(at(name)).unwrap();
                let kept = versions(&d, &at(name));
                let kept: Vec<_> = kept.iter().map(|v| &*v.text).collect();
                assert_eq!(kept, [format!("{scene} once")], "{name}, {steps} steps");
            }
            assert!(!d.join(".grimoire/history").join(MOVING).exists());
            if over {
                assert!(steps > 10, "only {steps} steps");
                break;
            }
        }
    }

    /// The names of what each scene has of its history.
    fn told(d: &Path, scene: &Path) -> Vec<String> {
        versions(d, scene).into_iter().map(|v| v.text).collect()
    }

    /// The disk fills up in the middle of a move, so the next note about it can't
    /// be written, and then the power goes. A scene can miss its history then. The
    /// note from before never gives it another's.
    #[test]
    fn no_scene_gets_the_history_of_another_when_a_note_cant_be_written() {
        for (room, steps) in (1..4).flat_map(|room| (1..14).map(move |steps| (room, steps))) {
            let d = root("no-room");
            let at = |name: &str| d.join("characters").join(name);
            fs::create_dir_all(at("")).unwrap();
            for name in ["Ada.md", "Bo.md"] {
                fs::write(at(name), name).unwrap();
                snapshot(&d, &at(name), name, None).unwrap();
            }
            let swap = [(at("Ada.md"), at("Bo.md")), (at("Bo.md"), at("Ada.md"))];
            ROOM.set(Some(room));
            POWER.set(Some(steps));
            project::apply_moves(&d, &swap, false).unwrap();
            let over = POWER.take() != Some(0);
            ROOM.set(None);
            project::restore_stranded(&d);
            for name in ["Ada.md", "Bo.md"] {
                let (scene, kept) = (fs::read_to_string(at(name)).unwrap(), told(&d, &at(name)));
                let lost = kept.is_empty() && !over;
                assert!(
                    lost || kept == [scene],
                    "{name}, {room} notes, {steps} steps: {kept:?}"
                );
            }
        }
    }

    /// The disk can have another number after a restart.
    #[cfg(unix)]
    #[test]
    fn histories_follow_after_a_restart_when_the_disk_has_another_number() {
        let d = root("other-number");
        let at = |name: &str| d.join("characters").join(name);
        fs::create_dir_all(at("")).unwrap();
        let mut moves = Vec::new();
        for (name, to) in [("Ada.md", "Bo.md"), ("Bo.md", "Ada.md")] {
            fs::write(at(name), name).unwrap();
            snapshot(&d, &at(name), name, None).unwrap();
            let (disk, own) = crate::recovery::which(&at(name)).unwrap();
            let rel = |name: &str| Path::new("characters").join(name);
            moves.push((rel(name), rel(to), Some((disk + 1, own))));
        }
        // They have traded places, and the power went before their histories did.
        note(&d, &Moving::Scenes(moves));
        fs::rename(at("Ada.md"), at("over")).unwrap();
        fs::rename(at("Bo.md"), at("Ada.md")).unwrap();
        fs::rename(at("over"), at("Bo.md")).unwrap();
        project::restore_stranded(&d);
        assert_eq!(told(&d, &at("Ada.md")), ["Bo.md"]);
        assert_eq!(told(&d, &at("Bo.md")), ["Ada.md"]);
    }

    /// One of two that trade places went away right before, so neither moved.
    #[test]
    fn a_swap_with_a_scene_that_just_went_leaves_the_other_its_history() {
        let d = root("just-went");
        let at = |name: &str| d.join("characters").join(name);
        fs::create_dir_all(at("")).unwrap();
        for name in ["Ada.md", "Bo.md"] {
            fs::write(at(name), name).unwrap();
            snapshot(&d, &at(name), name, None).unwrap();
        }
        fs::remove_file(at("Ada.md")).unwrap();
        let swap = [(at("Ada.md"), at("Bo.md")), (at("Bo.md"), at("Ada.md"))];
        while_moving::<()>(&swap, || anyhow::bail!("it's gone")).unwrap_err();
        assert_eq!(told(&d, &at("Bo.md")), ["Bo.md"]);
        assert_eq!(told(&d, &at("Ada.md")), ["Ada.md"]);
        // And where the power went before anything moved.
        POWER.set(Some(1));
        while_moving(&swap, || Ok(())).unwrap();
        POWER.set(None);
        project::restore_stranded(&d);
        assert_eq!(told(&d, &at("Bo.md")), ["Bo.md"]);
    }

    /// The one that went took its number with it. What still has its own is
    /// the other scene, where it always was.
    #[test]
    fn a_swap_whose_scene_goes_in_the_middle_leaves_the_other_its_history() {
        let d = root("swap-gone-later");
        let (a, b) = (d.join("manuscript/A.md"), d.join("manuscript/B.md"));
        for (scene, text) in [(&a, "A's"), (&b, "B's")] {
            fs::create_dir_all(scene.parent().unwrap()).unwrap();
            fs::write(scene, text).unwrap();
            snapshot(&d, scene, text, None).unwrap();
        }
        let renames = [(a.clone(), b.clone()), (b.clone(), a.clone())];
        let done = while_moving(&renames, || -> Result<()> {
            fs::remove_file(&a).unwrap();
            anyhow::bail!("gone")
        });
        assert!(done.is_err());
        assert_eq!(told(&d, &b), ["B's"]);
        assert_eq!(told(&d, &a), ["A's"]);
    }

    /// An older Grimoire kept them under the name as it's spelled on the disk,
    /// this one under the composed one.
    #[test]
    fn versions_under_both_spellings_follow_a_scene_and_a_folder() {
        for folder in [false, true] {
            let d = root(if folder { "both-dir" } else { "both" });
            let name = "Cafe\u{301}";
            let old = d.join("manuscript").join(name);
            let (from, to) = if folder {
                (old, d.join("manuscript/Harbour"))
            } else {
                (old.with_extension("md"), d.join("manuscript/Harbour.md"))
            };
            let inside = |at: &Path| {
                if folder {
                    at.join("One.md")
                } else {
                    at.to_path_buf()
                }
            };
            let (scene, moved) = (inside(&from), inside(&to));
            fs::create_dir_all(scene.parent().unwrap()).unwrap();
            fs::write(&scene, "now").unwrap();
            let spelled = d.join(".grimoire/history").join(raw_rel(&d, &scene));
            fs::create_dir_all(&spelled).unwrap();
            fs::write(spelled.join("2026-01-02_030405.md"), "before").unwrap();
            snapshot(&d, &scene, "now", None).unwrap();
            assert_eq!(told(&d, &scene), ["now", "before"]);
            let renames = [(from.clone(), to.clone())];
            while_moving(&renames, || Ok(fs::rename(&from, &to)?)).unwrap();
            assert_eq!(told(&d, &moved), ["now", "before"], "folder: {folder}");
        }
    }

    /// A folder's history waited, and a scene in it got a new version where
    /// the folder is now.
    #[test]
    fn a_waiting_folder_joins_the_versions_made_since() {
        let d = root("waiting-folder");
        let (from, to) = (d.join("manuscript/Part"), d.join("manuscript/New/Part"));
        for scene in ["Snow.md", "Deep/Ice.md"] {
            let scene = from.join(scene);
            fs::create_dir_all(scene.parent().unwrap()).unwrap();
            fs::write(&scene, "old").unwrap();
            snapshot(&d, &scene, "old", None).unwrap();
        }
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        let block = d.join(".grimoire/history/manuscript/New");
        fs::write(&block, "in the way").unwrap();
        let renames = [(from.clone(), to.clone())];
        while_moving(&renames, || Ok(fs::rename(&from, &to)?)).unwrap();
        assert!(told(&d, &to.join("Snow.md")).is_empty());

        fs::remove_file(&block).unwrap();
        for scene in ["Snow.md", "Deep/Ice.md"] {
            snapshot(&d, &to.join(scene), "new", None).unwrap();
        }
        finish_moves(&d);
        for scene in ["Snow.md", "Deep/Ice.md"] {
            let mut told = told(&d, &to.join(scene));
            told.sort();
            assert_eq!(told, ["new", "old"], "{scene}");
        }
        assert!(!d.join(".grimoire/history").join(MOVING).exists());
    }

    /// A history still waits for room, its scene moves on, and the power goes
    /// right after that.
    #[test]
    fn a_waiting_history_finds_its_scene_after_a_power_cut() {
        for moved in [true, false] {
            let d = root("waits-on");
            let at = |name: &str| d.join("characters").join(name);
            fs::create_dir_all(at("Di")).unwrap();
            fs::write(at("Ada.md"), "Ada.md").unwrap();
            snapshot(&d, &at("Ada.md"), "Ada.md", None).unwrap();
            let wall = d.join(".grimoire/history/characters/Di");
            fs::write(&wall, "").unwrap();
            project::apply_moves(&d, &[(at("Ada.md"), at("Di/Ada.md"))], false).unwrap();
            while_moving(&[(at("Di"), at("Eve"))], || {
                if moved {
                    fs::rename(at("Di"), at("Eve"))?;
                }
                POWER.set(Some(0));
                Ok(())
            })
            .unwrap();
            POWER.set(None);
            fs::remove_file(&wall).unwrap();
            project::restore_stranded(&d);
            let now = at(if moved { "Eve/Ada.md" } else { "Di/Ada.md" });
            assert_eq!(told(&d, &now), ["Ada.md"], "moved: {moved}");
            assert!(!d.join(".grimoire/history").join(MOVING).exists());
        }
    }

    /// Something is in the way where a history goes, or there's no room. It gets
    /// there later, also when the scene has moved on by then.
    #[test]
    fn a_history_that_finds_no_room_goes_to_its_scene_later() {
        for again in [false, true] {
            let d = root("in-the-way");
            let at = |name: &str| d.join("characters").join(name);
            fs::create_dir_all(at("Di")).unwrap();
            for name in ["Ada.md", "Bo.md"] {
                fs::write(at(name), name).unwrap();
                snapshot(&d, &at(name), name, None).unwrap();
            }
            let wall = d.join(".grimoire/history/characters/Di");
            fs::write(&wall, "").unwrap();
            project::apply_moves(&d, &[(at("Ada.md"), at("Di/Ada.md"))], false).unwrap();
            let mut now = at("Di/Ada.md");
            if again {
                project::apply_moves(&d, &[(at("Bo.md"), at("Cy.md"))], false).unwrap();
                assert_eq!(told(&d, &at("Cy.md")), ["Bo.md"]);
                project::apply_moves(&d, &[(at("Di"), at("Eve"))], false).unwrap();
                now = at("Eve/Ada.md");
            }
            fs::remove_file(&wall).unwrap();
            project::restore_stranded(&d);
            assert_eq!(told(&d, &now), ["Ada.md"], "moved again: {again}");
            assert!(!d.join(".grimoire/history").join(MOVING).exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn r12_a_lost_rename_reply_keeps_the_version() {
        use crate::atomic::drive;
        let d = root("lost-reply");
        let scene = d.join("manuscript/Snow.md");
        fs::write(&scene, "Snow").unwrap();
        let _drive = drive::that_cant(drive::Cant {
            claim: true,
            link: true,
            ..Default::default()
        });
        drive::fs::LOSE_REPLY.set(true);
        let saved = snapshot(&d, &scene, "Snow", None);
        assert_eq!(told(&d, &scene), ["Snow"]);
        assert!(saved.unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn r12_a_failed_swap_with_an_inaccessible_source_keeps_both_histories() {
        let d = root("failed-swap");
        let closed = d.join("manuscript/First");
        fs::create_dir(&closed).unwrap();
        let a = closed.join("Rain.md");
        let b = d.join("manuscript/Snow.md");
        for (path, text) in [(&a, "rain"), (&b, "snow")] {
            fs::write(path, text).unwrap();
            snapshot(&d, path, text, None).unwrap();
        }
        let swap = [(a.clone(), b.clone()), (b.clone(), a.clone())];
        let failed: Result<()> = while_moving(&swap, || {
            rights(&closed, 0);
            fs::rename(&a, closed.join("waiting"))?;
            Ok(())
        });
        rights(&closed, 0o755);
        assert!(failed.is_err());
        assert_eq!(told(&d, &a), ["rain"]);
        assert_eq!(told(&d, &b), ["snow"]);
    }

    #[cfg(unix)]
    #[test]
    fn r12_a_folder_move_retries_isolation_after_access_returns() {
        let d = root("blocked-folder");
        let a = d.join("manuscript/First");
        let b = d.join("manuscript/Part/Last");
        fs::create_dir(&a).unwrap();
        fs::create_dir(b.parent().unwrap()).unwrap();
        fs::write(a.join("Snow.md"), "snow").unwrap();
        snapshot(&d, &a.join("Snow.md"), "snow", None).unwrap();
        snapshot(&d, &b.join("Snow.md"), "old", None).unwrap();
        let closed = dir_for(&d, b.parent().unwrap());
        rights(&closed, 0o555);
        project::apply_moves(&d, &[(a, b.clone())], false).unwrap();
        rights(&closed, 0o755);
        project::restore_stranded(&d);
        assert_eq!(told(&d, &b.join("Snow.md")), ["snow"]);
        assert_eq!(
            told(&d, &b.with_file_name("Last.orphaned-1").join("Snow.md")),
            ["old"]
        );
        assert!(!d.join(".grimoire/history/.moving").exists());
    }

    #[cfg(unix)]
    #[test]
    fn r12_a_swap_waits_for_both_histories() {
        for closed_first in [true, false] {
            let d = root("blocked-swap");
            let a = d.join("manuscript/Rain.md");
            let b = d.join("manuscript/Snow.md");
            for (path, text) in [(&a, "rain"), (&b, "snow")] {
                fs::write(path, text).unwrap();
                snapshot(&d, path, text, None).unwrap();
            }
            let closed = dir_for(&d, if closed_first { &a } else { &b });
            rights(&closed, 0);
            let swap = [(a.clone(), b.clone()), (b.clone(), a.clone())];
            project::apply_moves(&d, &swap, false).unwrap();
            project::restore_stranded(&d);
            rights(&closed, 0o755);
            project::restore_stranded(&d);
            assert_eq!(told(&d, &a), ["snow"]);
            assert_eq!(told(&d, &b), ["rain"]);
            assert!(!d.join(".grimoire/history/.moving").exists());
        }
    }

    #[cfg(unix)]
    fn rights(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// One that can't be read for a moment isn't an empty one.
    #[cfg(unix)]
    #[test]
    fn a_history_that_cant_be_read_goes_to_its_scene_later() {
        for halfway in [false, true] {
            let d = root("unreadable");
            let at = |name: &str| d.join("characters").join(name);
            fs::create_dir_all(at("Di")).unwrap();
            fs::write(at("Ada.md"), "Ada").unwrap();
            snapshot(&d, &at("Ada.md"), "Ada", None).unwrap();
            let history = d.join(".grimoire/history");
            let wall = history.join("characters/Di");
            let mut closed = dir_for(&d, &at("Ada.md"));
            if halfway {
                fs::write(&wall, "").unwrap();
            } else {
                rights(&closed, 0);
            }
            project::apply_moves(&d, &[(at("Ada.md"), at("Di/Ada.md"))], false).unwrap();
            if halfway {
                fs::remove_file(&wall).unwrap();
                closed = history.join(".moving-0-1");
                rights(&closed, 0);
                project::restore_stranded(&d);
            }
            rights(&closed, 0o755);
            project::restore_stranded(&d);
            assert_eq!(told(&d, &at("Di/Ada.md")), ["Ada"], "halfway: {halfway}");
            assert!(!history.join(MOVING).exists());
        }
    }

    /// The history of a scene that is gone can't be set aside. The one that
    /// comes there writes over none of it.
    #[cfg(unix)]
    #[test]
    fn a_history_that_comes_to_another_writes_over_nothing() {
        let d = root("same-second");
        let at = |name: &str| d.join("characters").join(name);
        fs::create_dir_all(at("Di")).unwrap();
        fs::write(at("Ada.md"), "Ada").unwrap();
        let now = Local::now();
        for (name, text) in [("Ada.md", "Ada"), ("Di/Bo.md", "Bo")] {
            snapshot_at(&d, &at(name), text, None, now).unwrap();
        }
        let closed = d.join(".grimoire/history/characters/Di");
        rights(&closed, 0o555);
        project::apply_moves(&d, &[(at("Ada.md"), at("Di/Bo.md"))], false).unwrap();
        rights(&closed, 0o755);
        let mut kept = told(&d, &at("Di/Bo.md"));
        kept.sort();
        assert_eq!(kept, ["Ada", "Bo"]);
    }

    /// The note about a move goes when the move is on the disk, not before.
    #[cfg(unix)]
    #[test]
    fn a_history_is_on_disk_where_it_goes_before_its_note_goes() {
        use crate::atomic::drive::FLUSHED;
        let d = root("flushed");
        let at = |name: &str| d.join("characters").join(name);
        fs::create_dir_all(at("Di")).unwrap();
        fs::write(at("Ada.md"), "Ada").unwrap();
        snapshot(&d, &at("Ada.md"), "Ada", None).unwrap();
        FLUSHED.take();
        project::apply_moves(&d, &[(at("Ada.md"), at("Di/Ada.md"))], false).unwrap();
        let flushed = FLUSHED.take();
        let history = d.join(".grimoire/history");
        let last = flushed.iter().rposition(|dir| *dir == history).unwrap();
        for dir in ["characters", "characters/Di"] {
            let on_disk = |root: &Path| flushed[..last].contains(&root.join(dir));
            assert!(on_disk(&history), "{dir}: {flushed:?}");
            assert!(on_disk(&d), "{dir}: {flushed:?}");
        }
    }

    /// Nothing says where they are after that, so they can't stay aside.
    #[cfg(unix)]
    #[test]
    fn histories_without_a_note_go_back_when_one_of_them_cant_move() {
        // The place of a folder is another's, and that one can't leave.
        let d = root("no-note-folder");
        let (a, b) = (d.join("manuscript/First"), d.join("manuscript/Part/Last"));
        fs::create_dir(&a).unwrap();
        fs::create_dir(b.parent().unwrap()).unwrap();
        fs::write(a.join("Snow.md"), "snow").unwrap();
        snapshot(&d, &a.join("Snow.md"), "snow", None).unwrap();
        snapshot(&d, &b.join("Snow.md"), "old", None).unwrap();
        let closed = dir_for(&d, b.parent().unwrap());
        rights(&closed, 0o555);
        ROOM.set(Some(0));
        project::apply_moves(&d, &[(a.clone(), b.clone())], false).unwrap();
        ROOM.set(None);
        rights(&closed, 0o755);
        assert_eq!(told(&d, &a.join("Snow.md")), ["snow"]);
        assert_eq!(told(&d, &b.join("Snow.md")), ["old"]);

        // Two trade places, and one of them can't leave its own.
        let d = root("no-note-swap");
        let at = |name: &str| d.join("characters").join(name);
        fs::create_dir_all(at("")).unwrap();
        for name in ["Ada.md", "Bo.md"] {
            fs::write(at(name), name).unwrap();
            snapshot(&d, &at(name), name, None).unwrap();
        }
        let closed = dir_for(&d, &at("Ada.md"));
        rights(&closed, 0o555);
        let swap = [(at("Ada.md"), at("Bo.md")), (at("Bo.md"), at("Ada.md"))];
        ROOM.set(Some(0));
        project::apply_moves(&d, &swap, false).unwrap();
        ROOM.set(None);
        rights(&closed, 0o755);
        for name in ["Ada.md", "Bo.md"] {
            assert_eq!(told(&d, &at(name)), [name]);
        }
    }

    /// Its history waits for room elsewhere. The note says where the scene is
    /// now, so the scene has to be there on the disk first.
    #[test]
    fn a_scene_whose_history_waits_is_on_disk_before_the_note_says_so() {
        use crate::atomic::drive::{AT_FLUSH, FLUSHED};
        let d = root("waits-flushed");
        let at = |name: &str| d.join("characters").join(name);
        for name in ["Di", "Eve"] {
            fs::create_dir_all(at(name)).unwrap();
        }
        fs::write(at("Ada.md"), "Ada").unwrap();
        snapshot(&d, &at("Ada.md"), "Ada", None).unwrap();
        let history = d.join(".grimoire/history");
        fs::write(history.join("characters/Di"), "").unwrap();
        project::apply_moves(&d, &[(at("Ada.md"), at("Di/Ada.md"))], false).unwrap();
        let log = history.join(MOVING);
        let seen = std::rc::Rc::new(std::cell::RefCell::new(None));
        let (first, now) = (seen.clone(), at("Eve/Ada.md"));
        let goes = dir_for(&d, &now).strip_prefix(&d).unwrap().to_path_buf();
        FLUSHED.take();
        AT_FLUSH.set(Some(Box::new(move |_| {
            let note = fs::read(&log).unwrap_or_default();
            if let Ok(Moving::Histories(all, _)) = serde_json::from_slice(&note)
                && all.iter().any(|one| one.to == goes)
            {
                let before = || FLUSHED.with_borrow(Vec::clone);
                first.borrow_mut().get_or_insert_with(before);
            }
        })));
        project::apply_moves(&d, &[(at("Di/Ada.md"), now.clone())], false).unwrap();
        AT_FLUSH.set(None);
        assert_eq!(told(&d, &now), ["Ada"]);
        let flushed = seen.take().expect("a note that says where it goes");
        for dir in ["Di", "Eve"] {
            assert!(flushed.contains(&at(dir)), "{dir}: {flushed:?}");
        }
    }

    /// Without a note nothing would bring it there later.
    #[test]
    fn a_history_without_room_or_note_stays_where_it_was() {
        let d = root("no-note");
        let at = |name: &str| d.join("characters").join(name);
        fs::create_dir_all(at("Di")).unwrap();
        fs::write(at("Ada.md"), "Ada").unwrap();
        snapshot(&d, &at("Ada.md"), "Ada", None).unwrap();
        fs::write(d.join(".grimoire/history/characters/Di"), "").unwrap();
        ROOM.set(Some(0));
        project::apply_moves(&d, &[(at("Ada.md"), at("Di/Ada.md"))], false).unwrap();
        ROOM.set(None);
        assert_eq!(told(&d, &at("Ada.md")), ["Ada"]);
    }

    /// Replace across the book, restore and undo can all keep a version within
    /// one second. The last one is the newest.
    #[test]
    fn versions_of_the_same_second_are_in_the_order_they_were_kept() {
        let r = root("second");
        let scene = r.join("manuscript/01-A.md");
        let now = Local.with_ymd_and_hms(2026, 9, 16, 21, 0, 0).unwrap();
        for n in 1..=12 {
            snapshot_at(&r, &scene, &format!("draft {n}\n"), None, now).unwrap();
        }
        let kept: Vec<String> = versions(&r, &scene).into_iter().map(|v| v.text).collect();
        let want: Vec<String> = (1..=12).rev().map(|n| format!("draft {n}\n")).collect();
        assert_eq!(kept, want);
        assert_eq!(newest(&stamped(&r, &scene)).unwrap().text, "draft 12\n");
    }

    /// Fly west, and the clock on the laptop goes back by hours. The writing
    /// goes on, and so does its history.
    #[test]
    fn history_goes_on_when_the_clock_goes_back() {
        let r = root("clock-back");
        let scene = r.join("manuscript/01-A.md");
        let at = |h, m| Local.with_ymd_and_hms(2026, 9, 16, h, m, 0).unwrap();
        let keep = |text: &str, now| snapshot_at(&r, &scene, text, Some(GAP), now).unwrap();
        assert!(keep("in Tokyo\n", at(21, 0)));
        assert!(!keep("in Tokyo\n", at(10, 0)), "nothing new");
        assert!(keep("in New York\n", at(10, 0)));
        assert!(!keep("a minute on\n", at(10, 1)));
        assert!(keep("six minutes on\n", at(10, 6)));
        assert_eq!(versions(&r, &scene).len(), 3);
    }

    #[test]
    fn r4_a_future_version_does_not_hide_a_later_reversion() {
        let r = root("clock-back-then-revert");
        let scene = r.join("manuscript/01-A.md");
        let keep = |text, h, m| {
            let now = Local.with_ymd_and_hms(2026, 9, 16, h, m, 0).unwrap();
            snapshot_at(&r, &scene, text, Some(GAP), now).unwrap()
        };
        assert!(keep("Rain", 21, 0));
        assert!(keep("Snow", 10, 0));
        assert!(keep("Rain", 10, 6));
        assert_eq!(versions(&r, &scene).len(), 3);
        fs::remove_dir_all(r).unwrap();
    }

    /// A folder made in Obsidian or a file manager can have a dot in its
    /// name. That's no ending like a scene's `.md`.
    #[test]
    fn history_follows_a_folder_with_a_dot_in_its_name() {
        let r = root("dots");
        let old = r.join("manuscript/03-Vol. 1");
        let new = r.join("manuscript/04-Vol. 1");
        snapshot(&r, &old.join("01-Mr. Fox.md"), "a fox\n", None).unwrap();
        follow_all(&r, &[(old.clone(), new.clone())]);
        assert!(versions(&r, &old.join("01-Mr. Fox.md")).is_empty());
        let v = versions(&r, &new.join("01-Mr. Fox.md"));
        assert_eq!(v.len(), 1, "its history came along");
        assert_eq!(v[0].text, "a fox\n");
    }

    /// A crash in the middle of a move can leave a history under a waiting
    /// name. The next move still takes its own history along.
    #[test]
    fn history_follows_when_an_earlier_move_was_cut_short() {
        let r = root("leftover");
        let old = r.join("manuscript/01-A.md");
        let new = r.join("manuscript/02-A.md");
        snapshot(&r, &old, "words\n", None).unwrap();
        let left = r.join(".grimoire/history/manuscript/.moving-0");
        fs::create_dir_all(&left).unwrap();
        fs::write(left.join("2026-09-16_214107.md"), "of another\n").unwrap();
        follow_all(&r, &[(old, new.clone())]);
        let v = versions(&r, &new);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].text, "words\n");
        assert!(left.exists(), "nothing written over it");
    }

    /// 2:30 on a March night doesn't exist where the clocks go forward, but a
    /// version written that night somewhere else can say so.
    #[test]
    fn a_version_from_an_hour_the_clocks_skip_is_listed() {
        let r = root("skipped");
        let scene = r.join("manuscript/01-A.md");
        let dir = dir_for(&r, &scene);
        fs::create_dir_all(&dir).unwrap();
        let start = chrono::NaiveDate::from_ymd_opt(2026, 1, 1)
            .unwrap()
            .and_hms_opt(0, 30, 0)
            .unwrap();
        // None on a computer whose zone has no such night.
        let skipped = (0..365 * 24)
            .map(|h| start + chrono::Duration::hours(h))
            .find(|t| Local.from_local_datetime(t).earliest().is_none());
        let when = skipped.unwrap_or(start);
        fs::write(dir.join(format!("{}.md", when.format(STAMP))), "at night\n").unwrap();
        assert_eq!(versions(&r, &scene).len(), 1, "{when}");
    }

    #[test]
    fn versions_from_drive_and_from_a_backup_are_listed() {
        // As wros-sync and wros-backup name them.
        let d = root("helpers");
        let scene = d.join("manuscript/01-sc\u{e8}ne.md");
        let kept = d.join(".grimoire/history/manuscript/01-sc\u{e8}ne");
        fs::create_dir_all(&kept).unwrap();
        let sha = "a".repeat(64);
        for (name, text) in [
            (format!("2026-10-01_080000-from-drive-{sha}.md"), "Drive's"),
            (
                format!("2026-10-02_080000-from-backup-{sha}.md"),
                "The backup's",
            ),
        ] {
            fs::write(kept.join(name), text).unwrap();
        }
        let texts: Vec<_> = versions(&d, &scene).into_iter().map(|v| v.text).collect();
        assert_eq!(texts, ["The backup's", "Drive's"]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn history_follows_a_renamed_scene() {
        let d = root("follow");
        let from = d.join("manuscript/01-Gravel.md");
        let to = d.join("manuscript/02-Gravel.md");
        snapshot(&d, &from, "kept", None).unwrap();
        snapshot(&d, &to, "other", None).unwrap();
        // A swap: each takes the other's name, and neither history is lost.
        follow_all(
            &d,
            &[(from.clone(), to.clone()), (to.clone(), from.clone())],
        );
        assert_eq!(versions(&d, &to)[0].text, "kept");
        assert_eq!(versions(&d, &from)[0].text, "other");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn history_follows_onto_a_path_that_had_history_of_its_own() {
        let d = root("follow-onto");
        let from = d.join("manuscript/01-Gravel.md");
        let to = d.join("manuscript/03-Gravel.md");
        snapshot(&d, &from, "this scene's past", None).unwrap();
        // Left behind by a scene that used to be called 03-Gravel.
        snapshot(&d, &to, "someone else's past", None).unwrap();
        follow_all(&d, &[(from.clone(), to.clone())]);
        let v = versions(&d, &to);
        assert_eq!(v.len(), 1, "only its own history");
        assert_eq!(v[0].text, "this scene's past");
        let hidden: Vec<_> = fs::read_dir(d.join(".grimoire/history/manuscript"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .filter(|n| n.starts_with(".moving-"))
            .collect();
        assert!(hidden.is_empty(), "nothing stranded: {hidden:?}");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_new_scene_at_an_old_path_starts_with_no_history() {
        let d = root("set-aside");
        let scene = d.join("manuscript/03-Untitled.md");
        snapshot(&d, &scene, "the deleted one's words", None).unwrap();
        set_aside(&d, &scene).unwrap();
        assert!(versions(&d, &scene).is_empty());
        let kept = d.join(".grimoire/history/manuscript/03-Untitled.orphaned-1");
        assert!(kept.is_dir(), "set aside, not deleted");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_diff_marks_what_went_and_what_came() {
        let pieces = diff("Wren ran across the lot.", "Wren crossed the lot slowly.");
        assert!(
            pieces.contains(&Piece::Removed("ran across".into()))
                || pieces
                    .iter()
                    .any(|p| matches!(p, Piece::Removed(s) if s.contains("ran")))
        );
        assert!(
            pieces
                .iter()
                .any(|p| matches!(p, Piece::Added(s) if s.contains("crossed")))
        );
        let rebuilt_new: String = pieces
            .iter()
            .filter_map(|p| match p {
                Piece::Same(s) | Piece::Added(s) => Some(s.as_str()),
                Piece::Removed(_) => None,
            })
            .collect();
        assert_eq!(rebuilt_new, "Wren crossed the lot slowly.");
    }
}
