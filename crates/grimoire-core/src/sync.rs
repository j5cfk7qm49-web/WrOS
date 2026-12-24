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

#[cfg(not(target_os = "linux"))]
use crate::project::write_atomic;
use anyhow::{Context, Result};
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat {
    pub len: u64,
    pub modified: Option<SystemTime>,
}

impl Stat {
    pub fn of(path: &Path) -> Option<Stat> {
        let m = fs::metadata(path).ok()?;
        m.is_file().then(|| Stat {
            len: m.len(),
            modified: m.modified().ok(),
        })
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

/// Open an ordinary file. Another program can put something else at the same path, and a pipe would
/// wait for ever for someone to write to it.
fn open_ordinary(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not an ordinary file",
        ));
    }
    Ok(file)
}

fn read_ordinary(path: &Path) -> io::Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    open_ordinary(path)?.read_to_end(&mut bytes)?;
    Ok(bytes)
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
    if now != seen {
        let on_disk = fs::read_to_string(path).unwrap_or_default();
        return Ok(SaveOutcome::Conflict { on_disk });
    }
    publish_guarded(path, text, seen, &|| {}, &|| {})
}

/// Swap two files in one step, so that neither is ever missing or lost.
#[cfg(target_os = "linux")]
fn exchange(a: &Path, b: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let name = |p: &Path| {
        CString::new(p.as_os_str().as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "nul in path"))
    };
    let (a, b) = (name(a)?, name(b)?);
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
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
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

/// This drive has no such operation, as opposed to the operation failing.
#[cfg(target_os = "linux")]
fn unsupported(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(libc::ENOSYS | libc::EINVAL | libc::EOPNOTSUPP)
    )
}

/// Put `text` at `path`, whose bytes matched `seen` a moment ago. Writing and flushing the new
/// text takes long enough for Drive sync or another program to save there too, so the check is
/// made again on whatever the new text replaced. If that was something unseen, it is put
/// straight back and reported as the conflict it is. `staged` runs once the text is on disk and
/// before it takes its place, and `swapped` before a replaced version goes back; tests use them
/// to be the other program.
#[cfg(target_os = "linux")]
fn publish_guarded(
    path: &Path,
    text: &str,
    seen: Option<Fingerprint>,
    staged: &dyn Fn(),
    swapped: &dyn Fn(),
) -> Result<SaveOutcome> {
    let replace = |tmp: &Path| -> Result<SaveOutcome> {
        fs::rename(tmp, path).with_context(|| format!("replacing {}", path.display()))?;
        crate::atomic::sync_parent(path);
        Ok(SaveOutcome::Written)
    };
    let conflict = || {
        let on_disk = read_ordinary(path).ok();
        Ok(SaveOutcome::Conflict {
            on_disk: on_disk
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .unwrap_or_default(),
        })
    };
    let tmp = crate::atomic::stage(path, text.as_bytes())?;
    let _turn = swap_turn(path);
    staged();
    let Some(seen) = seen else {
        // Nothing was there. Anything that is now belongs to someone else.
        return match publish_no_clobber(&tmp, path) {
            Ok(()) => {
                crate::atomic::sync_parent(path);
                Ok(SaveOutcome::Written)
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                let _ = fs::remove_file(&tmp);
                conflict()
            }
            // No way to refuse an existing file here: look once more, then write as before.
            Err(_) if fs::symlink_metadata(path).is_ok() => {
                let _ = fs::remove_file(&tmp);
                conflict()
            }
            Err(_) => replace(&tmp).inspect_err(|_| {
                let _ = fs::remove_file(&tmp);
            }),
        };
    };
    let ours = held(&tmp);
    match exchange(&tmp, path) {
        Ok(()) => {}
        Err(e) if unsupported(&e) => {
            // Look once more, then write as before.
            if Fingerprint::read(path) != Some(seen) {
                let _ = fs::remove_file(&tmp);
                return conflict();
            }
            return replace(&tmp).inspect_err(|_| {
                let _ = fs::remove_file(&tmp);
            });
        }
        // Deleted or moved since the first look.
        Err(e) if e.kind() == io::ErrorKind::NotFound && tmp.exists() => {
            let _ = fs::remove_file(&tmp);
            return conflict();
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            return Err(e).with_context(|| format!("replacing {}", path.display()));
        }
    }
    // The new text is in place and `tmp` holds what it replaced.
    if matches!(probe(&tmp), Probe::Bytes(b) if Fingerprint::of_bytes(&b) == seen) {
        let _ = fs::remove_file(&tmp);
        crate::atomic::sync_parent(path);
        return Ok(SaveOutcome::Written);
    }
    // Someone else's version came out, so nothing here may be reported as saved.
    let settled = put_back(&tmp, path, ours, swapped);
    crate::atomic::sync_parent(path);
    settled?;
    conflict()
}

