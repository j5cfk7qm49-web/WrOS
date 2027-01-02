//! Not overwriting a scene that changed somewhere else.
//!
//! Grimoire has always assumed it is the only thing touching the book. The
//! moment the same folder lives on a desktop and a phone that stops being
//! true: you write a paragraph on the sofa, the file lands on the laptop that
//! still has the morning's version open, and a save there would quietly throw
//! the paragraph away.
//!
//! So a scene remembers what the file looked like when it was read. Saving
//! checks that the file on disk still looks that way. If it doesn't, nothing
//! is written and the caller is handed both versions to sort out — which is
//! the one thing a writing app must never get wrong.

use crate::atomic::{self, read_ordinary};
use crate::names;
use anyhow::{Context, Result};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What a file looked like when it was read: its size and a hash of its bytes.
/// Size alone would miss an edit that happens to be the same length; the hash
/// alone would mean reading the whole file twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fingerprint {
    pub len: u64,
    pub hash: u64,
}

impl Fingerprint {
    pub fn of(text: &str) -> Fingerprint {
        Fingerprint::of_bytes(text.as_bytes())
    }

    pub fn of_bytes(bytes: &[u8]) -> Fingerprint {
        Fingerprint {
            len: bytes.len() as u64,
            hash: fnv1a(bytes),
        }
    }

    /// The file as it is on disk right now, or `None` if it isn't there —
    /// which is itself meaningful: a scene that has never been written. Bytes,
    /// not text, so a file that isn't UTF-8 still has a fingerprint.
    pub fn read(path: &Path) -> Option<Fingerprint> {
        read_ordinary(path).ok().map(|b| Fingerprint::of_bytes(&b))
    }
}

/// The cheap half of noticing a change: size and modification time, from a
/// `stat` rather than a read. When these match what was last seen, the file
/// is taken as unchanged; when they don't, the [`Fingerprint`] decides (a
/// sync client touches the time without changing a word more often than not).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Stat {
    pub len: u64,
    pub modified: Option<SystemTime>,
    // A restored file can have its predecessor's size and modification time.
    #[cfg(target_os = "linux")]
    pub identity: (u64, u64, i64, i64),
}

impl Stat {
    pub fn of(path: &Path) -> Option<Stat> {
        let m = fs::metadata(path).ok()?;
        m.is_file().then(|| Self::from_metadata(&m))
    }

    pub fn from_metadata(m: &fs::Metadata) -> Self {
        Self {
            len: m.len(),
            modified: m.modified().ok(),
            #[cfg(target_os = "linux")]
            identity: {
                use std::os::unix::fs::MetadataExt;
                (m.dev(), m.ino(), m.ctime(), m.ctime_nsec())
            },
        }
    }
}

/// A modification time this close to the moment it was read can't be
/// trusted to show the next change: pCloud and others keep whole seconds, so
/// a same-size edit landing in the same second leaves size and time exactly
/// as they were. Git calls such an entry "racily clean". Within this window
/// the stat isn't recorded, and the next look hashes the bytes instead.
const RACY: std::time::Duration = std::time::Duration::from_secs(2);

/// `stat`, if it's old enough to be trusted as "unchanged" next time; see
/// [`RACY`].
pub fn settled(stat: Option<Stat>) -> Option<Stat> {
    let s = stat?;
    let modified = s.modified?;
    let age = SystemTime::now()
        .duration_since(modified)
        .unwrap_or_default();
    (age >= RACY).then_some(s)
}

/// What reading a file found: it isn't there, it's there but can't be read
/// right now (an online-only file offline, a permission problem, a download
/// in progress), or its bytes.
pub enum Probe {
    Missing,
    Unreadable(std::io::Error),
    Bytes(Vec<u8>),
}