/// `tmp` holds a version that `ours` replaced at `path` before anyone had seen it. Put it back. A
/// program that saves on top meanwhile has seen what it replaced, so its version is the newest
/// and stays the scene. Whatever ends up in `tmp` gets a name beside the scene, even `ours`: it was
/// the scene for an instant, and a program that opened it then may still write to it.
/// `swapped` runs before each swap; tests use it to be the other program.
#[cfg(target_os = "linux")]
fn put_back(tmp: &Path, path: &Path, ours: Option<Held>, swapped: &dyn Fn()) -> Result<()> {
    // It gets its name before anything else, and whatever comes out of the scene takes that name
    // in turn. If this stops anywhere, each version is where the writer can see it.
    let hidden = tmp;
    let tmp = &preserve_exchanged_inode(hidden, path);
    let mut placed = ours;
    let mut settled = false;
    let mut failed = None;
    // Each round but the first is another save landing within an instant of the last.
    for _ in 0..8 {
        swapped();
        let putting = held(tmp);
        if let Err(e) = exchange(tmp, path) {
            // The scene was taken away, so its name is free.
            if publish_no_clobber(tmp, path).is_ok() {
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
    crate::atomic::sync_parent(path);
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
    let mut file = open_ordinary(path).ok()?;
    let info = file.metadata().ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some((info.dev(), info.ino(), bytes))
}

#[cfg(not(target_os = "linux"))]
fn publish_guarded(
    path: &Path,
    text: &str,
    _seen: Option<Fingerprint>,
    _staged: &dyn Fn(),
    _swapped: &dyn Fn(),
) -> Result<SaveOutcome> {
    write_atomic(path, text)?;
    Ok(SaveOutcome::Written)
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
        let on_disk = fs::read_to_string(path).unwrap_or_default();
        return Ok(RollbackOutcome::Unchanged { on_disk });
    }
    rollback_exchange(path, text, expected)
}

#[cfg(target_os = "linux")]
fn rollback_exchange(path: &Path, text: &str, expected: Fingerprint) -> Result<RollbackOutcome> {
    use std::ffi::CString;
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "scene.md".into());
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(
        ".{name}.grimoire-rollback-{}-{n}",
        std::process::id()
    ));
    {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .with_context(|| format!("creating rollback temp file {}", tmp.display()))?;
        f.write_all(text.as_bytes())
            .with_context(|| format!("writing rollback temp file {}", tmp.display()))?;
        f.sync_all()
            .with_context(|| format!("syncing rollback temp file {}", tmp.display()))?;
    }

    let from = CString::new(tmp.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "nul in path"))?;
    let to = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "nul in path"))?;
    // SAFETY: both pointers are valid NUL-terminated paths for the duration of the syscall.
    let rc = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    };
    if rc != 0 {
        let err = io::Error::last_os_error();
        let _ = fs::remove_file(&tmp);
        if matches!(
            err.raw_os_error(),
            Some(libc::ENOSYS | libc::EINVAL | libc::EOPNOTSUPP)
        ) {
            let on_disk = fs::read_to_string(path).unwrap_or_default();
            return Ok(RollbackOutcome::Unchanged { on_disk });
        }
        return Err(err)
            .with_context(|| format!("exchanging rollback file for {}", path.display()));
    }

    // Make the swapped names durable before reporting the rollback, as the
    // conflict-copy publish does.
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    let prev =
        fs::read(&tmp).with_context(|| format!("verifying exchanged file {}", tmp.display()))?;
    // Never delete or copy-then-delete the exchanged-out inode: an outside
    // writer may still hold an open descriptor to it. Move the inode itself
    // under a no-clobber conflict-copy name beside the scene.
    let preserved = preserve_exchanged_inode(&tmp, path);
    if Fingerprint::of_bytes(&prev) == expected {
        return Ok(RollbackOutcome::Restored { kept: preserved });
    }

    Ok(RollbackOutcome::ExchangedWithConflict { preserved })
}

#[cfg(target_os = "linux")]
fn preserve_exchanged_inode(tmp: &Path, scene: &Path) -> PathBuf {
    let dir = scene.parent().unwrap_or(Path::new("."));
    let stem = scene
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "scene".into());
    let ext = scene
        .extension()
        .map(|e| e.to_string_lossy().to_string())
        .unwrap_or_else(|| "md".into());
    let machine = crate::resume::machine_name();
    let when = chrono::Local::now().format("%Y-%m-%d %H-%M").to_string();
    let base = format!("{stem} (from {machine}, {when})");
    let mut n = 1usize;
    while n < 1000 {
        let name = if n == 1 {
            format!("{base}.{ext}")
        } else {
            format!("{base} {n}.{ext}")
        };
        let dest = dir.join(name);
        match publish_no_clobber(tmp, &dest) {
            Ok(()) => {
                if let Ok(d) = fs::File::open(dir) {
                    let _ = d.sync_all();
                }
                return dest;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                n += 1;
            }
            Err(_) => {
                // Keep the exchanged inode at `tmp` rather than deleting it.
                return tmp.to_path_buf();
            }
        }
    }
    tmp.to_path_buf()
}

#[cfg(not(target_os = "linux"))]
fn rollback_exchange(path: &Path, _text: &str, _expected: Fingerprint) -> Result<RollbackOutcome> {
    let on_disk = fs::read_to_string(path).unwrap_or_default();
    Ok(RollbackOutcome::Unchanged { on_disk })
}

/// Keep the losing version rather than discarding it: write it beside the
/// scene as "The Crossing (from bazzite, 2026-09-17 15-04).md". A writer can
/// open both in Grimoire and merge by hand — nothing is ever thrown away for
/// them.
pub fn write_conflict_copy(path: &Path, text: &str) -> Result<PathBuf> {
    let dir = path.parent().unwrap_or(Path::new("."));
    park(dir, path, text)
}

/// Write `text` into `dir` under the conflict-copy name for `scene`. Two
/// clashes in the same minute get "… 2", "… 3": a parked version must never
/// land on top of another one.
fn park(dir: &Path, scene: &Path, text: &str) -> Result<PathBuf> {
    let when = chrono::Local::now().format("%Y-%m-%d %H-%M").to_string();
    park_with(dir, scene, text, &when, &|_| {})
}

fn park_with(
    dir: &Path,
    scene: &Path,
    text: &str,
    when: &str,
    after_pick: &dyn Fn(&Path),
) -> Result<PathBuf> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TMP: AtomicU64 = AtomicU64::new(0);

    let stem = scene
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "scene".into());
    let ext = scene
        .extension()
        .map(|e| e.to_string_lossy().to_string())
        .unwrap_or_else(|| "md".into());
    let machine = crate::resume::machine_name();
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let base = format!("{stem} (from {machine}, {when})");

    // Stage the full, synced bytes in a private sibling that sync clients ignore.
    let seed = dir.join(format!("{base}.{ext}"));
    let mut tmp = crate::atomic::temp_path(&seed);
    let mut f = loop {
        match fs::File::create_new(&tmp) {
            Ok(file) => break file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                let base_tmp = crate::atomic::temp_path(&seed);
                let name = base_tmp.file_name().unwrap_or_default().to_string_lossy();
                tmp = base_tmp.with_file_name(format!(
                    "{}.{}.tmp",
                    name.trim_end_matches(".tmp"),
                    NEXT_TMP.fetch_add(1, Ordering::Relaxed)
                ));
            }
            Err(e) => {
                return Err(e)
                    .with_context(|| format!("creating conflict copy in {}", dir.display()));
            }
        }
    };
    let written = (|| -> io::Result<()> {
        f.write_all(text.as_bytes())?;
        f.sync_all()
    })();
    drop(f);
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("writing conflict copy in {}", dir.display()));
    }

    let mut n = 1usize;
    loop {
        let copy = if n == 1 {
            dir.join(format!("{base}.{ext}"))
        } else {
            dir.join(format!("{base} {n}.{ext}"))
        };
        if n == 1 {
            after_pick(&copy);
        }
        let mut last_err = None;
        let mut already_exists = false;
        for pause in [0u64, 10, 25, 50, 100] {
            if pause > 0 {
                std::thread::sleep(std::time::Duration::from_millis(pause));
            }
            match publish_no_clobber(&tmp, &copy) {
                Ok(()) => {
                    #[cfg(unix)]
                    if let Ok(d) = fs::File::open(dir) {
                        let _ = d.sync_all();
                    }
                    return Ok(copy);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    already_exists = true;
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound && !tmp.exists() => {
                    last_err = Some(e);
                    break;
                }
                Err(e) => {
                    last_err = Some(e);
                }
            }
        }
        if already_exists {
            n += 1;
            continue;
        }
        let _ = fs::remove_file(&tmp);
        let e =
            last_err.unwrap_or_else(|| io::Error::other("conflict copy could not be published"));
        return Err(e).with_context(|| format!("publishing conflict copy {}", copy.display()));
    }
}