pub fn probe(path: &Path) -> Probe {
    match read_ordinary(path) {
        Ok(b) => Probe::Bytes(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Probe::Missing,
        Err(e) => Probe::Unreadable(e),
    }
}

/// FNV-1a. Not cryptographic, and it doesn't need to be: this only has to
/// notice that a file changed, never resist someone trying to fool it.
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

#[derive(Debug, PartialEq)]
pub enum SaveOutcome {
    /// The file matched what we last read, so the new text is on disk.
    Written,
    /// Something else wrote to the file first. Nothing was saved; here is what
    /// is on disk now, so the caller can show both and let the writer choose.
    Conflict { on_disk: String },
}

/// Save `text` to `path`, but only if the file still matches `seen` — the
/// fingerprint taken when the scene was read. Pass `None` for a scene that did
/// not exist on disk yet; then anything already there counts as a conflict.
pub fn save_guarded(path: &Path, text: &str, seen: Option<Fingerprint>) -> Result<SaveOutcome> {
    save_bytes_guarded(path, text.as_bytes(), seen)
}

pub(crate) fn save_bytes_guarded(
    path: &Path,
    text: &[u8],
    seen: Option<Fingerprint>,
) -> Result<SaveOutcome> {
    if !matches_seen(path, seen)? {
        return Ok(conflict(path));
    }
    #[cfg(test)]
    BEFORE_PUBLISH.with(|cb| {
        if let Some(change) = cb.take() {
            change(path);
        }
    });
    publish_guarded(path, text, seen, &|| {}, &|| {})
}

fn matches_seen(path: &Path, seen: Option<Fingerprint>) -> Result<bool> {
    // A file that's there but can't be read can't be checked, so it isn't
    // written: it may be an online-only placeholder whose real words are
    // somewhere else. The caller keeps the text and tries again later.
    let now = match probe(path) {
        Probe::Bytes(b) => Some(Fingerprint::of_bytes(&b)),
        Probe::Missing => None,
        Probe::Unreadable(e) => {
            return Err(e).with_context(|| format!("reading {} to check it", path.display()));
        }
    };
    Ok(now == seen)
}

#[cfg(test)]
thread_local! {
    /// The other program, saving between the check and the save. For tests elsewhere too.
    pub(crate) static BEFORE_PUBLISH: std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
    static JUST_SWAPPED: std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn just_swapped(path: &Path) {
    JUST_SWAPPED.with(|cb| {
        if let Some(look) = cb.take() {
            look(path);
        }
    });
}

/// The folder whose lock stands for `folder`. The project's own folder is locked for as long as a
/// window owns a sprint, so for the files in it `.grimoire` is locked instead.
#[cfg(target_os = "linux")]
fn swap_folder(folder: &Path) -> PathBuf {
    let inner = folder.join(".grimoire");
    if inner.is_dir() {
        inner
    } else {
        folder.to_path_buf()
    }
}

/// Held while a scene in this folder is swapped, and swapped back if it has to be. Drive sync and
/// other windows take the same lock (`swap_turn` in wros-sync), so that one can't be undoing a
/// swap in the middle of another's. It takes moments. After a second this goes on without it:
/// nothing is lost then either, but a version reported as set beside the scene can end up as it.
#[cfg(target_os = "linux")]
pub(crate) enum SwapTurn {
    Held(#[allow(dead_code)] fs::File),
    /// This drive has no locks, or the folder can't be opened.
    Unsupported,
    /// Something else still has it after a second.
    Busy,
}

#[cfg(target_os = "linux")]
pub(crate) fn swap_turn(path: &Path) -> SwapTurn {
    let folder = path
        .parent()
        .and_then(|folder| fs::File::open(swap_folder(folder)).ok());
    let Some(folder) = folder else {
        return SwapTurn::Unsupported;
    };
    for _ in 0..20 {
        match folder.try_lock() {
            Ok(()) => return SwapTurn::Held(folder),
            Err(fs::TryLockError::WouldBlock) => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(fs::TryLockError::Error(_)) => return SwapTurn::Unsupported,
        }
    }
    SwapTurn::Busy
}

/// Put `text` at `path`, whose bytes matched `seen` a moment ago. Writing and flushing the new
/// text takes long enough for Drive sync or another program to save there too, so the check is
/// made again on whatever the new text replaced. If that was something unseen, it is put
/// straight back and reported as the conflict it is. `staged` runs once the text is on disk and
/// before it takes its place, and `swapped` before a replaced version goes back; tests use them
/// to be the other program.
///
/// A scene that is a link stays one: its file is written where it really is. A file of another
/// account is written where it stands, since a new one would shut them out of it.
#[cfg(target_os = "linux")]
fn publish_guarded(
    path: &Path,
    text: impl AsRef<[u8]>,
    seen: Option<Fingerprint>,
    staged: &dyn Fn(),
    swapped: &dyn Fn(),
) -> Result<SaveOutcome> {
    publish_at(path, &atomic::real(path), text, seen, staged, swapped)
}

/// A book file is always published at its held name, never through a link.
pub fn save_regular_guarded(
    path: &Path,
    text: &str,
    seen: Option<Fingerprint>,
) -> Result<SaveOutcome> {
    #[cfg(target_os = "linux")]
    {
        if path.is_symlink() || !matches_seen(path, seen)? {
            return Ok(conflict(path));
        }
        publish_at(path, path, text, seen, &|| {}, &|| {})
    }
    #[cfg(not(target_os = "linux"))]
    save_guarded(path, text, seen)
}

#[cfg(target_os = "linux")]
fn publish_at(
    path: &Path,
    file: &Path,
    text: impl AsRef<[u8]>,
    seen: Option<Fingerprint>,
    staged: &dyn Fn(),
    swapped: &dyn Fn(),
) -> Result<SaveOutcome> {
    let replacing = || format!("replacing {}", path.display());
    let Some(seen) = seen else {
        return publish_first(path, file, text, staged);
    };
    let same = |bytes: &[u8]| Fingerprint::of_bytes(bytes) == seen;
    let (tmp, alike) = atomic::stage_over(file, text.as_ref())?;
    let _turn = swap_turn(path);
    staged();
    if !still_points_to(path, file) {
        let _ = fs::remove_file(tmp);
        return Ok(conflict(path));
    }
    if !alike {
        // An in-place write cannot keep a change made after the last check.
        let _ = fs::remove_file(tmp);
        if !same(&atomic::read_ordinary(file)?) {
            return Ok(conflict(path));
        }
        anyhow::bail!("Can't save safely here. The file permissions couldn't be copied.");
    }
    let ours = held(&tmp);
    match atomic::exchange(&tmp, file) {
        Ok(()) => {}
        // Look once more, then write as before.
        Err(e) if atomic::cannot(&e) => return by_hand(&tmp, path, file, &same),
        // Deleted or moved since the first look.
        Err(e) if e.kind() == io::ErrorKind::NotFound && tmp.exists() => {
            let _ = fs::remove_file(&tmp);
            return Ok(conflict(path));
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            return Err(e).with_context(replacing);
        }
    }
    #[cfg(test)]
    just_swapped(path);
    // The new text is in place and `tmp` holds what it replaced.
    if still_points_to(path, file) && matches!(probe(&tmp), Probe::Bytes(b) if same(&b)) {
        let _ = fs::remove_file(&tmp);
        atomic::sync_parent(file);
        return Ok(SaveOutcome::Written);
    }
    // Someone else's version came out, so nothing here may be reported as saved.
    let settled = put_back(&tmp, path, file, ours, swapped);
    atomic::sync_parent(file);
    settled?;
    Ok(conflict(path))
}

/// What's on disk now, for a save that didn't happen.
fn conflict(path: &Path) -> SaveOutcome {
    SaveOutcome::Conflict {
        on_disk: text_now(path),
    }
}

/// The same for a rollback.
fn unchanged(path: &Path) -> RollbackOutcome {
    RollbackOutcome::Unchanged {
        on_disk: text_now(path),
    }
}

fn text_now(path: &Path) -> String {
    let bytes = read_ordinary(path).ok();
    bytes
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default()
}

// A formerly dangling link may now have a canonical spelling.
fn still_points_to(path: &Path, file: &Path) -> bool {
    let now = atomic::real(path);
    now == file
        || (path != file
            && path.is_symlink()
            && !file.is_symlink()
            && fs::canonicalize(file).is_ok_and(|p| p == now))
}

fn published(path: &Path, file: &Path) -> SaveOutcome {
    if still_points_to(path, file) {
        SaveOutcome::Written
    } else {
        conflict(path)
    }
}

/// The first save of a scene: nothing was there. Anything that is now belongs to someone else.
fn publish_first(
    path: &Path,
    file: &Path,
    text: impl AsRef<[u8]>,
    staged: &dyn Fn(),
) -> Result<SaveOutcome> {
    let tmp = atomic::stage(file, text.as_ref())?;
    #[cfg(target_os = "linux")]
    let _turn = swap_turn(path);
    staged();
    if !still_points_to(path, file) {
        let _ = fs::remove_file(tmp);
        return Ok(conflict(path));
    }
    match atomic::publish_new(&tmp, file) {
        Ok(()) => {
            atomic::sync_parent(file);
            Ok(published(path, file))
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            if e.kind() == io::ErrorKind::AlreadyExists || fs::symlink_metadata(file).is_ok() {
                return Ok(conflict(path));
            }
            Err(e).with_context(|| format!("publishing {}", path.display()))
        }
    }
}

/// A save on a drive that can't swap two files: the last look comes right before the rename, and
/// what was replaced stays within reach until it's known to be the version that was read.
#[cfg(target_os = "linux")]
fn by_hand(
    tmp: &Path,
    path: &Path,
    file: &Path,
    same: &dyn Fn(&[u8]) -> bool,
) -> Result<SaveOutcome> {
    let done = atomic::swap_by_hand(tmp, file, same).inspect_err(|_| {
        let _ = fs::remove_file(tmp);
    });
    settle_replaced(
        done.with_context(|| format!("replacing {}", path.display()))?,
        tmp,
        path,
        file,
        same,
    )
}

/// What came of [`atomic::replace_keep`] or [`atomic::swap_by_hand`]: a version nobody had seen
/// goes on show beside the scene, and the known one is let go.
fn settle_replaced(
    done: atomic::Replaced,
    tmp: &Path,
    path: &Path,
    file: &Path,
    same: &dyn Fn(&[u8]) -> bool,
) -> Result<SaveOutcome> {
    use atomic::Replaced;
    let hidden = match done {
        Replaced::Changed => {
            let _ = fs::remove_file(tmp);
            return Ok(conflict(path));
        }
        #[cfg(not(target_os = "linux"))]
        Replaced::Done => None,
        Replaced::Kept(hidden) => Some(hidden),
    };
    #[cfg(test)]
    just_swapped(path);
    atomic::sync_parent(file);
    if let Some(hidden) = hidden {
        if matches!(probe(&hidden), Probe::Bytes(b) if same(&b)) {
            let _ = fs::remove_file(hidden);
        } else if on_show(&hidden, path, file) == hidden {
            anyhow::bail!("Another version is still in {}", hidden.display());
        }
    }
    Ok(published(path, file))
}

/// `tmp` holds a version that `ours` replaced at `path` before anyone had seen it. Put it back. A
/// program that saves on top meanwhile has seen what it replaced, so its version is the newest
/// and stays the scene. Whatever ends up in `tmp` gets a name beside the scene, even `ours`: it was
/// the scene for an instant, and a program that opened it then may still write to it.
/// `swapped` runs before each swap; tests use it to be the other program. `file` is where the
/// scene really is, when `path` is a link.
#[cfg(target_os = "linux")]
fn put_back(
    tmp: &Path,
    path: &Path,
    file: &Path,
    ours: Option<Held>,
    swapped: &dyn Fn(),
) -> Result<()> {
    // It gets its name before anything else, and whatever comes out of the scene takes that name
    // in turn. If this stops anywhere, each version is where the writer can see it.
    let hidden = tmp;
    let tmp = &on_show(hidden, path, file);
    let mut placed = ours;
    let mut settled = false;
    let mut failed = None;
    // Each round but the first is another save landing within an instant of the last.
    for _ in 0..8 {
        swapped();
        let putting = held(tmp);
        if let Err(e) = atomic::exchange(tmp, file) {
            // The scene was taken away, so its name is free.
            if atomic::publish_new(tmp, file).is_ok() {
                return Ok(());
            }
            failed = Some(e);
            break;
        }
        let out = held(tmp);
        if out.is_some() && out == placed {
            settled = true;
            break;
        }
        placed = putting;
    }
    atomic::sync_parent(file);
    if let Some(e) = failed {
        return Err(e).with_context(|| {
            format!(
                "another version of this scene couldn't be put back · it's in {}",
                tmp.display()
            )
        });
    }
    anyhow::ensure!(
        tmp != hidden,
        "another version of this scene couldn't be given a name · it's in {}",
        tmp.display()
    );
    anyhow::ensure!(
        settled,
        "another program keeps saving this scene · its newest version is in {}",
        tmp.display()
    );
    Ok(())
}

/// Which file is at a path, and what it says. Another program can save the very same words as a
/// file of its own, and can write other words into this one.
#[cfg(target_os = "linux")]
type Held = (u64, u64, Vec<u8>);

#[cfg(target_os = "linux")]
fn held(path: &Path) -> Option<Held> {
    use std::io::Read;
    use std::os::unix::fs::MetadataExt;
    let mut file = atomic::open_ordinary(path, false).ok()?;
    let info = file.metadata().ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some((info.dev(), info.ino(), bytes))
}

#[cfg(not(target_os = "linux"))]
fn publish_guarded(
    path: &Path,
    text: impl AsRef<[u8]>,
    seen: Option<Fingerprint>,
    staged: &dyn Fn(),
    _swapped: &dyn Fn(),
) -> Result<SaveOutcome> {
    let file = &atomic::real(path);
    let Some(seen) = seen else {
        return publish_first(path, file, text, staged);
    };
    staged();
    if !still_points_to(path, file) {
        return Ok(conflict(path));
    }
    let same = |bytes: &[u8]| Fingerprint::of_bytes(bytes) == seen;
    let done = atomic::replace_keep(file, text.as_ref(), &same)
        .with_context(|| format!("publishing {}", path.display()))?;
    // There's no hidden copy of the new words left to clear away by now.
    settle_replaced(done, &atomic::temp_path(file), path, file, &same)
}

#[derive(Debug, PartialEq)]
pub enum RollbackOutcome {
    /// The scene still matched `expected` at the atomic exchange, so the
    /// earlier text is now back on disk. The exchanged-out merge is kept at
    /// `kept`: a conflict copy beside the scene, or the hidden rollback file
    /// when that copy couldn't be published.
    Restored { kept: PathBuf },
    /// The scene changed before rollback or atomic exchange is unavailable;
    /// the live scene was left untouched.
    Unchanged { on_disk: String },
    /// An outside edit landed concurrently with the atomic exchange; its
    /// bytes were preserved at `preserved` rather than lost.
    ExchangedWithConflict { preserved: PathBuf },
}

/// Roll back `path` to `text`, expecting `path` to currently hold `expected`.
/// Unlike [`save_guarded`], this uses an atomic `renameat2(RENAME_EXCHANGE)` on
/// Linux so an outside edit that lands between the check and the publication
/// is never overwritten and lost: if the exchanged-out bytes do not match
/// `expected`, they are preserved beside the scene and
/// [`RollbackOutcome::ExchangedWithConflict`] is returned. On platforms or
/// filesystems without atomic exchange, the live scene is left untouched and
/// [`RollbackOutcome::Unchanged`] is returned.
pub fn rollback_guarded(path: &Path, text: &str, expected: Fingerprint) -> Result<RollbackOutcome> {
    let now = match probe(path) {
        Probe::Bytes(b) => Some(Fingerprint::of_bytes(&b)),
        Probe::Missing => None,
        Probe::Unreadable(e) => {
            return Err(e).with_context(|| format!("reading {} to check it", path.display()));
        }
    };
    if now != Some(expected) {
        return Ok(unchanged(path));
    }
    rollback_exchange(path, text, expected)
}

#[cfg(target_os = "linux")]
fn rollback_exchange(path: &Path, text: &str, expected: Fingerprint) -> Result<RollbackOutcome> {
    let file = &atomic::real(path);
    let (tmp, alike) = atomic::stage_over(file, text.as_bytes())
        .with_context(|| format!("staging the rollback of {}", path.display()))?;
    if !alike || !still_points_to(path, file) {
        // Another account's file can only be written where it stands, and that isn't one step.
        let _ = fs::remove_file(&tmp);
        return Ok(unchanged(path));
    }
    if let Err(e) = atomic::exchange(&tmp, file) {
        let _ = fs::remove_file(&tmp);
        if atomic::cannot(&e) {
            return Ok(unchanged(path));
        }
        return Err(e).with_context(|| format!("exchanging rollback file for {}", path.display()));
    }
    // Make the swapped names durable before reporting the rollback, as the
    // conflict-copy publish does.
    atomic::sync_parent(file);
    let known = matches!(probe(&tmp), Probe::Bytes(b) if Fingerprint::of_bytes(&b) == expected);
    // Never delete or copy-then-delete the exchanged-out inode: an outside
    // writer may still hold an open descriptor to it. Move the inode itself
    // under a no-clobber conflict-copy name beside the scene.
    let preserved = on_show(&tmp, path, file);
    if known && still_points_to(path, file) {
        return Ok(RollbackOutcome::Restored { kept: preserved });
    }

    Ok(RollbackOutcome::ExchangedWithConflict { preserved })
}

/// Give a version that's only in a hidden file a conflict-copy name beside its scene, moving the
/// file itself. Beside the file the scene links to when the link is on another drive. It stays
/// where it is if neither can be done.
fn on_show(hidden: &Path, scene: &Path, file: &Path) -> PathBuf {
    let when = chrono::Local::now().format(PARKED).to_string();
    for scene in [scene, file] {
        let dir = scene.parent().unwrap_or(Path::new("."));
        let shown = publish_parked(dir, scene, &when, |copy, _| {
            atomic::publish_new(hidden, copy)
        });
        if let Ok(shown) = shown {
            atomic::sync_parent(&shown);
            return shown;
        }
    }
    hidden.to_path_buf()
}

#[cfg(not(target_os = "linux"))]
fn rollback_exchange(path: &Path, _text: &str, _expected: Fingerprint) -> Result<RollbackOutcome> {
    Ok(unchanged(path))
}

/// Keep the losing version rather than discarding it: write it beside the
/// scene as "The Crossing (from bazzite, 2026-09-17 15-04).md". A writer can
/// open both in Grimoire and merge by hand — nothing is ever thrown away for
/// them.
pub fn write_conflict_copy(path: &Path, text: &str) -> Result<PathBuf> {
    let dir = path.parent().unwrap_or(Path::new("."));
    park(dir, path, text)
}

#[cfg(test)]
#[test]
fn r5_nested_long_parked_copies_follow_the_original_scene() {
    let d = tempfile::tempdir().unwrap();
    let scene = d.path().join(format!("01-{}.md", "a".repeat(227)));
    fs::write(&scene, "First opening.").unwrap();
    let first = write_conflict_copy(&scene, "Other closing.").unwrap();
    let second = write_conflict_copy(&first, "Morning lake.").unwrap();
    let third = write_conflict_copy(&second, "Winter valley.").unwrap();
    assert_eq!(copies_of(&scene).len(), 3);
    for copy in [&first, &second, &third] {
        assert_eq!(
            copy_of_path(copy).unwrap().original,
            scene.file_stem().unwrap().to_str().unwrap()
        );
    }
    let now = crate::project::rename(&scene, "Stone Steps").unwrap();
    let copies = copies_of(&now);
    assert_eq!(copies.len(), 3);
    for words in ["Other closing.", "Morning lake.", "Winter valley."] {
        assert!(
            copies
                .iter()
                .any(|(p, _)| fs::read_to_string(p).unwrap() == words)
        );
    }
}

/// Write `text` into `dir` under the conflict-copy name for `scene`. Two
/// clashes in the same minute get "… 2", "… 3": a parked version must never
/// land on top of another one.
fn park(dir: &Path, scene: &Path, text: &str) -> Result<PathBuf> {
    let when = chrono::Local::now().format(PARKED).to_string();
    park_with(dir, scene, text, &when, &|_| {})
}

/// The time in a conflict copy's name.
const PARKED: &str = "%Y-%m-%d %H-%M";

fn park_with(
    dir: &Path,
    scene: &Path,
    text: &str,
    when: &str,
    after_pick: &dyn Fn(&Path),
) -> Result<PathBuf> {
    park_with_rights(dir, scene, scene, text, when, after_pick)
}

fn park_with_rights(
    dir: &Path,
    scene: &Path,
    rights_from: &Path,
    text: &str,
    when: &str,
    after_pick: &dyn Fn(&Path),
) -> Result<PathBuf> {
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    // Stage the full, synced bytes in a private sibling that sync clients ignore.
    let name = scene.file_name().unwrap_or("scene.md".as_ref());
    let staged = atomic::stage_like(&dir.join(name), text.as_bytes(), rights_from)?;
    let parked = publish_parked(dir, scene, when, |copy, first| {
        if first {
            after_pick(copy);
        }
        let mut done = atomic::publish_new(&staged, copy);
        for pause in [10, 25, 50, 100] {
            match &done {
                Err(e) if e.kind() == io::ErrorKind::NotFound && !staged.exists() => break,
                Err(e)
                    if !matches!(
                        e.kind(),
                        io::ErrorKind::AlreadyExists | io::ErrorKind::InvalidFilename
                    ) => {}
                _ => break,
            }
            std::thread::sleep(std::time::Duration::from_millis(pause));
            done = atomic::publish_new(&staged, copy);
        }
        done
    });
    match &parked {
        Ok(copy) => atomic::sync_parent(copy),
        Err(_) => {
            let _ = fs::remove_file(staged);
        }
    }
    parked
}

/// The longest name a disk takes, in bytes: 255 nearly everywhere, 143 in an
/// encrypted home on Linux.
const ROOMS: [usize; 2] = [255, 143];

// Leave a trace of the full name when even the last letter won't fit.
// The text may have changed completely, even in two neighbouring scenes.
fn parked_stem(stem: &str, room: usize) -> String {
    if stem.len() <= room {
        return stem.into();
    }
    let hash = Fingerprint::of_bytes(stem.as_bytes()).hash;
    let start = names::cut(stem, room.saturating_sub(17));
    format!("{start}~{hash:016x}")
}

/// Find the conflict-copy name for `scene` that `publish` can have. It's told whether this is the
/// first one tried.
fn publish_parked(
    dir: &Path,
    scene: &Path,
    when: &str,
    publish: impl Fn(&Path, bool) -> io::Result<()>,
) -> Result<PathBuf> {
    let part = |s: Option<&std::ffi::OsStr>, or: &str| {
        s.map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| or.into())
    };
    let stem = part(scene.file_stem(), "scene");
    let ext = part(scene.extension(), "md");
    let machine = names::cut(&crate::resume::machine_name(), 40);
    let from = format!(" (from {machine}, {when})");
    // The scene's own name may use all of it.
    let [mut room, tight] = ROOMS;
    let mut n = 1;
    let mut first = true;
    loop {
        let tail = match n {
            1 => format!("{from}.{ext}"),
            n => format!("{from} {n}.{ext}"),
        };
        let stem = parked_stem(&stem, room.saturating_sub(tail.len()));
        let copy = dir.join(format!("{stem}{tail}"));
        match publish(&copy, std::mem::take(&mut first)) {
            Ok(()) => return Ok(copy),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
            Err(e) if e.kind() == io::ErrorKind::InvalidFilename && room > tight => room = tight,
            Err(e) => {
                return Err(e)
                    .with_context(|| format!("publishing conflict copy {}", copy.display()));
            }
        }
    }
}

/// A scene that vanished from disk (deleted or moved by something else) while
/// this session still had unsaved words in it. Writing them back to the old
/// path would resurrect a file someone meant to remove, so they go to the
/// book's trash instead, under the conflict-copy name: on screen, and nothing
/// lost.
pub fn park_in_trash(root: &Path, scene: &Path, text: &str) -> Result<PathBuf> {
    park(&crate::project::own_dir(root, "trash")?, scene, text)
}

pub(crate) fn park_unidentified_save(root: &Path, staged: &Path, text: &str) -> Result<PathBuf> {
    let dir = crate::project::own_dir(root, "trash")?;
    let when = chrono::Local::now().format(PARKED).to_string();
    park_with_rights(
        &dir,
        Path::new("Interrupted save.md"),
        staged,
        text,
        &when,
        &|_| {},
    )
}

// ── other programs' conflict copies ─────────────────────────────────

/// Who left a conflict copy beside a scene. Grimoire parks its own; every
/// sync app has its own way of keeping the version that lost, and each one
/// is that app telling you two devices wrote the same scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Grimoire,
    Dropbox,
    PCloud,
    Box,
    OneDrive,
    ICloud,
    Syncthing,
    GoogleDrive,
    /// A numbered copy ("Scene (1)") from a sync app that couldn't be told
    /// apart from its neighbours by the name alone.
    SyncApp,
}

impl Source {
    /// The program, as a person would name it.
    pub fn name(self) -> &'static str {
        match self {
            Source::Grimoire => "Grimoire",
            Source::Dropbox => "Dropbox",
            Source::PCloud => "pCloud",
            Source::Box => "Box",
            Source::OneDrive => "OneDrive",
            Source::ICloud => "iCloud",
            Source::Syncthing => "Syncthing",
            Source::GoogleDrive => "Google Drive",
            Source::SyncApp => "your sync app",
        }
    }

    /// The tag the tree shows where a word count would be.
    pub fn label(self) -> &'static str {
        match self {
            Source::Grimoire => "parked copy",
            Source::Dropbox => "Dropbox copy",
            Source::PCloud => "pCloud copy",
            Source::Box => "Box copy",
            Source::OneDrive => "OneDrive copy",
            Source::ICloud => "iCloud copy",
            Source::Syncthing => "Syncthing copy",
            Source::GoogleDrive => "Google Drive copy",
            Source::SyncApp => "sync copy",
        }
    }
}

/// A conflict copy of another file in the same folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyOf {
    pub source: Source,
    /// The original's file stem: "01-Scene-One".
    pub original: String,
    /// What the copy's name adds after the original's stem, kept as it is
    /// when the original is renamed or moved, so the copy follows it:
    /// " (Ada's conflicted copy 2026-09-25)".
    pub suffix: String,
}

impl CopyOf {
    /// What this copy, now called `now`, is called when its scene is `stem`.
    /// As much of a long name as there's room for, like [`publish_parked`].
    pub(crate) fn name_beside(&self, now: &Path, stem: &str) -> String {
        let mut tail = format!("{}.md", self.suffix);
        let len = now.file_name().map_or(0, |n| n.len());
        let cut = len < self.original.len() + tail.len();
        let room = ROOMS[usize::from(cut && len <= ROOMS[1])];
        if tail.len() + 17 > room
            && let Some((Source::Grimoire, outer_base)) =
                strip_once(&self.suffix, &|_| false, &|_| false, None)
        {
            // A chain of shortened names can have more suffixes than a name
            // can hold. Keep the outer label and distinguish it from siblings.
            let label = self.suffix[outer_base.len()..]
                .trim_end_matches(|c: char| c.is_ascii_digit())
                .trim_end();
            let tag = Fingerprint::of_bytes(self.suffix.as_bytes()).hash;
            tail = format!("{label} {tag}.md");
        }
        let stem = parked_stem(stem, room.saturating_sub(tail.len()));
        format!("{stem}{tail}")
    }
}