/// Publish a fully written private sibling `tmp` to `dest` without replacing
/// any existing file. Retrying on `AlreadyExists` lets concurrent callers land
/// under distinct names even where hard links are unavailable.
pub(crate) fn publish_no_clobber(tmp: &Path, dest: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let from = CString::new(tmp.as_os_str().as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "nul in path"))?;
        let to = CString::new(dest.as_os_str().as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "nul in path"))?;
        // SAFETY: both pointers are valid NUL-terminated paths for the duration of the syscall.
        let rc = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if rc == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EEXIST) {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, err));
        }
        if !matches!(
            err.raw_os_error(),
            Some(libc::ENOSYS | libc::EINVAL | libc::EOPNOTSUPP)
        ) {
            return Err(err);
        }
    }
    fs::hard_link(tmp, dest)?;
    let _ = fs::remove_file(tmp);
    Ok(())
}

/// A scene that vanished from disk (deleted or moved by something else) while
/// this session still had unsaved words in it. Writing them back to the old
/// path would resurrect a file someone meant to remove, so they go to the
/// book's trash instead, under the conflict-copy name: on screen, and nothing
/// lost.
pub fn park_in_trash(root: &Path, scene: &Path, text: &str) -> Result<PathBuf> {
    park(&crate::project::trash_dir(root), scene, text)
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

/// Is the file stem `stem` a conflict copy, and of what? `has` says whether
/// a sibling `.md` with a given stem exists. The names that could be an
/// ordinary title — "Part (1)", "Draft 2", "Notes-NYC2" — only count when the
/// file they'd be a copy of is right there beside them; the unmistakable
/// ones ("… conflicted copy …", ".sync-conflict-…") always do. A copy of a
/// copy resolves to the first original. `hint` is [`provider_of`] the book.
pub fn copy_of(stem: &str, has: &dyn Fn(&str) -> bool, hint: Option<Source>) -> Option<CopyOf> {
    let mut base = stem;
    let mut outer = None;
    while let Some((source, shorter)) = strip_once(base, has, hint) {
        outer.get_or_insert(source);
        base = shorter;
    }
    let source = outer?;
    Some(CopyOf {
        source,
        original: base.to_string(),
        suffix: stem[base.len()..].to_string(),
    })
}

/// The conflict copy at `path`, judged against the files beside it.
pub fn copy_of_path(path: &Path) -> Option<CopyOf> {
    if path.extension().and_then(|e| e.to_str()) != Some("md") {
        return None;
    }
    let stem = path.file_stem()?.to_string_lossy().to_string();
    let stems = md_stems(path.parent()?);
    copy_of(&stem, &|s| stems.contains(s), provider_of(path))
}

/// The stems of the `.md` files in `dir`, hidden ones left out.
pub fn md_stems(dir: &Path) -> std::collections::HashSet<String> {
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
            copy_of(s, &|x| stems.contains(x), hint)
                .filter(|c| c.original == stem)
                .map(|c| (dir.join(format!("{s}.md")), c))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// One layer of copy-naming taken off the end of `stem`, if there is one.
fn strip_once<'a>(
    stem: &'a str,
    has: &dyn Fn(&str) -> bool,
    hint: Option<Source>,
) -> Option<(Source, &'a str)> {
    // Grimoire's own: "<scene> (from <machine>, <when>)", maybe " 2" after.
    if let Some(i) = stem.rfind(" (from ") {
        let tail = stem[i + 7..].trim_end_matches(|c: char| c.is_ascii_digit());
        let tail = tail.trim_end();
        if tail.ends_with(')') && tail.contains(", ") && i > 0 {
            return Some((Source::Grimoire, &stem[..i]));
        }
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
        if !inner.is_empty() && inner.chars().all(|c| c.is_ascii_digit()) && has(base) {
            let source = match hint {
                Some(s @ (Source::Box | Source::GoogleDrive)) => s,
                _ => Source::SyncApp,
            };
            return Some((source, base));
        }
        if inner.contains('@') && !inner.contains(' ') && has(base) {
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
            && has(&stem[..i])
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
        if looks && i > 0 && has(&stem[..i]) {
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

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("grimoire-sync-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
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
            assert!(unsupported(&e), "{e}");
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
        let start = std::time::Instant::now();
        let turn = swap_turn(&f);
        assert!(matches!(turn, SwapTurn::Held(_)));
        assert!(start.elapsed().as_millis() < 500);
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
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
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
        assert!(
            copy_of(
                &p1.file_stem().unwrap().to_string_lossy(),
                &|s| s == "01-Scene",
                None
            )
            .is_some()
        );
        assert!(
            copy_of(
                &p2.file_stem().unwrap().to_string_lossy(),
                &|s| s == "01-Scene",
                None
            )
            .is_some()
        );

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
        let d = std::env::temp_dir().join(format!(
            "wros-r264i-rollback-guarded-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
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
        let d = std::env::temp_dir().join(format!(
            "wros-r264i-rollback-exchange-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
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