/// Which sync app a book lives in, from the folders around it, for the
/// copies whose names several apps share ("Scene (1)", "… conflicted copy").
pub fn provider_of(path: &Path) -> Option<Source> {
    path.ancestors().find_map(|a| {
        let name = a.file_name()?.to_string_lossy().to_string();
        let lower = name.to_lowercase();
        if lower == "dropbox" || lower.starts_with("dropbox (") || lower.starts_with("dropbox-") {
            Some(Source::Dropbox)
        } else if lower == "box" || lower == "box drive" || lower.starts_with("box-box") {
            Some(Source::Box)
        } else if lower == "google drive"
            || lower == "my drive"
            || lower.starts_with("googledrive-")
        {
            Some(Source::GoogleDrive)
        } else if lower == "pclouddrive" || lower == "pcloud drive" || lower == "pcloud sync" {
            Some(Source::PCloud)
        } else if lower.starts_with("onedrive") {
            Some(Source::OneDrive)
        } else if lower == "mobile documents" || lower == "icloud drive" || lower == "iclouddrive" {
            Some(Source::ICloud)
        } else {
            None
        }
    })
}

/// Is `stem.md` in `dir` a conflict copy, and of what? `stems` are the `.md`
/// files there ([`md_stems`]), and `hint` is [`provider_of`] the book. A copy
/// of a copy resolves to the first original.
///
/// The unmistakable names ("… conflicted copy …", ".sync-conflict-…") always
/// count. The ones that could be a title of their own ("Part (1)", "Letter 2",
/// "Draft-V2") only do beside the file they'd be a copy of, and when it has a
/// number (two scenes never share one) or most of the same words: a second
/// letter is a scene, and has to be counted, exported and left alone.
///
/// Grimoire's own copy has only the start of a very long name. It's a copy of
/// the scene that starts that way and has most of the same words.
pub fn copy_of(
    dir: &Path,
    stem: &str,
    stems: &HashSet<String>,
    hint: Option<Source>,
) -> Option<CopyOf> {
    let text = |stem: &str| match probe(&dir.join(format!("{stem}.md"))) {
        Probe::Bytes(b) => String::from_utf8_lossy(&b).into_owned(),
        _ => String::new(),
    };
    let mut at = stem;
    let mut outer = None;
    let mut suffixes = Vec::new();
    let mut visited = HashSet::new();
    loop {
        let mut base = at;
        let mut inner = None;
        loop {
            // "Letter 2 (conflicted copy)" is a copy of "Letter 2", whatever it
            // says. Whether that is one of "Letter" is told by its own words.
            let own = if stems.contains(base) { base } else { at };
            let version_of = |first: &str| {
                stems.contains(first)
                    && (crate::titles::order_number(first).is_some()
                        || crate::alike::same_scene(&text(own), &text(first)))
            };
            let Some((source, shorter)) =
                strip_once(base, &version_of, &|s| stems.contains(s), hint)
            else {
                break;
            };
            outer.get_or_insert(source);
            inner = Some((source, base.len()));
            base = shorter;
        }
        suffixes.push(&at[base.len()..]);
        let Some((Source::Grimoire, end)) = inner.filter(|_| !stems.contains(base)) else {
            at = base;
            break;
        };
        // What was added when the name was cut: by the copy's maker, or by all
        // that made copies of it since, if it was renamed with its scene.
        let tails = [end, at.len()].map(|end| end - base.len() + ".md".len());
        let cut_to_this = |long: &str| {
            let fits = |room: usize, tail: usize| names::cut(long, room.saturating_sub(tail));
            tails
                .iter()
                .any(|&tail| ROOMS.iter().any(|&room| fits(room, tail) == base))
        };
        let tagged = |long: &str| {
            tails.iter().any(|tail| {
                ROOMS.iter().any(|room| {
                    long.len() + tail > *room
                        && parked_stem(long, room.saturating_sub(*tail)) == base
                })
            })
        };
        let mut words = None;
        let mut scenes = stems.iter().filter(|long| {
            tagged(long)
                || (strip_once(long, &|_| false, &|_| false, hint).is_none()
                    && cut_to_this(long)
                    && crate::alike::same_scene(words.get_or_insert_with(|| text(at)), &text(long)))
        });
        match (scenes.next(), scenes.next()) {
            (Some(only), None) if visited.insert(only.as_str()) => at = only,
            _ => {
                at = base;
                break;
            }
        }
    }
    Some(CopyOf {
        source: outer?,
        original: at.to_owned(),
        suffix: suffixes.into_iter().rev().collect(),
    })
}

/// The conflict copy at `path`, judged against the files beside it.
pub fn copy_of_path(path: &Path) -> Option<CopyOf> {
    if path.extension().and_then(|e| e.to_str()) != Some("md") {
        return None;
    }
    let (dir, stem) = (path.parent()?, path.file_stem()?.to_string_lossy());
    copy_of(dir, &stem, &md_stems(dir), provider_of(path))
}

/// The stems of the `.md` files in `dir`, hidden ones left out.
pub fn md_stems(dir: &Path) -> HashSet<String> {
    fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("md"))
                .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().to_string()))
                .filter(|s| !s.starts_with('.'))
                .collect()
        })
        .unwrap_or_default()
}

/// Every conflict copy of the scene at `path`, beside it on disk, with what
/// makes each one a copy.
pub fn copies_of(path: &Path) -> Vec<(PathBuf, CopyOf)> {
    let (Some(dir), Some(stem)) = (path.parent(), path.file_stem()) else {
        return Vec::new();
    };
    let stem = stem.to_string_lossy().to_string();
    let stems = md_stems(dir);
    let hint = provider_of(path);
    let mut out: Vec<(PathBuf, CopyOf)> = stems
        .iter()
        .filter(|s| **s != stem)
        .filter_map(|s| {
            copy_of(dir, s, &stems, hint)
                .filter(|c| c.original == stem)
                .map(|c| (dir.join(format!("{s}.md")), c))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// A conflict copy made here: "<scene> (from <machine>, <when>)", perhaps
/// with a counter after the parentheses.
pub(crate) fn own_copy_stem(stem: &str) -> Option<&str> {
    let (base, tail) = stem.rsplit_once(" (from ")?;
    let tail = tail
        .trim_end_matches(|c: char| c.is_ascii_digit())
        .trim_end();
    // Without the day it's the writer's own name: "Letter (from Ada, June 1944)".
    let when = tail.strip_suffix(')')?.rsplit_once(", ")?.1;
    let day = when.get(..10)?;
    let dated = (day.bytes().enumerate()).all(|(i, b)| match i {
        4 | 7 => b == b'-',
        _ => b.is_ascii_digit(),
    }) && (when[10..].bytes()).all(|b| b.is_ascii_digit() || matches!(b, b' ' | b'-'));
    (!base.is_empty() && dated).then_some(base)
}

/// One layer of copy-naming taken off the end of `stem`, if there is one.
/// `beside` settles the names that could be a title: is this shorter one the
/// original?
fn strip_once<'a>(
    stem: &'a str,
    beside: &dyn Fn(&str) -> bool,
    exists: &dyn Fn(&str) -> bool,
    hint: Option<Source>,
) -> Option<(Source, &'a str)> {
    if let Some(base) = own_copy_stem(stem) {
        return Some((Source::Grimoire, base));
    }
    // Syncthing: "<name>.sync-conflict-20260925-140233-ABCDEFG".
    if let Some(i) = stem.rfind(".sync-conflict-") {
        let rest = &stem[i + ".sync-conflict-".len()..];
        let parts: Vec<&str> = rest.split('-').collect();
        if parts.len() >= 3
            && parts[0].len() == 8
            && parts[0].chars().all(|c| c.is_ascii_digit())
            && parts[1].len() == 6
            && parts[1].chars().all(|c| c.is_ascii_digit())
            && i > 0
        {
            return Some((Source::Syncthing, &stem[..i]));
        }
    }
    // pCloud and Google Drive's bracketed tags.
    for (tag, source) in [
        (" [conflicted]", Source::PCloud),
        ("[conflicted]", Source::PCloud),
        (" [Conflict]", Source::GoogleDrive),
        ("[Conflict]", Source::GoogleDrive),
        (".conflicted", Source::PCloud),
    ] {
        if let Some(base) = stem.strip_suffix(tag).filter(|b| !b.is_empty()) {
            return Some((source, base));
        }
    }
    // Google Drive: "<name>_conf(1)".
    if let Some(i) = stem.rfind("_conf(")
        && stem.ends_with(')')
        && stem[i + 6..stem.len() - 1]
            .chars()
            .all(|c| c.is_ascii_digit())
        && stem.len() > i + 7
        && i > 0
    {
        return Some((Source::GoogleDrive, &stem[..i]));
    }
    // "<name> (…)": the tag inside the last parentheses says who.
    if stem.ends_with(')')
        && let Some(i) = stem.rfind(" (")
        && i > 0
    {
        let base = &stem[..i];
        let inner = &stem[i + 2..stem.len() - 1];
        let lower = inner.to_lowercase();
        if lower.contains("conflicted copy") {
            // Dropbox's shape; Box names the same way in some versions.
            let source = if hint == Some(Source::Box) {
                Source::Box
            } else {
                Source::Dropbox
            };
            return Some((source, base));
        }
        if lower.contains("copie en conflit") {
            return Some((Source::Dropbox, base));
        }
        let plain = lower
            .trim_end_matches(|c: char| c.is_ascii_digit())
            .trim_end();
        if matches!(
            plain,
            "case conflict" | "unicode encoding conflict" | "whitespace conflict"
        ) {
            return Some((Source::Dropbox, base));
        }
        if plain == "conflicted" {
            return Some((Source::PCloud, base));
        }
        // Ambiguous: only beside the original.
        if !inner.is_empty() && inner.chars().all(|c| c.is_ascii_digit()) && beside(base) {
            let source = match hint {
                Some(s @ (Source::Box | Source::GoogleDrive)) => s,
                _ => Source::SyncApp,
            };
            return Some((source, base));
        }
        if inner.contains('@') && !inner.contains(' ') && exists(base) {
            return Some((Source::Box, base));
        }
    }
    // iCloud: "<name> 2", beside the original.
    if let Some(i) = stem.rfind(' ') {
        let n = &stem[i + 1..];
        if !n.is_empty()
            && n.len() <= 3
            && n.chars().all(|c| c.is_ascii_digit())
            && n != "0"
            && n != "1"
            && i > 0
            && beside(&stem[..i])
        {
            return Some((Source::ICloud, &stem[..i]));
        }
    }
    // OneDrive: "<name>-DEVICENAME", beside the original. A device name is
    // how Windows spells a computer: capitals and digits, up to fifteen, so
    // an ordinary title word ("-One") never reads as one.
    for (i, _) in stem.match_indices('-').rev() {
        let device = &stem[i + 1..];
        let looks = (2..=15).contains(&device.len())
            && device
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-')
            && device.chars().any(|c| c.is_ascii_uppercase())
            && !device.starts_with('-')
            && (device.len() >= 5 || device.chars().any(|c| c.is_ascii_digit()));
        if looks && i > 0 && beside(&stem[..i]) {
            return Some((Source::OneDrive, &stem[..i]));
        }
    }
    None
}

/// The shape a parked version has: Grimoire's own "<scene> (from <machine>,
/// <when>).md", or any sync app's conflict copy of a file beside it.
pub fn is_conflict_copy(path: &Path) -> bool {
    copy_of_path(path).is_some()
}

/// Put a parked version away once the writer has settled the conflict: into
/// the book's trash, never deleted. It refuses anything that is not a
/// conflict copy, so a bug in a front end can never ask this to remove a
/// scene. Returns where it went.
pub fn drop_conflict_copy(path: &Path) -> Result<Option<PathBuf>> {
    if !is_conflict_copy(path) {
        anyhow::bail!("{} is not a conflict copy", path.display());
    }
    if !path.exists() {
        return Ok(None);
    }
    let root = path
        .ancestors()
        .skip(1)
        .find(|a| crate::project_files::path(a, crate::project_files::FileKind::Settings).is_file())
        .with_context(|| format!("{} isn't inside a project", path.display()))?;
    crate::project::trash(root, path).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r3_long_copy() {
        let d = tempfile::tempdir().unwrap();
        let start = "a".repeat(250);
        let a = d.path().join(format!("{start}a.md"));
        let b = d.path().join(format!("{start}b.md"));
        fs::write(&a, "red").unwrap();
        fs::write(&b, "blue").unwrap();
        let copy = write_conflict_copy(&a, "green").unwrap();
        assert_eq!(copies_of(&a)[0].0, copy);
        fs::remove_file(a).unwrap();
        assert!(copies_of(&b).is_empty());
    }

    #[test]
    fn r2_the_race_check_also_works_without_exchange() {
        let _guard = drive::that_cant(Cant {
            swap: true,
            ..Default::default()
        });
        review_a_save_between_check_and_publish_survives();
    }

    #[test]
    fn review_a_save_between_check_and_publish_survives() {
        let root = scratch("race-saves");
        let path = root.join("scene.md");
        fs::write(&path, "start").unwrap();
        let seen = Fingerprint::read(&path);
        BEFORE_PUBLISH.with(|cb| cb.set(Some(|p| fs::write(p, "other writing").unwrap())));
        let result = save_guarded(&path, "my writing", seen).unwrap();
        let words: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .flatten()
            .filter_map(|e| fs::read_to_string(e.path()).ok())
            .collect();
        assert!(words.contains(&"other writing".to_owned()));
        assert!(
            words.contains(&"my writing".to_owned())
                || matches!(result, SaveOutcome::Conflict { .. })
        );
    }

    use crate::atomic::drive::{self, Cant, scratch};

    /// What anyone looking at the folder sees, sorted: a sync app, Obsidian,
    /// a second Grimoire.
    fn shown(dir: &Path) -> Vec<String> {
        let mut out: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| !n.starts_with('.'))
            .collect();
        out.sort();
        out
    }

    fn all(dir: &Path) -> usize {
        fs::read_dir(dir).unwrap().count()
    }

    /// Drives that can't trade two files in one step, from the ones that only
    /// miss that (exFAT, SMB) to the ones with no hard links either.
    fn plain_drives() -> [(&'static str, Cant); 3] {
        let cant = Cant::default();
        [
            ("no swap", Cant { swap: true, ..cant }),
            (
                "no claim",
                Cant {
                    swap: true,
                    claim: true,
                    ..cant
                },
            ),
            (
                "no links",
                Cant {
                    swap: true,
                    claim: true,
                    link: true,
                    ..cant
                },
            ),
        ]
    }

    /// Every save used to put the version before it on show as "scene (from
    /// this-computer, …).md" for a moment: long enough for a sync app to
    /// upload it, and it stayed when the power went.
    #[test]
    fn a_save_never_shows_a_second_file() {
        let d = scratch("noshow");
        let f = d.join("scene.md");
        fs::write(&f, "morning").unwrap();
        JUST_SWAPPED.with(|cb| {
            cb.set(Some(|p| {
                assert_eq!(shown(p.parent().unwrap()), ["scene.md"]);
                assert_eq!(fs::read_to_string(p).unwrap(), "evening");
            }))
        });
        let seen = Fingerprint::read(&f);
        assert_eq!(
            save_guarded(&f, "evening", seen).unwrap(),
            SaveOutcome::Written
        );
        assert!(JUST_SWAPPED.with(|cb| cb.take()).is_none(), "it looked");
        assert_eq!(all(&d), 1);
    }

    #[test]
    fn r2_a_hidden_version_is_reported() {
        let d = tempfile::tempdir().unwrap();
        let hidden = d.path().join(".kept");
        fs::write(&hidden, "newer").unwrap();
        let scene = d.path().join("absent").join("scene.md");
        let result = settle_replaced(
            atomic::Replaced::Kept(hidden.clone()),
            &hidden,
            &scene,
            &scene,
            &|_| false,
        );
        assert!(format!("{:#}", result.unwrap_err()).contains(".kept"));
        assert_eq!(fs::read_to_string(hidden).unwrap(), "newer");
    }

    #[test]
    fn a_save_works_on_a_drive_that_cant_swap_files() {
        for (what, cant) in plain_drives() {
            let d = scratch("plain-drive");
            let f = d.join("scene.md");
            let _back = drive::that_cant(cant);
            let mut seen = None;
            for text in ["first", "second", "third"] {
                let out = save_guarded(&f, text, seen).unwrap_or_else(|e| panic!("{what}: {e:#}"));
                assert_eq!(out, SaveOutcome::Written, "{what}");
                assert_eq!(fs::read_to_string(&f).unwrap(), text, "{what}");
                assert_eq!(all(&d), 1, "{what}: {:?}", shown(&d));
                seen = Some(Fingerprint::of(text));
            }
        }
    }

    /// Someone else's save lands between the check and ours, on a drive that
    /// can't swap: their words and ours both survive.
    #[test]
    fn a_race_on_a_plain_drive_keeps_both_versions() {
        for (what, cant) in plain_drives() {
            let d = scratch("plain-race");
            let f = d.join("scene.md");
            fs::write(&f, "start").unwrap();
            let seen = Fingerprint::read(&f);
            let _back = drive::that_cant(cant);
            BEFORE_PUBLISH.with(|cb| cb.set(Some(|p| fs::write(p, "other writing").unwrap())));
            let out =
                save_guarded(&f, "my writing", seen).unwrap_or_else(|e| panic!("{what}: {e:#}"));
            let words: Vec<_> = fs::read_dir(&d)
                .unwrap()
                .flatten()
                .filter_map(|e| fs::read_to_string(e.path()).ok())
                .collect();
            assert!(words.contains(&"other writing".to_owned()), "{what}");
            assert!(
                words.contains(&"my writing".to_owned())
                    || matches!(out, SaveOutcome::Conflict { .. }),
                "{what}"
            );
        }
    }

    /// On a drive that has neither a safe rename nor second names, a new file
    /// is as safe from another program's as anywhere.
    #[test]
    fn a_new_file_on_a_plain_drive_never_replaces_another_programs() {
        fn theirs(to: &Path) {
            fs::write(to, "their words").unwrap();
        }
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("scene.md");
        let _back = drive::that_cant(plain_drives()[2].1);
        drive::when_claimed(theirs);
        assert_eq!(
            save_guarded(&f, "my words", None).unwrap(),
            SaveOutcome::Conflict {
                on_disk: "their words".into()
            }
        );
        assert_eq!(fs::read_to_string(&f).unwrap(), "their words");
        assert_eq!(all(d.path()), 1);

        // My words are set beside it, under the next name when the first is taken as well.
        drive::when_claimed(theirs);
        let copy = write_conflict_copy(&f, "my words").unwrap();
        assert_eq!(fs::read_to_string(&copy).unwrap(), "my words");
        assert_eq!(all(d.path()), 3);

        // The copy of a scene is as open as the scene there too.
        #[cfg(unix)]
        for want in [0o600, 0o644] {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&f, fs::Permissions::from_mode(want)).unwrap();
            let copy = write_conflict_copy(&f, "words").unwrap();
            let mode = fs::metadata(copy).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, want);
        }
        assert_eq!(fs::read_to_string(&f).unwrap(), "their words");
    }

    /// Something else can be at a scene's path by the time it's saved. A pipe
    /// has nothing to read until someone writes to it, which may be never.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_pipe_in_the_place_of_a_scene_holds_nothing_up() {
        fn pipe(at: &Path) {
            let _ = fs::remove_file(at);
            let name = std::ffi::CString::new(at.to_str().unwrap()).unwrap();
            // SAFETY: the name is NUL-terminated.
            assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        }
        /// What `work` comes to, on a thread that can be left behind if it never does.
        fn in_time<T: Send + 'static>(what: &str, work: impl FnOnce() -> T + Send + 'static) -> T {
            let (done, wait) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = done.send(work());
            });
            wait.recv_timeout(std::time::Duration::from_secs(10))
                .unwrap_or_else(|_| panic!("{what}: it waits for the pipe"))
        }
        let cant = Cant::default();
        let mut stuck = Vec::new();
        for (what, cant, first) in [
            ("its rights are copied", cant, true),
            (
                "a drive that can't swap",
                Cant { swap: true, ..cant },
                false,
            ),
            ("another account's", Cant { own: true, ..cant }, false),
        ] {
            let d = tempfile::tempdir().unwrap();
            let f = d.path().join("scene.md");
            fs::write(&f, "morning\n").unwrap();
            let scene = f.clone();
            let saved = std::panic::catch_unwind(|| {
                in_time(what, move || {
                    let _back = drive::that_cant(cant);
                    let seen = Fingerprint::read(&scene);
                    if first {
                        pipe(&scene);
                    }
                    let staged = || {
                        if !first {
                            pipe(&scene);
                        }
                    };
                    publish_guarded(&scene, "evening\n", seen, &staged, &|| {})
                })
            });
            match saved {
                Ok(saved) => {
                    let e = format!("{:#}", saved.unwrap_err());
                    assert!(e.contains("not an ordinary file"), "{what}: {e}");
                    assert_eq!(all(d.path()), 1, "{what}: nothing left beside it");
                }
                Err(_) => stuck.push(what),
            }
        }
        // The words that couldn't be saved can still be set beside it.
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("scene.md");
        pipe(&f);
        let parked = std::panic::catch_unwind(|| {
            in_time("a copy", move || write_conflict_copy(&f, "evening\n"))
        });
        match parked {
            Ok(copy) => assert_eq!(fs::read_to_string(copy.unwrap()).unwrap(), "evening\n"),
            Err(_) => stuck.push("a copy"),
        }
        assert!(stuck.is_empty(), "these wait for ever: {stuck:?}");
    }

    /// A scene's name can leave no room for what a copy adds. The copy has less
    /// of it, and is still that scene's.
    #[test]
    fn a_copy_of_a_scene_with_a_long_name_is_known_as_its_copy() {
        let d = tempfile::tempdir().unwrap();
        // Two that are alike for longer than a copy's name goes.
        let start = "a very long title ".repeat(20);
        let scene = |end: &str| d.path().join(format!("{}{end}.md", &start[..240]));
        let (one, two) = (scene("One"), scene("Two"));
        let harbor = "The ferry left at dawn with nobody on it but the cook, and the gulls went along as far as the bar.";
        let piano = "No word from you. I sold the piano, kept the stool and gave the lamp to the neighbour downstairs.";
        fs::write(&one, harbor).unwrap();
        fs::write(&two, piano).unwrap();
        let mut copies = Vec::new();
        for more in ["Nobody came back.", "They came back at noon."] {
            copies.push(write_conflict_copy(&one, &format!("{harbor} {more}")).unwrap());
        }
        let stem = |p: &Path| p.file_stem().unwrap().to_string_lossy().to_string();
        for copy in &copies {
            assert_eq!(copy_of_path(copy).unwrap().original, stem(&one));
        }
        let mut found: Vec<_> = copies_of(&one).into_iter().map(|c| c.0).collect();
        found.sort();
        copies.sort();
        assert_eq!(found, copies);
        assert!(copies_of(&two).is_empty());

        // With its scene gone, it isn't taken for the other one's.
        fs::remove_file(&one).unwrap();
        assert!(copies_of(&two).is_empty());
        assert!(is_conflict_copy(&copies[0]));
    }

    #[test]
    fn a_scene_with_the_longest_name_saves_and_parks() {
        let d = scratch("longest");
        let f = d.join(format!(
            "{}.md",
            "a very long title ".repeat(20).get(..252).unwrap()
        ));
        fs::write(&f, "theirs").unwrap();
        let seen = Fingerprint::read(&f);
        assert_eq!(
            save_guarded(&f, "mine", seen).unwrap(),
            SaveOutcome::Written
        );
        let a = write_conflict_copy(&f, "parked").unwrap();
        let b = write_conflict_copy(&f, "parked too").unwrap();
        assert_ne!(a, b);
        for (copy, text) in [(&a, "parked"), (&b, "parked too")] {
            assert_eq!(fs::read_to_string(copy).unwrap(), text);
            assert!(is_conflict_copy(copy), "{}", copy.display());
        }
        assert_eq!(all(&d), 3);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn r7c_linked_on_a_drive_without_exchange() {
        let _guard = drive::that_cant(Cant {
            swap: true,
            ..Default::default()
        });
        a_linked_scene_saves_into_the_real_file();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn r7c_link_replaced_during_publication() {
        for swap in [false, true] {
            let _guard = drive::that_cant(Cant {
                swap,
                ..Default::default()
            });
            let d = tempfile::tempdir().unwrap();
            let file = d.path().join("shared.md");
            let link = d.path().join("leaf.md");
            fs::write(&file, "Old").unwrap();
            std::os::unix::fs::symlink(&file, &link).unwrap();
            JUST_SWAPPED.set(Some(|p| {
                fs::remove_file(p).unwrap();
                fs::write(p, "Outside").unwrap();
            }));
            let out = save_guarded(&link, "New", Fingerprint::read(&link)).unwrap();
            assert!(matches!(out, SaveOutcome::Conflict { on_disk } if on_disk == "Outside"));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn r7c_replaced_link_is_a_conflict() {
        for swap in [false, true] {
            let _guard = drive::that_cant(Cant {
                swap,
                ..Default::default()
            });
            let d = tempfile::tempdir().unwrap();
            let file = d.path().join("shared.md");
            let link = d.path().join("leaf.md");
            fs::write(&file, "Old").unwrap();
            std::os::unix::fs::symlink(&file, &link).unwrap();
            let change = || {
                fs::remove_file(&link).unwrap();
                fs::write(&link, "Outside").unwrap();
            };
            let seen = Fingerprint::read(&link);
            let out = publish_guarded(&link, "New", seen, &change, &|| {}).unwrap();
            assert!(matches!(out, SaveOutcome::Conflict { on_disk } if on_disk == "Outside"));
            assert_eq!(fs::read_to_string(file).unwrap(), "Old");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_scene_saves_into_the_real_file() {
        let d = scratch("linked");
        fs::create_dir_all(d.join("shared")).unwrap();
        fs::create_dir_all(d.join("book")).unwrap();
        fs::write(d.join("shared/scene.md"), "old").unwrap();
        let link = d.join("book/scene.md");
        std::os::unix::fs::symlink("../shared/scene.md", &link).unwrap();
        let seen = Fingerprint::read(&link);
        save_guarded(&link, "new", seen).unwrap();
        assert!(link.symlink_metadata().unwrap().is_symlink());
        assert_eq!(
            fs::read_to_string(d.join("shared/scene.md")).unwrap(),
            "new"
        );
        // And a race is parked in the book, where the writer sees it. The scene stays the version
        // nobody had seen. Only Linux puts that one back: elsewhere it's the one that's parked.
        if !cfg!(target_os = "linux") {
            return;
        }
        BEFORE_PUBLISH.with(|cb| cb.set(Some(|p| fs::write(p, "other writing").unwrap())));
        let raced = save_guarded(&link, "newer", Some(Fingerprint::of("new"))).unwrap();
        assert!(matches!(raced, SaveOutcome::Conflict { on_disk } if on_disk == "other writing"));
        assert!(link.symlink_metadata().unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&link).unwrap(), "other writing");
        #[cfg(target_os = "linux")]
        {
            let parked = can_swap() && !drive::cant().swap;
            assert_eq!(shown(&d.join("book")).len(), 1 + usize::from(parked));
        }
        assert_eq!(all(&d.join("shared")), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_of_a_private_scene_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let d = scratch("private");
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        for want in [0o600, 0o640, 0o644] {
            let f = d.join(format!("scene-{want:o}.md"));
            fs::write(&f, "words").unwrap();
            fs::set_permissions(&f, fs::Permissions::from_mode(want)).unwrap();
            let copy = write_conflict_copy(&f, "other words").unwrap();
            assert_eq!(mode(&copy), want, "the copy is as open as the scene");
        }
    }

    #[test]
    fn an_untouched_file_saves() {
        let d = scratch("plain");
        let f = d.join("scene.md");
        fs::write(&f, "morning version\n").unwrap();
        let seen = Fingerprint::read(&f);
        assert_eq!(
            save_guarded(&f, "evening version\n", seen).unwrap(),
            SaveOutcome::Written
        );
        assert_eq!(fs::read_to_string(&f).unwrap(), "evening version\n");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_file_changed_elsewhere_is_never_overwritten() {
        let d = scratch("conflict");
        let f = d.join("scene.md");
        fs::write(&f, "morning version\n").unwrap();
        let seen = Fingerprint::read(&f);

        // the phone saved while this copy was open
        fs::write(&f, "the paragraph written on the sofa\n").unwrap();

        let out = save_guarded(&f, "evening version\n", seen).unwrap();
        assert_eq!(
            out,
            SaveOutcome::Conflict {
                on_disk: "the paragraph written on the sofa\n".into()
            }
        );
        // the sofa's words are still there, untouched
        assert_eq!(
            fs::read_to_string(&f).unwrap(),
            "the paragraph written on the sofa\n"
        );
        fs::remove_dir_all(&d).unwrap();
    }

    /// Whether the drive the tests run on can swap two files. Asked of the system directly, so a
    /// fault in `exchange` fails the tests that need it and doesn't skip them.
    #[cfg(target_os = "linux")]
    fn can_swap() -> bool {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a"), d.path().join("b"));
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        let name = |p: &Path| std::ffi::CString::new(p.to_str().unwrap()).unwrap();
        let (a, b) = (name(&a), name(&b));
        // SAFETY: both pointers are valid NUL-terminated paths for the duration of the syscall.
        let rc = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                a.as_ptr(),
                libc::AT_FDCWD,
                b.as_ptr(),
                libc::RENAME_EXCHANGE,
            )
        };
        if rc != 0 {
            let e = io::Error::last_os_error();
            assert!(atomic::cannot(&e), "{e}");
        }
        rc == 0
    }

    /// What `scene.md` and its folder hold after another program acts between check and save.
    #[cfg(target_os = "linux")]
    fn raced(
        tag: &str,
        before: Option<&str>,
        other: &dyn Fn(&Path),
    ) -> (SaveOutcome, Option<String>, usize) {
        let d = scratch(tag);
        let f = d.join("scene.md");
        if let Some(before) = before {
            fs::write(&f, before).unwrap();
        }
        let seen = Fingerprint::read(&f);
        let out = publish_guarded(&f, "evening version\n", seen, &|| other(&f), &|| {}).unwrap();
        let files = fs::read_dir(&d).unwrap().count();
        let left = fs::read_to_string(&f).ok();
        fs::remove_dir_all(&d).unwrap();
        (out, left, files)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_save_that_lands_during_ours_is_kept_and_reported() {
        let theirs = "the paragraph written on the sofa\n";
        let clash = SaveOutcome::Conflict {
            on_disk: theirs.into(),
        };
        // Replaced the way Drive sync does it, and written in place.
        let replaced = raced("race-replace", Some("morning\n"), &|f| {
            let new = f.with_extension("new");
            fs::write(&new, theirs).unwrap();
            fs::rename(new, f).unwrap();
        });
        // Ours was the scene for an instant, so it is kept beside it. On a drive that can't swap
        // files it never was.
        let files = if can_swap() { 2 } else { 1 };
        assert_eq!(replaced, (clash, Some(theirs.into()), files));
        let in_place = raced("race-write", Some("morning\n"), &|f| {
            fs::write(f, theirs).unwrap()
        });
        assert_eq!(in_place, replaced);
        // A new scene, where nothing was expected.
        // A new scene never took anyone's place.
        let created = raced("race-new", None, &|f| fs::write(f, theirs).unwrap());
        assert_eq!(
            (created.0, created.1, created.2),
            (replaced.0, replaced.1, 1)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn saves_that_land_while_another_goes_back_are_all_kept() {
        use std::cell::Cell;
        // (what happens at each swap, the scene afterwards, the copies beside it)
        type Case = (
            &'static [Option<&'static str>],
            &'static str,
            &'static [&'static str],
        );
        let cases: [Case; 5] = [
            // The same words as ours, but another program's file: it is the newest all the same.
            (
                &[Some("evening version\n")],
                "evening version\n",
                &["theirs\n"],
            ),
            (&[], "theirs\n", &["evening version\n"]),
            // One more save on top of ours: it stays the scene, and theirs is kept beside it.
            (&[Some("newer\n")], "newer\n", &["theirs\n"]),
            (
                &[Some("newer\n"), Some("newest\n")],
                "newest\n",
                &["newer\n"],
            ),
            // Taken away: theirs is what the folder should hold.
            (&[None], "theirs\n", &[]),
        ];
        if !can_swap() {
            return; // nothing is ever put back on such a drive
        }
        for (n, (steps, scene, beside)) in cases.into_iter().enumerate() {
            let d = scratch(&format!("race-back-{n}"));
            let f = d.join("scene.md");
            fs::write(&f, "morning\n").unwrap();
            let seen = Fingerprint::read(&f);
            let at = Cell::new(0);
            let out = publish_guarded(
                &f,
                "evening version\n",
                seen,
                &|| fs::write(&f, "theirs\n").unwrap(),
                &|| match steps.get(at.replace(at.get() + 1)) {
                    Some(Some(text)) => {
                        let new = f.with_extension("new");
                        fs::write(&new, text).unwrap();
                        fs::rename(new, &f).unwrap();
                    }
                    Some(None) => fs::remove_file(&f).unwrap(),
                    None => {}
                },
            )
            .unwrap();
            assert_eq!(
                out,
                SaveOutcome::Conflict {
                    on_disk: scene.into()
                },
                "case {n}"
            );
            let copies: Vec<_> = fs::read_dir(&d)
                .unwrap()
                .map(|e| e.unwrap().path())
                .filter(|p| *p != f)
                .collect();
            assert!(
                copies.iter().all(|p| !crate::atomic::is_temp(p)),
                "case {n}"
            );
            let texts: Vec<_> = copies
                .iter()
                .map(|p| fs::read_to_string(p).unwrap())
                .collect();
            assert_eq!(texts, beside, "case {n}");
            fs::remove_dir_all(&d).unwrap();
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_save_stopped_while_another_goes_back_leaves_every_version_in_sight() {
        if !can_swap() {
            return;
        }
        for stop in 0..2 {
            let d = scratch(&format!("race-stopped-{stop}"));
            let f = d.join("scene.md");
            fs::write(&f, "morning\n").unwrap();
            let seen = Fingerprint::read(&f);
            let round = std::cell::Cell::new(0);
            let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                publish_guarded(
                    &f,
                    "evening version\n",
                    seen,
                    &|| fs::write(&f, "theirs\n").unwrap(),
                    &|| {
                        if round.get() == stop {
                            panic!("the power goes");
                        }
                        round.set(round.get() + 1);
                        fs::write(f.with_extension("new"), "newer\n").unwrap();
                        fs::rename(f.with_extension("new"), &f).unwrap();
                    },
                )
            }));
            assert!(stopped.is_err());
            let visible: Vec<_> = fs::read_dir(&d)
                .unwrap()
                .map(|e| e.unwrap().path())
                .filter(|p| !p.file_name().unwrap().to_str().unwrap().starts_with('.'))
                .map(|p| fs::read_to_string(p).unwrap())
                .collect();
            assert!(visible.contains(&"theirs\n".to_string()), "{visible:?}");
            assert_eq!(visible.contains(&"newer\n".to_string()), stop == 1);
            fs::remove_dir_all(&d).unwrap();
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_pipe_put_in_place_of_a_scene_is_put_back_and_never_waited_for() {
        use std::os::unix::fs::FileTypeExt;
        if !can_swap() {
            return;
        }
        let d = scratch("race-pipe");
        let f = d.join("scene.md");
        fs::write(&f, "morning\n").unwrap();
        let seen = Fingerprint::read(&f);
        let pipe = || {
            fs::remove_file(&f).unwrap();
            let name = std::ffi::CString::new(f.to_str().unwrap()).unwrap();
            // SAFETY: the name is NUL-terminated.
            assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        };
        let saved = publish_guarded(&f, "evening\n", seen, &pipe, &|| {});
        assert!(
            matches!(saved, Ok(SaveOutcome::Conflict { .. })),
            "{saved:?}"
        );
        assert!(f.symlink_metadata().unwrap().file_type().is_fifo());
        assert!(matches!(probe(&f), Probe::Unreadable(_)));
        assert_eq!(Fingerprint::read(&f), None);
        let kept = fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| *p != f)
            .unwrap();
        assert_eq!(fs::read_to_string(kept).unwrap(), "evening\n");
        fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_version_that_cannot_be_put_back_is_an_error_that_names_it() {
        use std::os::unix::fs::PermissionsExt;
        if !can_swap() {
            return;
        }
        let d = scratch("race-read-only");
        let f = d.join("scene.md");
        fs::write(&f, "morning\n").unwrap();
        let seen = Fingerprint::read(&f);
        let lock = |mode| fs::set_permissions(&d, fs::Permissions::from_mode(mode)).unwrap();
        let result = publish_guarded(
            &f,
            "evening version\n",
            seen,
            &|| fs::write(&f, "theirs\n").unwrap(),
            &|| lock(0o555),
        );
        lock(0o755);
        let error = format!("{:#}", result.unwrap_err());
        assert!(error.contains("couldn't be put back"), "{error}");
        let kept = fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| fs::read_to_string(p).unwrap() == "theirs\n")
            .unwrap();
        assert!(error.contains(kept.to_str().unwrap()), "{error}");
        assert_eq!(fs::read_to_string(&f).unwrap(), "evening version\n");
        fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_window_that_owns_a_sprint_does_not_hold_up_saves_at_the_top() {
        let d = scratch("race-root-lock");
        fs::create_dir(d.join(".grimoire")).unwrap();
        let f = d.join("project.toml");
        fs::write(&f, "a = 1\n").unwrap();
        let sprint = fs::File::open(&d).unwrap();
        sprint.lock().unwrap();
        // Held up by the sprint, it would give up and say Busy: the sprint is never let go here.
        let turn = swap_turn(&f);
        assert!(matches!(turn, SwapTurn::Held(_)));
        fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_program_that_never_stops_saving_is_reported() {
        if !can_swap() {
            return;
        }
        let d = scratch("race-endless");
        let f = d.join("scene.md");
        fs::write(&f, "morning\n").unwrap();
        let seen = Fingerprint::read(&f);
        let saves = std::cell::Cell::new(0);
        let save = || {
            saves.set(saves.get() + 1);
            let new = f.with_extension("new");
            fs::write(&new, format!("save {}\n", saves.get())).unwrap();
            fs::rename(new, &f).unwrap();
        };
        let error = publish_guarded(&f, "evening version\n", seen, &save, &save).unwrap_err();
        assert!(format!("{error:#}").contains("keeps saving"), "{error:#}");
        // Its newest words are in the file the message names.
        let newest = format!("save {}\n", saves.get());
        let kept = fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| fs::read_to_string(p).unwrap() == newest)
            .unwrap();
        assert!(format!("{error:#}").contains(kept.to_str().unwrap()));
        fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_program_that_opened_our_version_in_that_instant_loses_nothing() {
        use std::cell::RefCell;
        use std::io::Write;
        if !can_swap() {
            return;
        }
        let d = scratch("race-open");
        let f = d.join("scene.md");
        fs::write(&f, "morning\n").unwrap();
        let seen = Fingerprint::read(&f);
        let opened = RefCell::new(None);
        publish_guarded(
            &f,
            "evening version\n",
            seen,
            &|| fs::write(&f, "theirs\n").unwrap(),
            &|| {
                // Drive sync has to wait its turn.
                let folder = fs::File::open(&d).unwrap();
                assert!(matches!(
                    folder.try_lock(),
                    Err(fs::TryLockError::WouldBlock)
                ));
                let file = fs::OpenOptions::new().append(true).open(&f).unwrap();
                opened.borrow_mut().get_or_insert(file);
            },
        )
        .unwrap();
        assert!(fs::File::open(&d).unwrap().try_lock().is_ok());
        // It writes long after the clash is settled.
        let mut file = opened.into_inner().unwrap();
        file.write_all(b"and one line more\n").unwrap();
        drop(file);
        let texts: Vec<_> = fs::read_dir(&d)
            .unwrap()
            .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
            .collect();
        assert_eq!(fs::read_to_string(&f).unwrap(), "theirs\n");
        assert!(
            texts.contains(&"evening version\nand one line more\n".to_string()),
            "{texts:?}"
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_scene_deleted_during_our_save_is_not_brought_back() {
        let gone = raced("race-delete", Some("morning\n"), &|f| {
            fs::remove_file(f).unwrap()
        });
        let nothing = SaveOutcome::Conflict {
            on_disk: String::new(),
        };
        assert_eq!(gone, (nothing, None, 0));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_undisturbed_save_leaves_nothing_behind() {
        let saved = Some("evening version\n".to_string());
        for before in [Some("morning\n"), None] {
            let quiet = raced("race-quiet", before, &|_| {});
            assert_eq!(quiet, (SaveOutcome::Written, saved.clone(), 1));
        }
    }

    #[test]
    fn an_edit_of_the_same_length_is_still_caught() {
        let d = scratch("samelen");
        let f = d.join("scene.md");
        fs::write(&f, "cat\n").unwrap();
        let seen = Fingerprint::read(&f);
        fs::write(&f, "dog\n").unwrap(); // same byte count, different words
        assert!(matches!(
            save_guarded(&f, "owl\n", seen).unwrap(),
            SaveOutcome::Conflict { .. }
        ));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_scene_that_is_new_on_disk_writes_and_a_surprise_file_does_not() {
        let d = scratch("new");
        let f = d.join("new-scene.md");
        assert_eq!(
            save_guarded(&f, "first words\n", None).unwrap(),
            SaveOutcome::Written
        );

        let g = d.join("already-there.md");
        fs::write(&g, "someone else got here first\n").unwrap();
        assert!(matches!(
            save_guarded(&g, "first words\n", None).unwrap(),
            SaveOutcome::Conflict { .. }
        ));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn two_clashes_in_one_minute_park_two_copies() {
        let d = scratch("twice");
        let f = d.join("Gravel.md");
        fs::write(&f, "theirs\n").unwrap();
        let a = write_conflict_copy(&f, "first parked\n").unwrap();
        let b = write_conflict_copy(&f, "second parked\n").unwrap();
        assert_ne!(a, b);
        assert_eq!(fs::read_to_string(&a).unwrap(), "first parked\n");
        assert_eq!(fs::read_to_string(&b).unwrap(), "second parked\n");
        assert!(is_conflict_copy(&a) && is_conflict_copy(&b));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_file_that_is_not_utf8_still_has_a_fingerprint() {
        let d = scratch("latin1");
        let f = d.join("note.md");
        fs::write(&f, b"caf\xe9\n").unwrap();
        let fp = Fingerprint::read(&f).expect("bytes, not text");
        assert_eq!(fp, Fingerprint::of_bytes(b"caf\xe9\n"));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_losing_version_is_kept_beside_the_scene() {
        let d = scratch("copy");
        let f = d.join("The Crossing.md");
        fs::write(&f, "what the phone wrote\n").unwrap();
        let copy = write_conflict_copy(&f, "what this machine had\n").unwrap();
        assert_eq!(
            fs::read_to_string(&copy).unwrap(),
            "what this machine had\n"
        );
        assert_eq!(fs::read_to_string(&f).unwrap(), "what the phone wrote\n");
        let name = copy.file_name().unwrap().to_string_lossy().to_string();
        assert!(name.starts_with("The Crossing (from "), "{name}");
        assert!(name.ends_with(".md"), "{name}");
        fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn rc36_maj_c_002() {
        use std::sync::Arc;
        let dir = std::env::temp_dir().join(format!("grimoire-sync-race-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let scene_dir = dir.join("manuscript/01-Chapter");
        let trash_dir = crate::project::trash_dir(&dir);
        fs::create_dir_all(&scene_dir).unwrap();
        let scene = scene_dir.join("01-Scene.md");
        fs::write(
            &scene,
            "Base scene.
",
        )
        .unwrap();

        // Rendezvous with cancellation and timeout so a staging failure in one
        // worker releases the other instead of deadlocking the test.
        struct Rendezvous {
            state: std::sync::Mutex<(usize, bool)>,
            cv: std::sync::Condvar,
        }
        impl Rendezvous {
            fn new() -> Self {
                Self {
                    state: std::sync::Mutex::new((0, false)),
                    cv: std::sync::Condvar::new(),
                }
            }
            fn wait(&self) {
                let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                guard.0 += 1;
                if guard.0 >= 2 {
                    self.cv.notify_all();
                    return;
                }
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
                while guard.0 < 2 && !guard.1 {
                    let Some(rem) = deadline.checked_duration_since(std::time::Instant::now())
                    else {
                        // Without both writers here the race never ran: fail
                        // rather than let one publish alone and pass.
                        panic!("rendezvous timed out before both writers reached the pick");
                    };
                    let (g, _) = self
                        .cv
                        .wait_timeout(guard, rem)
                        .unwrap_or_else(|e| e.into_inner());
                    guard = g;
                }
            }
            fn cancel(&self) {
                let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                guard.1 = true;
                self.cv.notify_all();
            }
        }

        // 1. Concurrent conflict copies in the scene folder.
        let barrier = Arc::new(Rendezvous::new());
        let (b1, b2) = (Arc::clone(&barrier), Arc::clone(&barrier));
        let (d1, d2) = (scene_dir.clone(), scene_dir.clone());
        let (s1, s2) = (scene.clone(), scene.clone());
        let t1 = std::thread::spawn(move || {
            let res = park_with(&d1, &s1, "Draft Alpha.\n", "2026-09-17 15-04", &|_| {
                b1.wait();
            });
            if res.is_err() {
                b1.cancel();
            }
            res.unwrap()
        });
        let t2 = std::thread::spawn(move || {
            let res = park_with(&d2, &s2, "Draft Beta.\n", "2026-09-17 15-04", &|_| {
                b2.wait();
            });
            if res.is_err() {
                b2.cancel();
            }
            res.unwrap()
        });
        let p1 = t1.join().unwrap();
        let p2 = t2.join().unwrap();
        assert_ne!(
            p1, p2,
            "concurrent callers must not overwrite the same conflict copy"
        );
        let mut contents = vec![
            fs::read_to_string(&p1).unwrap(),
            fs::read_to_string(&p2).unwrap(),
        ];
        contents.sort();
        assert_eq!(
            contents,
            vec![
                "Draft Alpha.
",
                "Draft Beta.
"
            ]
        );
        assert!(copy_of_path(&p1).is_some());
        assert!(copy_of_path(&p2).is_some());

        // 2. Same invariant in Trash for a deleted original.
        fs::remove_file(&scene).unwrap();
        let barrier = Arc::new(Rendezvous::new());
        let (b1, b2) = (Arc::clone(&barrier), Arc::clone(&barrier));
        let (d1, d2) = (trash_dir.clone(), trash_dir.clone());
        let (s1, s2) = (scene.clone(), scene.clone());
        let t1 = std::thread::spawn(move || {
            let res = park_with(&d1, &s1, "Deleted Alpha.\n", "2026-09-17 15-04", &|_| {
                b1.wait();
            });
            if res.is_err() {
                b1.cancel();
            }
            res.unwrap()
        });
        let t2 = std::thread::spawn(move || {
            let res = park_with(&d2, &s2, "Deleted Beta.\n", "2026-09-17 15-04", &|_| {
                b2.wait();
            });
            if res.is_err() {
                b2.cancel();
            }
            res.unwrap()
        });
        let tp1 = t1.join().unwrap();
        let tp2 = t2.join().unwrap();
        assert_ne!(tp1, tp2, "concurrent Trash parks must get distinct names");
        let mut tcontents = vec![
            fs::read_to_string(&tp1).unwrap(),
            fs::read_to_string(&tp2).unwrap(),
        ];
        tcontents.sort();
        assert_eq!(
            tcontents,
            vec![
                "Deleted Alpha.
",
                "Deleted Beta.
"
            ]
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rollback_guarded_restores_matching_and_skips_changed() {
        let d = scratch("rollback-guarded");
        let f = d.join("scene.md");
        fs::write(&f, "merged\n").unwrap();
        let merged_fp = Fingerprint::of("merged\n");

        // Matching expected fingerprint restores on filesystems supporting
        // atomic exchange, or leaves the merged scene untouched otherwise.
        match rollback_guarded(&f, "ours\n", merged_fp).unwrap() {
            RollbackOutcome::Restored { kept } => {
                assert_eq!(fs::read_to_string(&f).unwrap(), "ours\n");
                // The exchanged-out merge is kept, never deleted.
                assert_eq!(fs::read_to_string(&kept).unwrap(), "merged\n");
            }
            RollbackOutcome::Unchanged { on_disk } => {
                assert_eq!(on_disk, "merged\n");
                assert_eq!(fs::read_to_string(&f).unwrap(), "merged\n");
            }
            RollbackOutcome::ExchangedWithConflict { .. } => {
                panic!("matching expected fingerprint must not report conflict");
            }
        }

        // Mismatched fingerprint leaves the live scene untouched.
        fs::write(&f, "outside edit\n").unwrap();
        assert_eq!(
            rollback_guarded(&f, "ours\n", merged_fp).unwrap(),
            RollbackOutcome::Unchanged {
                on_disk: "outside edit\n".into(),
            }
        );
        assert_eq!(fs::read_to_string(&f).unwrap(), "outside edit\n");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rollback_exchange_preserves_concurrent_outside_edit() {
        let d = scratch("rollback-exchange");
        let f = d.join("scene.md");
        fs::write(&f, "outside edit during race\n").unwrap();
        use std::os::unix::fs::MetadataExt;
        let orig_ino = fs::metadata(&f).unwrap().ino();
        let stale_expected = Fingerprint::of("merged\n");

        match rollback_exchange(&f, "ours\n", stale_expected).unwrap() {
            RollbackOutcome::ExchangedWithConflict { preserved } => {
                assert_eq!(
                    fs::metadata(&preserved).unwrap().ino(),
                    orig_ino,
                    "exchanged-out inode must be preserved directly, not copied"
                );
                assert_eq!(
                    fs::read_to_string(&preserved).unwrap(),
                    "outside edit during race\n"
                );
                assert_eq!(fs::read_to_string(&f).unwrap(), "ours\n");
            }
            RollbackOutcome::Unchanged { on_disk } => {
                // Filesystem without RENAME_EXCHANGE must leave live scene intact.
                assert_eq!(on_disk, "outside edit during race\n");
                assert_eq!(
                    fs::read_to_string(&f).unwrap(),
                    "outside edit during race\n"
                );
            }
            RollbackOutcome::Restored { .. } => panic!("stale expected must never report Restored"),
        }
    }
}
