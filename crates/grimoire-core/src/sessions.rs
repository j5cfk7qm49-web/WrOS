//! Session history: every writing session saved as a git commit whose message
//! reads like a line in a diary — "Tuesday evening · Act Two · 1,240 words" —
//! and pushed off-site when the book has a remote.
//!
//! Git is driven through its command-line tool rather than a library. That
//! keeps the binary lean, and it keeps the promise that the book is plain
//! files: the history is an ordinary repository any git client can open.
//!
//! The repository lives outside the book, in this machine's data folder
//! (`paths::data_dir()/sessions/<book-id>.git`), with the book as its work
//! tree. A book is as likely as not in Dropbox, Google Drive, pCloud or Box,
//! and a `.git` folder synced between two machines corrupts: each commits,
//! the client makes conflicted copies of the index and refs, and history
//! stops. Kept outside, each machine has its own history of the same book.
//! Older books with `.git` inside keep working; [`move_history_out`] moves it.
//!
//! Nothing here may leave git waiting for an answer nobody can give. Every
//! call runs with no terminal prompt, no askpass, no editor and no stdin, and
//! every call has a deadline after which git (and anything it started, such as
//! ssh) is killed. When git isn't installed, everything reports that plainly
//! instead of failing somewhere deeper.

use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Local, NaiveDateTime, Timelike};
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

/// How long a push may take before we give up on the remote.
const NETWORK_TIMEOUT: Duration = Duration::from_secs(20);
/// How long anything that stays on this machine may take. Generous — a hook
/// or a slow disk shouldn't fail a save — but still finite.
const LOCAL_TIMEOUT: Duration = Duration::from_secs(30);

/// Who a session is recorded as when git has no name or email configured.
const FALLBACK_NAME: &str = "Grimoire";
const FALLBACK_EMAIL: &str = "grimoire@localhost";

/// The message on the commit that starts a book's history.
pub const FIRST_LABEL: &str = "Session history begins";

/// `.grimoire/` is per-machine state and the trash. All of it stays out of the
/// history except the note of where the writer left off.
const IGNORE_STATE: &str = ".grimoire/*";
const KEEP_RESUME: &str = "!.grimoire/resume.md";
/// Files made by Export, which can always be made again.
const IGNORE_EXPORTS: &str = "exports/";

/// Inherited variables that would point git at some other repository than the
/// book — set, for instance, when Grimoire is launched from inside a git hook.
const FOREIGN_REPO_ENV: [&str; 8] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
];

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Whether the `git` command can be run at all. Checked once and remembered.
pub fn git_available() -> bool {
    #[cfg(test)]
    if TEST_GIT_PROGRAM.with(|p| p.get().is_some()) {
        return probe_git();
    }
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(probe_git)
}

/// Whether session history is on for this book: it has a repository of its
/// own on this machine, or (older books) the book folder is itself the root
/// of a git work tree. A book that merely sits somewhere inside another
/// repository doesn't count — its sessions would land in someone else's history.
pub fn is_enabled(root: &Path) -> bool {
    if !git_available() {
        return false;
    }
    match store(root) {
        Store::Outside(_) => git(root, ["rev-parse", "--git-dir"])
            .lookup()
            .is_ok_and(|d| d.is_some()),
        Store::InBook => {
            let Ok(Some(top)) = git(root, ["rev-parse", "--show-toplevel"]).lookup() else {
                return false;
            };
            match (fs::canonicalize(root), fs::canonicalize(&top)) {
                (Ok(a), Ok(b)) => a == b,
                _ => false,
            }
        }
        Store::None => false,
    }
}

/// Where a book's writing history is kept.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Store {
    /// This machine's repository for the book, outside it.
    Outside(PathBuf),
    /// `.git` inside the book, as older versions made it.
    InBook,
    None,
}

pub(crate) fn store(root: &Path) -> Store {
    if root.join(".git").exists() {
        return Store::InBook;
    }
    match outside_dir(root) {
        Some(d) if d.join("HEAD").is_file() && claims(&d, root) => Store::Outside(d),
        _ => Store::None,
    }
}

fn normalized_id(raw: &str) -> Option<&str> {
    let id = raw.trim();
    (!id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric())).then_some(id)
}

fn read_validated_id(root: &Path) -> io::Result<Option<String>> {
    let raw = fs::read_to_string(id_file(root))?;
    Ok(normalized_id(&raw).map(str::to_string))
}

/// The book's id, if it has one and it can be read.
pub(crate) fn id_of(root: &Path) -> Option<String> {
    read_validated_id(root).ok().flatten()
}

/// This machine's repository for `root`, if the book has an id yet.
pub fn outside_dir(root: &Path) -> Option<PathBuf> {
    let id = id_of(root)?;
    Some(
        crate::paths::data_dir()
            .join("sessions")
            .join(format!("{id}.git")),
    )
}

fn id_file(root: &Path) -> PathBuf {
    crate::project_files::path(root, crate::project_files::FileKind::Id)
}

#[cfg(test)]
thread_local! {
    pub(crate) static AFTER_ID_WRITE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Give the book an id if it has none, or a new one if `fresh`. Kept in
/// `.grimoire/book-id`; where that syncs, each machine still keeps its own
/// repository under the same id in its own data folder.
pub(crate) fn assign_id(root: &Path, fresh: bool) -> Result<()> {
    if !fresh && outside_dir(root).is_some() {
        return Ok(());
    }
    let previous = id_of(root);
    let seed = format!(
        "{:?}{}{}",
        std::time::SystemTime::now(),
        std::process::id(),
        root.display()
    );
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in seed.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    let path = id_file(root);
    if let Some(d) = path.parent() {
        fs::create_dir_all(d).with_context(|| format!("creating {}", d.display()))?;
    }
    let id = format!("{h:016x}");
    crate::recovery::away::publish_id(root, previous.as_deref(), &id, || {
        crate::atomic::write(&path, format!("{id}\n").as_bytes())
            .with_context(|| format!("writing {}", path.display()))
    })?;
    #[cfg(test)]
    AFTER_ID_WRITE.with(|stop| assert!(!stop.replace(false), "interrupted after assigning ID"));
    crate::recovery::away::note_assignment(root, previous.as_deref());
    Ok(())
}

/// The repository records which folder it's the history of. A book copied
/// to another folder carries the same id: that copy doesn't get to commit
/// into the original's history (it gets its own when turned on). A book
/// that was moved, leaving no original behind, takes its history with it.
pub(crate) fn claims(dir: &Path, root: &Path) -> bool {
    try_claims(dir, root).unwrap_or(false)
}

/// Check whether `dir` is the timeline repository for `root`, distinguishing
/// an I/O failure (reading/updating the owner marker or probing the original
/// folder) from a repository that genuinely belongs to another project.
pub(crate) fn try_claims(dir: &Path, root: &Path) -> Result<bool> {
    let marker = dir.join("grimoire-book");
    let here = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let there_raw = match fs::read_to_string(&marker) {
        Ok(raw) => raw,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => {
            return Err(e)
                .with_context(|| format!("reading timeline owner marker {}", marker.display()));
        }
    };
    let there_trimmed = there_raw.trim();
    if there_trimmed.is_empty() {
        return Ok(false);
    }
    let there = PathBuf::from(there_trimmed);
    if there == here {
        return Ok(true);
    }
    if fs::canonicalize(&there).is_ok_and(|c| c == here) {
        return Ok(true);
    }
    let here_id = match read_validated_id(root) {
        Ok(Some(id)) => id,
        Ok(None) => return Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => {
            return Err(e).with_context(|| format!("reading project id for {}", root.display()));
        }
    };
    // Only transfer ownership when we can confirm the original project is gone
    // (a genuine move). A matching normalized ID keeps the history with the
    // original folder; probe errors are surfaced so callers never overwrite the id.
    match fs::metadata(&there) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Ok(meta) if !meta.is_dir() => {}
        Ok(_) => match read_validated_id(&there) {
            Ok(Some(orig_id)) if orig_id == here_id => return Ok(false),
            Ok(Some(_)) => {}
            Ok(None) => return Ok(false),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(e)
                    .with_context(|| format!("reading project id for {}", there.display()));
            }
        },
        Err(e) => {
            return Err(e)
                .with_context(|| format!("checking original project folder {}", there.display()));
        }
    }
    crate::atomic::write_text(&marker, &here.to_string_lossy())
        .with_context(|| format!("updating timeline owner marker {}", marker.display()))?;
    Ok(true)
}

/// Whether this book still keeps its history in `.git` inside it.
pub fn history_in_book(root: &Path) -> bool {
    root.join(".git").is_dir()
}

/// Move an older book's history out of it: copy `.git` to this machine's
/// data folder, check the copy (`git fsck`, the same HEAD), then move the
/// book's `.git` into the Grimoire trash as `.git-moved-out-<time>` — never
/// deleted, and hidden from the tree, where a repository's insides would only
/// be clutter. Only `.git` is
/// touched; the writing isn't. A damaged history isn't moved: it's left where
/// it is, and the error says so.
pub fn move_history_out(root: &Path) -> Result<PathBuf> {
    require_git()?;
    let inside = root.join(".git");
    if !inside.is_dir() {
        bail!("this project's writing history isn't inside it");
    }
    let check = git(root, ["fsck", "--no-progress", "--connectivity-only"]).run();
    match check {
        Ok(out) if out.success => {}
        Ok(out) => bail!(
            "the writing history inside the project is damaged ({}); it's left where it is and \
             your writing is untouched",
            summary(&out.stderr)
        ),
        Err(f) => bail!(f.describe("fsck")),
    }
    let head_before = head_commit(root)?;
    let mut aside = None;
    let mut dir = match outside_dir(root) {
        Some(d) if !d.exists() => d,
        // The project has a timeline already. That one is put beside it, where
        // Forget finds it.
        Some(d) if try_claims(&d, root)? => {
            aside = Some(crate::timeline::move_aside(&d)?);
            d
        }
        _ => {
            assign_id(root, true)?;
            outside_dir(root).context("giving the project an id")?
        }
    };
    if dir.exists() {
        assign_id(root, true)?;
        dir = outside_dir(root).context("giving the project an id")?;
    }
    let made = (|| {
        // Whose it is comes first. Stopped halfway, it can still be forgotten.
        fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let here = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let owner = || fs::write(dir.join("grimoire-book"), here.to_string_lossy().as_bytes());
        owner()?;
        copy_tree(&inside, &dir)?;
        owner()?;
        let copy = |args: &[&str]| {
            git(root, args.iter().copied())
                .env("GIT_DIR", &dir)
                .env("GIT_WORK_TREE", root)
                .lookup()
        };
        let sound = copy(&["fsck", "--no-progress", "--connectivity-only"])
            .is_ok_and(|r| r.is_some())
            && copy(&["rev-parse", "--verify", "-q", "HEAD^{commit}"])
                .ok()
                .flatten()
                == head_before;
        if !sound {
            bail!("the copy of the writing history didn't check out; nothing was moved");
        }
        Ok(())
    })();
    if let Err(e) = made {
        // Only our own fresh copy is removed; the book's `.git` is as it was.
        let _ = fs::remove_dir_all(&dir);
        if let Some(aside) = aside {
            fs::rename(&aside, &dir).with_context(|| {
                format!("after the move failed ({e:#}), moving the timeline back")
            })?;
        }
        return Err(e);
    }
    let trash = root.join(".grimoire").join("trash");
    fs::create_dir_all(&trash).with_context(|| format!("creating {}", trash.display()))?;
    let stamp = Local::now().format("%Y-%m-%d_%H%M%S");
    let mut to = trash.join(format!(".git-moved-out-{stamp}"));
    let mut n = 2;
    while to.exists() {
        to = trash.join(format!(".git-moved-out-{stamp}-{n}"));
        n += 1;
    }
    fs::rename(&inside, &to).with_context(|| format!("moving {}", inside.display()))?;
    Ok(dir)
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to).with_context(|| format!("creating {}", to.display()))?;
    for e in fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let e = e?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if e.file_type()?.is_dir() {
            copy_tree(&src, &dst)?;
        } else {
            fs::copy(&src, &dst).with_context(|| format!("copying {}", src.display()))?;
        }
    }
    Ok(())
}

/// Turn session history on: make the book a repository if it isn't one, keep
/// `.grimoire/` out of it except `resume.md`, and save everything already
/// there as the first session. Safe to call again.
pub fn enable(root: &Path) -> Result<()> {
    require_git()?;
    if !root.is_dir() {
        bail!("{} isn't a folder", root.display());
    }
    if !is_enabled(root) {
        let mut args: Vec<String> = Vec::new();
        // Name the first branch `main` unless the writer has chosen otherwise.
        if config(root, "init.defaultBranch")?.is_none() {
            args.extend(["-c".into(), "init.defaultBranch=main".into()]);
        }
        args.extend(["init".into(), "-q".into()]);
        if store(root) == Store::InBook {
            // An older book's own `.git` that git doesn't take as this book's
            // repository: made so, as it always was.
            git(root, args).stdout()?;
        } else {
            // A new history, outside the book (see the module comment). A
            // copied book's id belongs to the original: take a fresh one. One
            // of this project's own that can't be used any more is put beside
            // it, where Forget finds it.
            let old = outside_dir(root).filter(|d| d.exists());
            let taken = match old {
                Some(d) if try_claims(&d, root)? => {
                    crate::timeline::move_aside(&d)?;
                    false
                }
                old => old.is_some(),
            };
            assign_id(root, taken)?;
            let dir = outside_dir(root).context("giving the project an id")?;
            if let Some(parent) = dir.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("creating {}", parent.display()))?;
            }
            git(root, args)
                .env("GIT_DIR", &dir)
                .env("GIT_WORK_TREE", root)
                .stdout()?;
            let here = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
            fs::write(dir.join("grimoire-book"), here.to_string_lossy().as_bytes())?;
        }
        if !is_enabled(root) {
            bail!("git init didn't make {} a repository", root.display());
        }
    }
    ensure_gitignore(root)?;
    stage_all(root, None)?;
    if staged_tally(root, None)?.is_some() {
        commit(root, FIRST_LABEL)?;
    }
    Ok(())
}

/// The label the next session would be saved under, or `None` when nothing has
/// changed since the last one. Looks without touching what git has staged.
pub fn pending_label(root: &Path, now: DateTime<Local>) -> Result<Option<String>> {
    require_repo(root)?;
    let index = ScratchIndex::copy_of(root)?;
    stage_all(root, Some(index.path()))?;
    let tally = staged_tally(root, Some(index.path()))?;
    Ok(tally.map(|t| label(now.naive_local(), &t, &part_noun(root))))
}

/// Save the session: stage everything `.gitignore` allows, commit it under the
/// session's label, and return the short hash. `None` when there was nothing
/// to save.
pub fn commit_session(root: &Path, now: DateTime<Local>) -> Result<Option<String>> {
    require_repo(root)?;
    stage_all(root, None)?;
    let Some(tally) = staged_tally(root, None)? else {
        return Ok(None);
    };
    commit(root, &label(now.naive_local(), &tally, &part_noun(root)))?;
    Ok(Some(git(root, ["rev-parse", "--short", "HEAD"]).text()?))
}

/// What happened when we tried to send the history off-site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushOutcome {
    /// The book has no remote to push to. Not an error — history stays local.
    NoRemote,
    Pushed,
    /// Why it didn't go, in git's words (one line).
    Failed(String),
}

/// Push the current branch, setting its upstream the first time.
pub fn push(root: &Path) -> PushOutcome {
    push_within(root, NETWORK_TIMEOUT)
}

/// How many saved sessions haven't reached the remote yet, as of the last push
/// or fetch. `None` when the branch has no upstream (or history is off).
pub fn unpushed(root: &Path) -> Option<usize> {
    if !is_enabled(root) {
        return None;
    }
    git(root, ["rev-list", "--count", "@{upstream}..HEAD"])
        .lookup()
        .ok()
        .flatten()
        .and_then(|n| n.parse().ok())
}

/// Whether the book has anywhere to back sessions up to.
pub fn has_remote(root: &Path) -> bool {
    is_enabled(root) && git(root, ["remote"]).text().is_ok_and(|s| !s.is_empty())
}

/// Whether anything a session is about — scenes, notes, the book's settings —
/// has changed since the last one, as opposed to only resume.md.
pub fn has_writing(root: &Path) -> bool {
    pending_label(root, Local::now())
        .ok()
        .flatten()
        .is_some_and(|l| l.contains(" · "))
}

/// One saved session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub hash: String,
    pub when: DateTime<Local>,
    pub label: String,
}

/// The most recent `limit` sessions, newest first.
pub fn sessions(root: &Path, limit: usize) -> Result<Vec<Session>> {
    require_repo(root)?;
    if limit == 0 || head_commit(root)?.is_none() {
        return Ok(Vec::new());
    }
    let raw = git(
        root,
        [
            "log".to_string(),
            "-z".into(),
            "--no-color".into(),
            "--no-show-signature".into(),
            "--format=%h%x1f%at%x1f%s".into(),
            format!("--max-count={limit}"),
            "HEAD".into(),
            "--".into(),
        ],
    )
    .stdout()?;
    Ok(parse_log(&raw))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed { from: PathBuf },
}

/// A scene or note that a session touched. Word counts leave out frontmatter;
/// an added file has no words before, a deleted one none after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The title in the version opened from this row.
    pub title: String,
    pub path: PathBuf,
    pub kind: ChangeKind,
    pub words_before: usize,
    pub words_after: usize,
}

/// The scenes and notes a session changed, compared with the session before
/// it (the first session is compared with an empty book).
pub fn changes(root: &Path, hash: &str) -> Result<Vec<Change>> {
    require_repo(root)?;
    let commit = resolve_commit(root, hash)?;
    let base = match git(
        root,
        ["rev-parse", "--verify", "-q", &format!("{commit}^1")],
    )
    .lookup()?
    {
        Some(parent) => parent,
        None => empty_tree(root)?,
    };
    let raw = git(
        root,
        [
            "diff-tree",
            "-r",
            "-M",
            "-z",
            "--name-status",
            &base,
            &commit,
        ],
    )
    .stdout()?;
    let entries: Vec<Entry> = parse_name_status(&raw)
        .into_iter()
        // A rename across the writing boundary only adds or removes a scene.
        .filter_map(|mut e| {
            if let Some(from) = e.from.as_ref() {
                match (is_writing(from), is_writing(&e.path)) {
                    (true, false) => {
                        e.path = e.from.take()?;
                        e.status = Status::Deleted;
                    }
                    (false, true) => {
                        e.from = None;
                        e.status = Status::Added;
                    }
                    _ => {}
                }
            }
            is_writing(&e.path).then_some(e)
        })
        .collect();

    let mut specs = Vec::new();
    for e in &entries {
        if e.status != Status::Added {
            specs.push(format!("{base}:{}", e.old_path()));
        }
        if e.status != Status::Deleted {
            specs.push(format!("{commit}:{}", e.path));
        }
    }
    let mut blobs = cat_blobs(root, &specs, None)?.into_iter();
    let mut out = Vec::with_capacity(entries.len());
    for e in entries {
        let path = native_path(&e.path);
        let mut title = None;
        let mut words = |shown: bool| {
            let Some(blob) = blobs.next().flatten() else {
                return 0;
            };
            let text = String::from_utf8_lossy(&blob);
            if shown {
                title = Some(version_title(&path, &text));
            }
            body_words(&text)
        };
        let words_before = if e.status == Status::Added {
            0
        } else {
            words(e.status == Status::Deleted)
        };
        let words_after = if e.status == Status::Deleted {
            0
        } else {
            words(true)
        };
        let kind = match e.status {
            Status::Added => ChangeKind::Added,
            Status::Deleted => ChangeKind::Deleted,
            Status::Modified => ChangeKind::Modified,
            Status::Renamed => ChangeKind::Renamed {
                from: native_path(e.from.as_deref().unwrap_or_default()),
            },
        };
        out.push(Change {
            title: title.unwrap_or_else(|| crate::titles::of_file(&path)),
            path,
            kind,
            words_before,
            words_after,
        });
    }
    Ok(out)
}

/// Use the recorded title, or the name at that time.
pub fn version_title(path: &Path, text: &str) -> String {
    crate::project::display_title(path, crate::front::split(text).0)
}

/// A file as it stood in that session, or `None` if it didn't exist then.
/// `rel` is relative to the book folder (an absolute path inside it works too).
pub fn file_at(root: &Path, hash: &str, rel: &Path) -> Result<Option<String>> {
    require_repo(root)?;
    let commit = resolve_commit(root, hash)?;
    let rel = rel.strip_prefix(root).unwrap_or(rel);
    let spec = format!("{commit}:{}", git_path(rel)?);
    let blob = cat_blobs(root, &[spec], None)?.into_iter().next().flatten();
    Ok(blob.map(|b| String::from_utf8_lossy(&b).into_owned()))
}

/// Where a file of that session is in the project now, followed through every
/// rename and move since. `None` when it isn't in the project any more. Both
/// paths are relative to the project folder.
pub fn where_now(root: &Path, hash: &str, rel: &Path) -> Result<Option<PathBuf>> {
    require_repo(root)?;
    let commit = resolve_commit(root, hash)?;
    let was = git_path(rel.strip_prefix(root).unwrap_or(rel))?;
    // The book as it stands, in an index of its own: looking something up
    // never touches the one the next session is made from.
    let index = ScratchIndex::copy_of(root)?;
    if matches!(store(root), Store::Outside(_)) {
        crate::timeline::stage_index(root, index.path())?;
    } else {
        stage_all(root, Some(index.path()))?;
    }
    let Some(at) = renamed_since(root, &commit, &was)? else {
        return Ok(None);
    };
    let now = in_index(root, index.path(), "HEAD", &at)?;
    // Once it was renamed, whatever has its old name now is another scene.
    if now.is_some() || at != was {
        return Ok(now);
    }
    let Some(now) = in_index(root, index.path(), &commit, &was)? else {
        return Ok(None);
    };
    // One that the last session has already is a copy, and not this scene.
    let known = [format!("HEAD:{}", git_path(&now)?)];
    let known = cat_blobs(root, &known, None)?.into_iter().next().flatten();
    Ok(known.is_none().then_some(now))
}

/// The name the last commit has for the file called `was` in `commit`, by the
/// renames recorded in between. Words written after a rename don't hide it.
fn renamed_since(root: &Path, commit: &str, was: &str) -> Result<Option<String>> {
    let range = format!("{commit}..HEAD");
    let since = git(
        root,
        [
            "rev-list",
            "--parents",
            "--reverse",
            "--topo-order",
            "--ancestry-path",
            &range,
        ],
    )
    .text()
    .context("Reading the session history")?;
    // Walk each edge that leads back to the selected session. At a merge a
    // deletion on one branch must not hide a surviving name on another.
    let mut names = HashMap::from([(commit, BTreeSet::from([was]))]);
    let mut edges = Vec::new();
    let mut input = Vec::new();
    let mut head = commit;
    for line in since.lines() {
        let mut ids = line.split_whitespace();
        let child = ids.next().context("Missing session commit")?;
        let start = edges.len();
        for parent in ids.filter(|id| names.contains_key(id)) {
            edges.push((child, parent));
            writeln!(input, "{child} {parent}")?;
        }
        if edges.len() != start {
            names.insert(child, BTreeSet::new());
        }
        head = child;
    }
    if edges.is_empty() {
        return Ok(Some(was.to_owned()));
    }
    let raw = git(
        root,
        [
            "diff-tree",
            "--stdin",
            "--always",
            "-r",
            "-M",
            "-B",
            "-z",
            "--raw",
            "--no-abbrev",
            "--",
            "*.md",
        ],
    )
    .input(input)
    .stdout()
    .context("Reading the changes between sessions")?;
    let mut edges = edges.into_iter();
    change_batches(&raw, |header, batch| {
        let (child, parent) = edges
            .next()
            .context("Unexpected change in session history")?;
        anyhow::ensure!(
            Some(child) == header,
            "Unexpected commit in session history"
        );
        let landed: Vec<_> = names[parent]
            .iter()
            .filter_map(|at| path_after(batch, at))
            .collect();
        names
            .get_mut(child)
            .context("Missing child in session history")?
            .extend(landed);
        Ok(())
    })?;
    anyhow::ensure!(edges.next().is_none(), "Missing change in session history");
    let mut at = names.get(head).into_iter().flatten();
    Ok(match (at.next(), at.next()) {
        (Some(&one), None) => Some(one.to_owned()),
        _ => None,
    })
}

struct PathChange<'a> {
    from: &'a str,
    to: &'a str,
    old: &'a str,
    new: &'a str,
    status: u8,
}

// Each commit changes the names simultaneously. Small files that change names
// can be modifications even with -B: a swap, or a row where each takes the
// name the one before it gave up, from a deleted name to a new one. Follow the
// old blobs there too, without mistaking a new copy for a move.
fn passed_on<'a>(batch: &[PathChange<'a>], first: &PathChange<'a>) -> Option<&'a str> {
    type Only<'b, 'a> = HashMap<&'a str, Option<&'b PathChange<'a>>>;
    fn only<'b, 'a>(map: &Only<'b, 'a>, blob: &str) -> Option<&'b PathChange<'a>> {
        map.get(blob).copied().flatten()
    }
    let (mut olds, mut news) = (Only::new(), Only::new());
    for change in batch {
        for (map, blob) in [(&mut olds, change.old), (&mut news, change.new)] {
            map.entry(blob)
                .and_modify(|c| *c = None)
                .or_insert(Some(change));
        }
    }
    // Where the words of `at` went.
    let next = |at: &PathChange<'a>| {
        only(&olds, at.old)?;
        only(&news, at.old).filter(|to| matches!(to.status, b'M' | b'A') && to.old != to.new)
    };
    let dest = next(first)?;
    let mut at = dest;
    for _ in batch {
        if at.from == first.from {
            return Some(dest.to);
        }
        if at.status == b'A' {
            break;
        }
        at = next(at)?;
    }
    if at.status != b'A' {
        return None;
    }
    // The row ends at a new name. It has to begin at a deleted one. Git knows
    // itself when one file went from the one to the other.
    if first.status == b'D' {
        return (dest.status == b'M').then_some(dest.to);
    }
    let mut at = first;
    for _ in batch {
        only(&news, at.new)?;
        at = only(&olds, at.new)?;
        match at.status {
            b'D' => return Some(dest.to),
            b'M' => {}
            _ => return None,
        }
    }
    None
}

fn follow_changes(raw: &[u8], was: &str) -> Result<Option<String>> {
    let mut at = Some(was);
    change_batches(raw, |_, batch| {
        at = at.and_then(|path| path_after(batch, path));
        Ok(())
    })?;
    Ok(at.map(str::to_owned))
}

fn path_after<'a>(batch: &[PathChange<'a>], at: &'a str) -> Option<&'a str> {
    match batch.iter().find(|e| e.from == at) {
        Some(e) if e.status == b'D' => passed_on(batch, e),
        Some(e) if e.status == b'R' => Some(e.to),
        Some(e) if e.status == b'M' && e.old != e.new => Some(passed_on(batch, e).unwrap_or(at)),
        _ => Some(at),
    }
}

fn change_batches<'a>(
    raw: &'a [u8],
    mut visit: impl FnMut(Option<&'a str>, &[PathChange<'a>]) -> Result<()>,
) -> Result<()> {
    let mut batch: Vec<PathChange<'_>> = Vec::new();
    let mut header = None;
    let mut fields = std::str::from_utf8(raw)
        .context("A filename in session history is not UTF-8")?
        .split_terminator('\0');
    let missing = || anyhow!("A change in session history was incomplete");
    while let Some(field) = fields.next() {
        if field.starts_with(':') {
            let mut words = field.split_whitespace();
            let old = words.nth(2).ok_or_else(missing)?;
            let new = words.next().ok_or_else(missing)?;
            let status = words.next().ok_or_else(missing)?.as_bytes()[0];
            let mut path = || {
                fields
                    .next()
                    .filter(|name| !name.is_empty())
                    .ok_or_else(missing)
            };
            let from = path()?;
            let to = if matches!(status, b'R' | b'C') {
                path()?
            } else {
                from
            };
            batch.push(PathChange {
                from,
                to,
                old,
                new,
                status,
            });
            continue;
        }
        if header.is_some() || !batch.is_empty() {
            visit(header, &batch)?;
        }
        batch.clear();
        header = Some(field);
    }
    if header.is_some() || !batch.is_empty() {
        visit(header, &batch)?;
    }
    Ok(())
}

/// Where the file called `was` in `commit` is in `index`, if it's a scene or
/// note of the project there. The Trash isn't.
fn in_index(root: &Path, index: &Path, commit: &str, was: &str) -> Result<Option<PathBuf>> {
    let raw = git(
        root,
        [
            "diff-index",
            "--cached",
            "-M",
            "-B",
            "-z",
            "--raw",
            "--no-abbrev",
            commit,
            // Never one of the plain copies kept beside the scenes.
            "--",
            "*.md",
        ],
    )
    .index(Some(index))
    .stdout()?;
    Ok(follow_changes(&raw, was)?
        .filter(|name| is_writing(name))
        .map(|name| native_path(&name))
        .filter(|p| root.join(p).is_file()))
}

// ---------------------------------------------------------------------------
// Pushing
// ---------------------------------------------------------------------------

fn push_within(root: &Path, timeout: Duration) -> PushOutcome {
    match try_push(root, timeout) {
        Ok(outcome) => outcome,
        Err(e) => PushOutcome::Failed(e.to_string()),
    }
}

fn try_push(root: &Path, timeout: Duration) -> Result<PushOutcome> {
    require_repo(root)?;
    let remotes: Vec<String> = git(root, ["remote"])
        .text()?
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    if remotes.is_empty() {
        return Ok(PushOutcome::NoRemote);
    }
    let Some(branch) = git(root, ["symbolic-ref", "--quiet", "--short", "HEAD"]).lookup()? else {
        bail!("not on a branch, so there's nothing to push");
    };
    if head_commit(root)?.is_none() {
        bail!("no sessions saved yet");
    }

    let tracked_remote = config(root, &format!("branch.{branch}.remote"))?;
    let tracked_ref = config(root, &format!("branch.{branch}.merge"))?;
    let (remote, args): (String, Vec<String>) = match (tracked_remote, tracked_ref) {
        (Some(remote), Some(merge)) if remotes.contains(&remote) => {
            let args = vec!["push".into(), remote.clone(), format!("HEAD:{merge}")];
            (remote, args)
        }
        _ => {
            let remote = if remotes.iter().any(|r| r == "origin") {
                "origin".to_string()
            } else if let [only] = remotes.as_slice() {
                only.clone()
            } else {
                bail!(
                    "this project has several remotes and none is set for {branch}; \
                     push once with git push -u <remote> {branch}"
                );
            };
            let args = vec!["push".into(), "-u".into(), remote.clone(), branch.clone()];
            (remote, args)
        }
    };

    let mut cmd = git(root, args).timeout(timeout);
    // ssh asks about unknown hosts and key passphrases on the terminal, which
    // belongs to the editor. Batch mode makes it fail instead — unless the
    // writer has set up their own ssh command, which we leave alone.
    if std::env::var_os("GIT_SSH_COMMAND").is_none()
        && std::env::var_os("GIT_SSH").is_none()
        && config(root, "core.sshCommand")?.is_none()
    {
        cmd = cmd.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
    Ok(match cmd.run() {
        Ok(out) if out.success => PushOutcome::Pushed,
        Ok(out) => PushOutcome::Failed(summary(&out.stderr)),
        Err(Failure::TimedOut(t)) => {
            PushOutcome::Failed(format!("{remote} didn't answer within {} s", t.as_secs()))
        }
        Err(f) => PushOutcome::Failed(f.describe("push")),
    })
}

// ---------------------------------------------------------------------------
// Staging, committing, reading history
// ---------------------------------------------------------------------------

fn require_git() -> Result<()> {
    if git_available() {
        Ok(())
    } else {
        bail!("git isn't installed, so session history isn't available")
    }
}

fn require_repo(root: &Path) -> Result<()> {
    require_git()?;
    if !is_enabled(root) {
        bail!("session history isn't turned on for {}", root.display());
    }
    Ok(())
}

/// A config value, or `None` when it isn't set (or is empty).
pub(crate) fn config(root: &Path, key: &str) -> Result<Option<String>> {
    Ok(git(root, ["config", "--get", key])
        .lookup()?
        .filter(|v| !v.is_empty()))
}

pub(crate) fn head_commit(root: &Path) -> Result<Option<String>> {
    git(root, ["rev-parse", "--verify", "-q", "HEAD^{commit}"]).lookup()
}

/// The id of the empty tree in this repository's hash (SHA-1 or SHA-256).
fn empty_tree(root: &Path) -> Result<String> {
    git(root, ["hash-object", "-t", "tree", "--stdin"])
        .input(Vec::new())
        .text()
}

fn resolve_commit(root: &Path, hash: &str) -> Result<String> {
    let hash = hash.trim();
    if hash.is_empty() || hash.starts_with('-') || hash.contains(char::is_whitespace) {
        bail!("{hash:?} isn't a session");
    }
    git(
        root,
        ["rev-parse", "--verify", "-q", &format!("{hash}^{{commit}}")],
    )
    .lookup()?
    .ok_or_else(|| anyhow!("no session {hash} in this project's history"))
}

fn stage_all(root: &Path, index: Option<&Path>) -> Result<()> {
    let mut args = vec!["add", "-A", "--", "."];
    // Beside a book file, `typst/` holds the scenes' words again, new at every save.
    // In an older project a folder of that name is the writer's own.
    if root.join(".grimoire/book").is_dir() {
        args.push(":(exclude,glob)typst/**");
    }
    git(root, args).index(index).stdout().map(drop)
}

/// Commit what's staged. A name and email are supplied only for whichever of
/// the two git has no setting for, so a writer's own identity always wins.
pub(crate) fn commit(root: &Path, message: &str) -> Result<()> {
    // A signing setup meant for code must never stop a writing session being kept.
    git_with_identity(
        root,
        &["-c", "commit.gpgsign=false", "commit", "-q", "-m", message],
    )?
    .stdout()
    .map(drop)
}

pub(crate) fn git_with_identity(root: &Path, command: &[&str]) -> Result<Git> {
    let mut args: Vec<String> = Vec::new();
    if config(root, "user.name")?.is_none() {
        args.extend(["-c".into(), format!("user.name={FALLBACK_NAME}")]);
    }
    if config(root, "user.email")?.is_none() {
        args.extend(["-c".into(), format!("user.email={FALLBACK_EMAIL}")]);
    }
    args.extend(command.iter().copied().map(String::from));
    Ok(git(root, args))
}

/// A private copy of the index, so a label can be worked out by staging
/// everything without disturbing what the writer (or another tool) staged.
struct ScratchIndex(PathBuf);

impl ScratchIndex {
    fn copy_of(root: &Path) -> Result<Self> {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
        let directory =
            std::env::temp_dir().join(format!("grimoire-index-{}-{n}", std::process::id()));
        let mut create = fs::DirBuilder::new();
        create.recursive(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            create.mode(0o700);
        }
        // Exclusive creation preserves an unknown existing path. A private
        // directory also keeps the index (and tracked draft metadata) out of
        // the shared temporary namespace, including when no index exists yet.
        create
            .create(&directory)
            .context("creating private git index directory")?;
        let scratch = ScratchIndex(directory.join("index"));
        let real = root.join(git(root, ["rev-parse", "--git-path", "index"]).text()?);
        match fs::File::open(&real) {
            Ok(mut original) => {
                let modified = original.metadata()?.modified()?;
                let mut copy = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&scratch.0)
                    .context("creating private git index")?;
                io::copy(&mut original, &mut copy).context("copying git's index")?;
                // Git uses the index mtime to detect racy file stat entries.
                // A newer timestamp on the copy can hide same-size edits.
                copy.set_times(fs::FileTimes::new().set_modified(modified))
                    .context("preserving git index timestamp")?;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).context("opening git's index"),
        }
        Ok(scratch)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ScratchIndex {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let mut lock = self.0.clone().into_os_string();
        lock.push(".lock");
        let _ = fs::remove_file(lock);
        if let Some(directory) = self.0.parent() {
            // Remove only the directory we exclusively created, and only when
            // empty. Never recursively delete unknown temporary contents.
            let _ = fs::remove_dir(directory);
        }
    }
}

/// What the staged changes amount to, for the label. `None` if nothing is staged.
fn staged_tally(root: &Path, index: Option<&Path>) -> Result<Option<Tally>> {
    let head = head_commit(root)?;
    let base = match &head {
        Some(h) => h.clone(),
        None => empty_tree(root)?,
    };
    let raw = git(
        root,
        ["diff-index", "--cached", "-M", "-z", "--name-status", &base],
    )
    .index(index)
    .stdout()?;
    let entries = parse_name_status(&raw);
    if entries.is_empty() {
        return Ok(None);
    }
    Ok(Some(tally_changes(root, entries, &base, ":0", index)?))
}

/// The diary label for the net changes between two recorded book trees.
pub(crate) fn range_label(
    root: &Path,
    base: Option<&str>,
    tip: &str,
    now: DateTime<Local>,
) -> Result<String> {
    let base = match base {
        Some(hash) => hash.to_string(),
        None => empty_tree(root)?,
    };
    let raw = git(
        root,
        ["diff-tree", "-r", "-M", "-z", "--name-status", &base, tip],
    )
    .stdout()?;
    let tally = tally_changes(root, parse_name_status(&raw), &base, tip, None)?;
    Ok(label(now.naive_local(), &tally, &part_noun(root)))
}

fn tally_changes(
    root: &Path,
    entries: Vec<Entry>,
    base: &str,
    tip: &str,
    index: Option<&Path>,
) -> Result<Tally> {
    let mut tally = Tally::default();
    // Which blobs to count, and whether each is the before or after side.
    let mut specs = Vec::new();
    let mut after = Vec::new();
    for e in &entries {
        let old = e.old_path();
        tally.note_place(old);
        tally.note_place(&e.path);
        if e.status != Status::Added && is_scene(old) {
            specs.push(format!("{base}:{old}"));
            after.push(false);
        }
        if e.status != Status::Deleted && is_scene(&e.path) {
            specs.push(format!("{tip}:{}", e.path));
            after.push(true);
        }
    }
    for (blob, is_after) in cat_blobs(root, &specs, index)?.into_iter().zip(after) {
        let words = blob.map_or(0, |b| body_words(&String::from_utf8_lossy(&b)));
        if is_after {
            tally.words_after += words;
        } else {
            tally.words_before += words;
        }
    }
    Ok(tally)
}

/// Fetch many blobs in one git process. `None` for anything that doesn't exist
/// or isn't a file.
fn cat_blobs(root: &Path, specs: &[String], index: Option<&Path>) -> Result<Vec<Option<Vec<u8>>>> {
    // One spec per line, so a path with a newline in it can't be asked for.
    let sendable: Vec<&String> = specs.iter().filter(|s| !s.contains(['\n', '\r'])).collect();
    let mut found = if sendable.is_empty() {
        Vec::new()
    } else {
        let mut input = Vec::new();
        for s in &sendable {
            input.extend_from_slice(s.as_bytes());
            input.push(b'\n');
        }
        let raw = git(root, ["cat-file", "--batch"])
            .index(index)
            .input(input)
            .stdout()?;
        parse_batch(&raw, sendable.len())
    }
    .into_iter();
    Ok(specs
        .iter()
        .map(|s| {
            if s.contains(['\n', '\r']) {
                None
            } else {
                found.next().flatten()
            }
        })
        .collect())
}

fn part_noun(root: &Path) -> String {
    fs::read_to_string(crate::project_files::path(
        root,
        crate::project_files::FileKind::Settings,
    ))
    .ok()
    .and_then(|s| toml::from_str::<toml::Table>(&s).ok())
    .and_then(|t| {
        t.get("part_label")?
            .as_str()
            .map(|s| s.trim().to_lowercase())
    })
    .filter(|s| !s.is_empty())
    .unwrap_or_else(|| "part".into())
}

// ---------------------------------------------------------------------------
// .gitignore
// ---------------------------------------------------------------------------

fn ensure_gitignore(root: &Path) -> Result<()> {
    let path = root.join(".gitignore");
    let existing = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let wanted = gitignore_keeping_resume(&existing);
    if wanted != existing {
        crate::atomic::write_text(&path, &wanted)?;
    }
    Ok(())
}

/// `.gitignore` with `.grimoire/` ignored except `resume.md`. A bare
/// `.grimoire/` line (which git can't carve an exception out of) becomes the
/// pair in place; every other line is kept as it was.
fn gitignore_keeping_resume(existing: &str) -> String {
    let nl = if existing.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut lines: Vec<String> = Vec::new();
    let mut last_star: Option<usize> = None;
    let mut kept = false;
    for line in existing.lines() {
        match line.trim() {
            ".grimoire" | ".grimoire/" | "/.grimoire" | "/.grimoire/" => {
                last_star = Some(lines.len());
                lines.push(IGNORE_STATE.into());
                lines.push(KEEP_RESUME.into());
                kept = true;
            }
            ".grimoire/*" | "/.grimoire/*" => {
                last_star = Some(lines.len());
                kept = false;
                lines.push(line.into());
            }
            "!.grimoire/resume.md" | "!/.grimoire/resume.md" => {
                // Only an exception after the ignore line counts.
                kept |= last_star.is_some();
                lines.push(line.into());
            }
            _ => lines.push(line.into()),
        }
    }
    match last_star {
        None => {
            lines.push(IGNORE_STATE.into());
            lines.push(KEEP_RESUME.into());
        }
        Some(i) if !kept => lines.insert(i + 1, KEEP_RESUME.into()),
        Some(_) => {}
    }
    // Exports are made from the manuscript on demand; history keeps the
    // manuscript, not copies of it.
    if !lines
        .iter()
        .any(|l| matches!(l.trim(), "exports" | "exports/" | "/exports" | "/exports/"))
    {
        lines.push(IGNORE_EXPORTS.into());
    }
    let mut out = lines.join(nl);
    out.push_str(nl);
    out
}

// ---------------------------------------------------------------------------
// Labels
// ---------------------------------------------------------------------------

/// What a session touched, as far as its label cares.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Tally {
    /// Top-level names under `manuscript/` whose scenes changed, as on disk.
    acts: BTreeSet<String>,
    /// Anything under `notes/` changed.
    notes: bool,
    /// Words in the changed manuscript scenes, before and after.
    words_before: usize,
    words_after: usize,
    /// A changed scene sat inside a part (`manuscript/part/chapter/scene`),
    /// so the top-level names are parts; otherwise they are chapters.
    in_parts: bool,
}

impl Tally {
    fn note_place(&mut self, path: &str) {
        if let Some(rest) = path.strip_prefix("manuscript/") {
            if is_scene(path) {
                self.acts
                    .insert(rest.split('/').next().unwrap_or(rest).to_string());
                self.in_parts |= rest.matches('/').count() >= 2;
            }
        } else if NOTEBOOK.iter().any(|d| path.starts_with(d)) {
            self.notes = true;
        }
    }
}

/// "Tuesday evening · Act Two · 1,240 words".
pub(crate) fn label(when: NaiveDateTime, tally: &Tally, part_noun: &str) -> String {
    let mut parts = vec![when_phrase(when)];
    if !tally.acts.is_empty() {
        let titles: Vec<String> = tally.acts.iter().map(|a| display_title(a)).collect();
        parts.push(match titles.as_slice() {
            [one] => one.clone(),
            [a, b] => format!("{a} and {b}"),
            // A book with no parts has chapters at the top.
            many if tally.in_parts => format!("{} {part_noun}s", many.len()),
            many => format!("{} chapters", many.len()),
        });
        parts.push(match tally.words_after.cmp(&tally.words_before) {
            Ordering::Greater => words(tally.words_after - tally.words_before),
            Ordering::Less => format!(
                "revised, {} cut",
                words(tally.words_before - tally.words_after)
            ),
            Ordering::Equal => "revised".into(),
        });
    } else if tally.notes {
        parts.push("notes".into());
    }
    parts.join(" · ")
}

/// "Tuesday evening". The small hours still belong to the night before: a
/// session at 1 a.m. on Wednesday is "Tuesday night", the way a writer says it.
fn when_phrase(t: NaiveDateTime) -> String {
    let (day, part) = match t.hour() {
        5..=11 => (t.date(), "morning"),
        12..=13 => (t.date(), "lunchtime"),
        14..=16 => (t.date(), "afternoon"),
        17..=20 => (t.date(), "evening"),
        21..=23 => (t.date(), "night"),
        _ => (t.date().pred_opt().unwrap_or(t.date()), "night"),
    };
    format!("{} {part}", day.format("%A"))
}

/// "1 word", "1,240 words".
fn words(n: usize) -> String {
    format!("{} {}", thousands(n), if n == 1 { "word" } else { "words" })
}

fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Words in a scene, not counting its frontmatter: whitespace-separated
/// tokens, as the rest of the app counts them. Accepts CRLF fences too, so a
/// Windows checkout and the stored copy of the same scene count the same.
pub(crate) fn body_words(raw: &str) -> usize {
    let s = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let body = match s
        .strip_prefix("---\n")
        .or_else(|| s.strip_prefix("---\r\n"))
    {
        Some(rest) => {
            let mut offset = 0;
            let mut body = s; // an unclosed block isn't frontmatter
            for line in rest.split_inclusive('\n') {
                if line.trim_end_matches(['\n', '\r']) == "---" {
                    body = &rest[offset + line.len()..];
                    break;
                }
                offset += line.len();
            }
            body
        }
        None => s,
    };
    crate::notes::count_words(body)
}

/// `01-Act-One` -> `Act One`. The same rule as the tree's titles in
/// `project.rs`, which a folder name has no frontmatter to override.
fn display_title(name: &str) -> String {
    let stem = Path::new(name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let stripped = stem
        .char_indices()
        .find(|(_, c)| !c.is_ascii_digit() && *c != '-' && *c != '_' && *c != ' ')
        .map(|(i, _)| &stem[i..])
        .unwrap_or(&stem);
    let words: Vec<String> = stripped
        .split(['-', '_', ' '])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect();
    rejoin_numbers(&words)
}

/// "Twenty Seven" -> "Twenty-Seven", as in `project.rs`.
fn rejoin_numbers(words: &[String]) -> String {
    const TENS: [&str; 8] = [
        "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    const UNITS: [&str; 9] = [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
    ];
    let mut out: Vec<String> = Vec::with_capacity(words.len());
    let mut i = 0;
    while i < words.len() {
        let w = words[i].to_lowercase();
        let next = words.get(i + 1).map(|n| n.to_lowercase());
        match next {
            Some(n) if TENS.contains(&w.as_str()) && UNITS.contains(&n.as_str()) => {
                out.push(format!("{}-{}", words[i], words[i + 1]));
                i += 2;
            }
            _ => {
                out.push(words[i].clone());
                i += 1;
            }
        }
    }
    out.join(" ")
}

// ---------------------------------------------------------------------------
// Paths and parsing git's output
// ---------------------------------------------------------------------------

/// The notebook's sections on disk, as git names them.
const NOTEBOOK: [&str; 4] = ["notes/", "characters/", "places/", "research/"];

/// A manuscript scene: a Markdown file under `manuscript/`.
fn is_scene(path: &str) -> bool {
    path.starts_with("manuscript/") && path.ends_with(".md")
}

/// A scene or a note.
fn is_writing(path: &str) -> bool {
    (path.starts_with("manuscript/") || NOTEBOOK.iter().any(|d| path.starts_with(d)))
        && path.ends_with(".md")
}

/// git's `a/b/c.md` as a path for this platform.
fn native_path(git: &str) -> PathBuf {
    git.split('/').collect()
}

/// A book-relative path as git names it: forward slashes on every platform.
pub(crate) fn git_path(rel: &Path) -> Result<String> {
    let mut parts = Vec::new();
    for c in rel.components() {
        match c {
            Component::Normal(s) => parts.push(
                s.to_str()
                    .ok_or_else(|| anyhow!("{} isn't a name git can look up", rel.display()))?,
            ),
            Component::CurDir => {}
            _ => bail!("{} isn't a path inside the project", rel.display()),
        }
    }
    if parts.is_empty() {
        bail!("no file named");
    }
    Ok(parts.join("/"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Added,
    Modified,
    Deleted,
    Renamed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    status: Status,
    path: String,
    from: Option<String>,
}

impl Entry {
    fn old_path(&self) -> &str {
        self.from.as_deref().unwrap_or(&self.path)
    }
}

/// `--name-status -z`: `M\0path\0`, `R087\0old\0new\0`.
fn parse_name_status(raw: &[u8]) -> Vec<Entry> {
    let mut fields = raw
        .split(|b| *b == 0)
        .map(|f| String::from_utf8_lossy(f).into_owned());
    let mut out = Vec::new();
    while let Some(code) = fields.next() {
        let Some(letter) = code.chars().next() else {
            continue;
        };
        let entry = match letter {
            'R' | 'C' => {
                let (Some(from), Some(path)) = (fields.next(), fields.next()) else {
                    break;
                };
                if letter == 'R' {
                    Entry {
                        status: Status::Renamed,
                        path,
                        from: Some(from),
                    }
                } else {
                    Entry {
                        status: Status::Added,
                        path,
                        from: None,
                    }
                }
            }
            _ => {
                let Some(path) = fields.next() else { break };
                let status = match letter {
                    'A' => Status::Added,
                    'D' => Status::Deleted,
                    _ => Status::Modified,
                };
                Entry {
                    status,
                    path,
                    from: None,
                }
            }
        };
        out.push(entry);
    }
    out
}

/// `cat-file --batch`: `<oid> <type> <size>\n<content>\n` per object, or
/// `<spec> missing\n`.
fn parse_batch(raw: &[u8], count: usize) -> Vec<Option<Vec<u8>>> {
    let mut out = Vec::with_capacity(count);
    let mut pos = 0;
    while out.len() < count && pos < raw.len() {
        let Some(nl) = raw[pos..].iter().position(|b| *b == b'\n') else {
            break;
        };
        let header = String::from_utf8_lossy(&raw[pos..pos + nl]).into_owned();
        pos += nl + 1;
        let mut fields = header.rsplitn(3, ' ');
        let size = fields.next().and_then(|s| s.parse::<usize>().ok());
        let kind = fields.next();
        match (size, kind) {
            (Some(size), Some(kind)) if pos + size <= raw.len() => {
                let body = raw[pos..pos + size].to_vec();
                pos += size + 1;
                out.push((kind == "blob").then_some(body));
            }
            _ => out.push(None),
        }
    }
    out.resize(count, None);
    out
}

/// `log -z --format=%h%x1f%at%x1f%s`.
fn parse_log(raw: &[u8]) -> Vec<Session> {
    raw.split(|b| *b == 0)
        .filter_map(|record| {
            let record = String::from_utf8_lossy(record);
            let mut f = record.trim_matches('\n').splitn(3, '\u{1f}');
            let hash = f.next()?.trim().to_string();
            let secs: i64 = f.next()?.trim().parse().ok()?;
            let label = f.next().unwrap_or_default().to_string();
            let when = DateTime::from_timestamp(secs, 0)?.with_timezone(&Local);
            (!hash.is_empty()).then_some(Session { hash, when, label })
        })
        .collect()
}

/// git's reason for failing, in one line.
fn summary(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if let Some(l) = lines
        .iter()
        .find(|l| l.contains("[rejected]") || l.contains("[remote rejected]"))
    {
        return (*l).to_string();
    }
    for prefix in ["fatal: ", "error: "] {
        if let Some(l) = lines.iter().find_map(|l| l.strip_prefix(prefix)) {
            return l.to_string();
        }
    }
    lines
        .last()
        .map_or_else(|| "git gave no reason".into(), |l| (*l).to_string())
}

// ---------------------------------------------------------------------------
// Running git
// ---------------------------------------------------------------------------

#[cfg(test)]
thread_local! {
    /// Lets a test pretend git isn't installed, without touching other tests.
    static TEST_GIT_PROGRAM: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

fn git_program() -> &'static str {
    #[cfg(test)]
    if let Some(p) = TEST_GIT_PROGRAM.with(|p| p.get()) {
        return p;
    }
    "git"
}

fn probe_git() -> bool {
    git(&std::env::temp_dir(), ["--version"])
        .timeout(Duration::from_secs(10))
        .run()
        .is_ok_and(|o| o.success)
}

/// One git invocation, run in the book folder.
pub(crate) struct Git {
    dir: PathBuf,
    args: Vec<OsString>,
    env: Vec<(&'static str, OsString)>,
    input: Option<Vec<u8>>,
    timeout: Duration,
}

struct Output {
    success: bool,
    stdout: Vec<u8>,
    stderr: String,
}

enum Failure {
    Missing,
    TimedOut(Duration),
    Io(io::Error),
}

impl Failure {
    fn describe(&self, what: &str) -> String {
        match self {
            Failure::Missing => "git isn't installed".into(),
            Failure::TimedOut(t) => format!("git {what} didn't finish within {} s", t.as_secs()),
            Failure::Io(e) => format!("couldn't run git {what}: {e}"),
        }
    }
}

pub(crate) fn git<I, S>(dir: &Path, args: I) -> Git
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let g = Git {
        dir: dir.to_path_buf(),
        args: args.into_iter().map(Into::into).collect(),
        env: Vec::new(),
        input: None,
        timeout: LOCAL_TIMEOUT,
    };
    // A book whose history is kept outside it: point git there, with the
    // book as the work tree.
    match store(dir) {
        Store::Outside(repo) => g.env("GIT_DIR", repo).env("GIT_WORK_TREE", dir),
        _ => g,
    }
}

impl Git {
    pub(crate) fn env(mut self, key: &'static str, value: impl Into<OsString>) -> Self {
        self.env.push((key, value.into()));
        self
    }

    /// Use this index file instead of the repository's own.
    pub(crate) fn index(self, index: Option<&Path>) -> Self {
        match index {
            Some(path) => self.env("GIT_INDEX_FILE", path),
            None => self,
        }
    }

    fn input(mut self, data: Vec<u8>) -> Self {
        self.input = Some(data);
        self
    }

    pub(crate) fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The subcommand, for messages: `commit` in `git -c k=v commit -m …`.
    fn subcommand(&self) -> String {
        let mut args = self.args.iter();
        while let Some(a) = args.next() {
            if a == "-c" {
                args.next();
            } else {
                return a.to_string_lossy().into_owned();
            }
        }
        String::new()
    }

    /// Stdout of a command that has to succeed.
    pub(crate) fn stdout(self) -> Result<Vec<u8>> {
        let what = self.subcommand();
        let out = self.run().map_err(|f| anyhow!(f.describe(&what)))?;
        if !out.success {
            bail!("git {what} failed: {}", summary(&out.stderr));
        }
        Ok(out.stdout)
    }

    /// Trimmed stdout of a command that has to succeed.
    pub(crate) fn text(self) -> Result<String> {
        let out = self.stdout()?;
        Ok(String::from_utf8_lossy(&out).trim().to_string())
    }

    /// A question git answers by exiting non-zero for "no": trimmed stdout, or
    /// `None`. Only a git that couldn't run at all is an error.
    pub(crate) fn lookup(self) -> Result<Option<String>> {
        let what = self.subcommand();
        let out = self.run().map_err(|f| anyhow!(f.describe(&what)))?;
        Ok(out
            .success
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()))
    }

    /// Run a diagnostic git probe, preserving trimmed stderr on non-zero exit
    /// so callers can distinguish I/O or permission failures from missing objects.
    pub(crate) fn probe_outcome(self) -> Result<std::result::Result<String, String>> {
        let what = self.subcommand();
        let out = self.run().map_err(|f| anyhow!(f.describe(&what)))?;
        if out.success {
            Ok(Ok(String::from_utf8_lossy(&out.stdout).trim().to_string()))
        } else {
            Ok(Err(out.stderr))
        }
    }

    fn run(self) -> Result<Output, Failure> {
        if !self.dir.is_dir() {
            // Spawning in a missing folder also reports NotFound, which would
            // otherwise read as "git isn't installed".
            return Err(Failure::Io(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} doesn't exist", self.dir.display()),
            )));
        }
        let mut cmd = Command::new(git_program());
        cmd.args(&self.args)
            .current_dir(&self.dir)
            .stdin(if self.input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for key in FOREIGN_REPO_ENV {
            cmd.env_remove(key);
        }
        // Never ask. No terminal prompt, no askpass program, no credential
        // manager window, no editor; don't take optional locks that could trip
        // up another git tool the writer has open on the same book.
        cmd.env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "")
            .env("GCM_INTERACTIVE", "never")
            .env("GIT_EDITOR", ":")
            .env("GIT_SEQUENCE_EDITOR", ":")
            .env("GIT_OPTIONAL_LOCKS", "0");
        #[cfg(test)]
        tests::hermetic(&mut cmd);
        for (key, value) in &self.env {
            cmd.env(key, value);
        }
        // Its own process group: a timeout can kill git and whatever it
        // started (ssh, a credential helper) together, and the terminal the
        // editor owns won't hand them keystrokes.
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }

        let mut child = cmd.spawn().map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => Failure::Missing,
            _ => Failure::Io(e),
        })?;
        if let (Some(data), Some(mut stdin)) = (self.input, child.stdin.take()) {
            thread::spawn(move || {
                let _ = stdin.write_all(&data);
            });
        }
        let pid = child.id();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(child.wait_with_output());
        });
        match rx.recv_timeout(self.timeout) {
            Ok(Ok(out)) => Ok(Output {
                success: out.status.success(),
                stdout: out.stdout,
                stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            }),
            Ok(Err(e)) => Err(Failure::Io(e)),
            Err(RecvTimeoutError::Timeout) => {
                kill_tree(pid);
                // Give the waiter a moment to reap it; don't wait on it forever.
                let _ = rx.recv_timeout(Duration::from_secs(2));
                Err(Failure::TimedOut(self.timeout))
            }
            Err(RecvTimeoutError::Disconnected) => Err(Failure::Io(io::Error::other(
                "lost track of the git process",
            ))),
        }
    }
}

/// Kill a git process and everything it started.
fn kill_tree(pid: u32) {
    #[cfg(unix)]
    if let Ok(group) = i32::try_from(pid)
        && group > 0
    {
        // Git was spawned with process_group(0), making its PID the group ID.
        // Signal that group directly: minimal appliances need not install an
        // external `kill` executable, and PATH must not decide timeout cleanup.
        // SAFETY: killpg takes integer identifiers only; positive group IDs
        // avoid the special zero/negative process-selection semantics.
        unsafe { libc::killpg(group, libc::SIGKILL) };
    }
    #[cfg(windows)]
    let mut cmd = {
        let mut c = Command::new("taskkill");
        c.args(["/F", "/T", "/PID", &pid.to_string()]);
        c
    };
    #[cfg(windows)]
    let _ = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    #[cfg(not(any(unix, windows)))]
    let _ = pid;
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use chrono::{Datelike, NaiveDate, TimeZone, Weekday};
    use std::io::Read;
    use std::net::TcpListener;
    use std::time::Instant;

    /// Tests never read the machine's own git config (identity, signing,
    /// hooks, default branch) — each repository is exactly what the test made.
    pub(super) fn hermetic(cmd: &mut Command) {
        static CONFIG: OnceLock<PathBuf> = OnceLock::new();
        let path = CONFIG.get_or_init(|| {
            let p = std::env::temp_dir().join("grimoire-sessions-test.gitconfig");
            let _ = fs::write(
                &p,
                "[core]\n\texcludesFile = grimoire-test-no-global-ignore\n",
            );
            p
        });
        cmd.env("GIT_CONFIG_GLOBAL", path)
            .env("GIT_CONFIG_NOSYSTEM", "1");
        for key in [
            "GIT_AUTHOR_NAME",
            "GIT_AUTHOR_EMAIL",
            "GIT_COMMITTER_NAME",
            "GIT_COMMITTER_EMAIL",
            "EMAIL",
        ] {
            cmd.env_remove(key);
        }
    }

    /// Histories kept outside books land in a test folder, never the
    /// machine's own data folder.
    pub(crate) fn own_data() {
        crate::paths::set_data_dir(
            std::env::temp_dir().join(format!("grimoire-sessions-data-{}", std::process::id())),
        );
    }

    pub(crate) fn temp_dir(tag: &str) -> PathBuf {
        own_data();
        tempfile::Builder::new()
            .prefix(&format!("grimoire-sessions-{tag}-"))
            .tempdir()
            .unwrap()
            .keep()
    }

    pub(crate) fn clean_book(root: &Path) {
        let repo = outside_dir(root).unwrap();
        if repo.is_symlink() {
            fs::remove_file(&repo).unwrap();
        } else {
            fs::remove_dir_all(&repo).unwrap();
        }
        fs::remove_dir_all(root).unwrap();
        assert_eq!(
            repo.symlink_metadata().unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert!(!root.exists());
    }

    #[test]
    fn r14_two_projects_with_the_same_tag_are_independent() {
        let first = temp_dir("same-tag");
        write(&first, "scene", "Ice");
        let second = temp_dir("same-tag");
        let words = fs::read_to_string(first.join("scene"));
        cleanup(&[&first, &second]);
        assert_eq!(words.unwrap(), "Ice");
    }

    pub(crate) fn cleanup(dirs: &[&Path]) {
        for d in dirs {
            let _ = fs::remove_dir_all(d);
        }
    }

    pub(crate) fn write(root: &Path, rel: &str, body: &str) {
        let p = root.join(native_path(rel));
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }

    /// A scene file: frontmatter the word counts must ignore, then the prose.
    fn scene(words: usize) -> String {
        format!(
            "---\ntitle: \"A Scene\"\npov: Wren\nstatus: draft\n---\n\n{}\n",
            prose(words)
        )
    }

    fn prose(words: usize) -> String {
        (0..words)
            .map(|i| format!("w{i}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    const A1: &str = "manuscript/01-Act-One/01-Chapter-One/01-Scene-One.md";
    const A2: &str = "manuscript/02-Act-Two/04-Chapter-Four/01-Scene-One.md";
    const A3: &str = "manuscript/03-Act-Three/07-Chapter-Seven/01-Scene-One.md";
    const WREN: &str = "notes/01-Characters/wren.md";

    #[test]
    fn r3_path_swap() {
        let Some(d) = book("swap-paths") else {
            return;
        };
        write(&d, A1, "Red.");
        write(&d, A2, "Blue.");
        enable(&d).unwrap();
        let then = sessions(&d, 1).unwrap().remove(0).hash;
        write(&d, A2, "Red.");
        write(&d, A1, "Blue.");
        let now = || where_now(&d, &then, &native_path(A1)).unwrap();
        assert_eq!(now(), Some(native_path(A2)));
        commit_session(&d, Local::now()).unwrap().unwrap();
        assert_eq!(now(), Some(native_path(A2)));
        let repo = outside_dir(&d).unwrap();
        cleanup(&[&d, &repo]);
    }

    #[test]
    fn r4_follow_a_closed_exchange_of_three_scenes() {
        let Some(d) = book("three-paths") else {
            return;
        };
        for (at, text) in [(A1, "Red."), (A2, "Blue."), (A3, "Green.")] {
            write(&d, at, text);
        }
        enable(&d).unwrap();
        let then = sessions(&d, 1).unwrap().remove(0).hash;
        for (at, text) in [(A1, "Green."), (A2, "Red."), (A3, "Blue.")] {
            write(&d, at, text);
        }
        for committed in [false, true] {
            if committed {
                commit_session(&d, Local::now()).unwrap().unwrap();
            }
            for (from, to) in [(A1, A2), (A2, A3), (A3, A1)] {
                assert_eq!(
                    where_now(&d, &then, &native_path(from)).unwrap(),
                    Some(native_path(to))
                );
            }
        }
        let repo = outside_dir(&d).unwrap();
        cleanup(&[&d, &repo]);
    }

    /// Each scene takes the name that the one before it just gave up.
    #[test]
    fn scenes_that_each_moved_up_one_name_are_found() {
        let Some(d) = book("names-in-a-row") else {
            return;
        };
        let at = |name: &str| format!("manuscript/{name}.md");
        for (name, text) in [("a", "Red."), ("b", "Blue."), ("c", "Green.")] {
            write(&d, &at(name), text);
        }
        enable(&d).unwrap();
        let then = sessions(&d, 1).unwrap().remove(0).hash;
        for (from, to) in [("c", "d"), ("b", "c"), ("a", "b")] {
            let path = |name| d.join(native_path(&at(name)));
            fs::rename(path(from), path(to)).unwrap();
        }
        for committed in [false, true] {
            if committed {
                commit_session(&d, Local::now()).unwrap().unwrap();
            }
            for (from, to) in [("a", "b"), ("b", "c"), ("c", "d")] {
                assert_eq!(
                    where_now(&d, &then, &native_path(&at(from))).unwrap(),
                    Some(native_path(&at(to))),
                    "{from}, {committed}"
                );
            }
        }
        let repo = outside_dir(&d).unwrap();
        cleanup(&[&d, &repo]);
    }

    /// One was copied and then written anew, and another was deleted. Neither moved.
    #[test]
    fn a_scene_that_was_copied_and_written_anew_is_where_it_was() {
        let Some(d) = book("copied-in-a-row") else {
            return;
        };
        let at = |name: &str| format!("manuscript/{name}.md");
        write(&d, &at("a"), "Red.");
        write(&d, &at("b"), "Blue.");
        enable(&d).unwrap();
        let then = sessions(&d, 1).unwrap().remove(0).hash;
        write(&d, &at("c"), "Blue.");
        write(&d, &at("b"), "Yellow.");
        fs::remove_file(d.join(native_path(&at("a")))).unwrap();
        commit_session(&d, Local::now()).unwrap().unwrap();
        let now = |name| where_now(&d, &then, &native_path(&at(name))).unwrap();
        assert_eq!(now("a"), None);
        assert_eq!(now("b"), Some(native_path(&at("b"))));
        let repo = outside_dir(&d).unwrap();
        cleanup(&[&d, &repo]);
    }

    #[test]
    fn r4_follow_the_selected_parent_through_a_merge() {
        let Some(d) = book("merge-path") else { return };
        write(&d, A1, &scene(60));
        fs::remove_file(d.join(A2)).unwrap();
        fs::remove_file(d.join(A3)).unwrap();
        enable(&d).unwrap();
        let then = sessions(&d, 1).unwrap().remove(0).hash;
        fs::create_dir_all(d.join(A2).parent().unwrap()).unwrap();
        fs::rename(d.join(A1), d.join(A2)).unwrap();
        commit_session(&d, Local::now()).unwrap().unwrap();
        let first = git(&d, ["rev-parse", "HEAD"]).text().unwrap();
        let side = {
            let tree = git(&d, ["rev-parse", &format!("{then}^{{tree}}")])
                .text()
                .unwrap();
            git(
                &d,
                [
                    "-c",
                    "user.name=Test Writer",
                    "-c",
                    "user.email=writer@example.invalid",
                    "commit-tree",
                    &tree,
                    "-p",
                    &then,
                    "-m",
                    "Other branch",
                ],
            )
            .text()
            .unwrap()
        };
        fs::create_dir_all(d.join(A3).parent().unwrap()).unwrap();
        fs::rename(d.join(A2), d.join(A3)).unwrap();
        commit_session(&d, Local::now()).unwrap().unwrap();
        let tree = git(&d, ["rev-parse", "HEAD^{tree}"]).text().unwrap();
        let merge = git(
            &d,
            [
                "-c",
                "user.name=Test Writer",
                "-c",
                "user.email=writer@example.invalid",
                "commit-tree",
                &tree,
                "-p",
                &first,
                "-p",
                &side,
                "-m",
                "Merge",
            ],
        )
        .text()
        .unwrap();
        git(&d, ["update-ref", "HEAD", &merge]).stdout().unwrap();
        assert_eq!(
            where_now(&d, &then, &native_path(A1)).unwrap(),
            Some(native_path(A3))
        );
        let repo = outside_dir(&d).unwrap();
        cleanup(&[&d, &repo]);
    }

    #[test]
    fn r5_a_merge_follows_the_parent_that_kept_the_scene() {
        let Some(d) = book("merge-survivor") else {
            return;
        };
        write(&d, A1, &scene(60));
        fs::remove_file(d.join(A2)).unwrap();
        fs::remove_file(d.join(A3)).unwrap();
        enable(&d).unwrap();
        let then = sessions(&d, 1).unwrap().remove(0).hash;
        fs::remove_file(d.join(A1)).unwrap();
        commit_session(&d, Local::now()).unwrap().unwrap();
        let deleted = git(&d, ["rev-parse", "HEAD"]).text().unwrap();
        write(&d, A2, &scene(60));
        commit_session(&d, Local::now()).unwrap().unwrap();
        let tree = git(&d, ["rev-parse", "HEAD^{tree}"]).text().unwrap();
        let commit = |parents: &[&str]| {
            let mut args = vec![
                "-c",
                "user.name=Test Writer",
                "-c",
                "user.email=writer@example.invalid",
                "commit-tree",
                &tree,
                "-m",
                "Scene kept",
            ];
            for parent in parents {
                args.extend(["-p", parent]);
            }
            git(&d, args).text().unwrap()
        };
        let renamed = commit(&[&then]);
        let merged = commit(&[&deleted, &renamed]);
        git(&d, ["update-ref", "HEAD", &merged]).stdout().unwrap();
        assert_eq!(
            where_now(&d, &then, &native_path(A1)).unwrap(),
            Some(native_path(A2))
        );
        let repo = outside_dir(&d).unwrap();
        cleanup(&[&d, &repo]);
    }

    #[test]
    fn r4_a_broken_history_walk_reports_the_error() {
        let Some(d) = book("missing-parent") else {
            return;
        };
        write(&d, A1, "First.");
        enable(&d).unwrap();
        let then = sessions(&d, 1).unwrap().remove(0).hash;
        write(&d, A1, "Second.");
        commit_session(&d, Local::now()).unwrap().unwrap();
        let parent = git(&d, ["rev-parse", "HEAD"]).text().unwrap();
        write(&d, A1, "Third.");
        commit_session(&d, Local::now()).unwrap().unwrap();
        let repo = outside_dir(&d).unwrap();
        fs::remove_file(repo.join("objects").join(&parent[..2]).join(&parent[2..])).unwrap();
        let result = where_now(&d, &then, &native_path(A1));
        assert!(format!("{:#}", result.unwrap_err()).contains("rev-list"));
        cleanup(&[&d, &repo]);
    }

    #[test]
    fn moving_the_cursor_alone_is_not_a_session() {
        let Some(d) = book("cursor-only") else { return };
        enable(&d).unwrap();
        assert!(!has_writing(&d), "nothing yet");
        write(&d, ".grimoire/resume.md", "---\nscene: x\nline: 3\n---\n");
        assert!(!has_writing(&d), "only where the cursor is");
        write(&d, A1, &scene(12));
        assert!(has_writing(&d), "words changed");
        assert!(!has_remote(&d));
        clean_book(&d);
    }

    /// A session remembers where a scene was then. Coming back to it, it's
    /// found wherever it has gone since, or known to be gone.
    #[test]
    fn a_scene_is_found_again_wherever_it_went() {
        let Some(d) = book("where-now") else { return };
        enable(&d).unwrap();
        write(&d, A1, &scene(60));
        commit_session(&d, Local::now()).unwrap().unwrap();
        let then = sessions(&d, 1).unwrap().remove(0).hash;
        let now = || where_now(&d, &then, Path::new(&native_path(A1))).unwrap();
        assert_eq!(now(), Some(native_path(A1)), "still where it was");

        // Renamed, carried into another chapter and worked on since, all of
        // it after the last session.
        let moved = "manuscript/02-Act-Two/04-Chapter-Four/02-The-Crossing.md";
        fs::rename(d.join(native_path(A1)), d.join(native_path(moved))).unwrap();
        write(&d, moved, &format!("{}\nOne more line.\n", scene(60)));
        let before = writing(&d);
        assert_eq!(now(), Some(native_path(moved)));
        assert_eq!(writing(&d), before, "looking changes nothing");
        assert!(
            commit_session(&d, Local::now()).unwrap().is_some(),
            "nor does it take the next session's changes"
        );

        // In the Trash is gone, for the book.
        let trash = d.join(".grimoire/trash/02-The-Crossing.md");
        fs::rename(d.join(native_path(moved)), trash).unwrap();
        assert_eq!(now(), None);
        clean_book(&d);
    }

    /// A timeline records what is in the Trash as well.
    #[test]
    fn r7c_history_stops_outside_writing() {
        let Some(d) = book("outside-writing") else {
            return;
        };
        run(&d, &["init", "-q", "."]);
        write(&d, A1, &scene(60));
        enable(&d).unwrap();
        let then = sessions(&d, 1).unwrap().remove(0).hash;
        fs::create_dir_all(d.join("scratch")).unwrap();
        fs::rename(d.join(native_path(A1)), d.join("scratch/leaf.md")).unwrap();
        let found = where_now(&d, &then, &native_path(A1)).unwrap();
        cleanup(&[&d]);
        assert_eq!(found, None);
    }

    #[test]
    fn r2_an_ignored_move_in_the_timeline() {
        let Some(d) = book("r2-hidden") else { return };
        write(&d, A1, &scene(60));
        write(&d, ".gitignore", "*\n");
        crate::timeline::enable(&d).unwrap();
        let then = sessions(&d, 1).unwrap().remove(0).hash;
        let new = native_path("manuscript/New.md");
        fs::rename(d.join(native_path(A1)), d.join(&new)).unwrap();
        let found = where_now(&d, &then, &native_path(A1)).unwrap();
        let repo = outside_dir(&d).unwrap();
        cleanup(&[&d, &repo]);
        assert_eq!(found, Some(new));
    }

    #[test]
    fn r2_a_deleted_scene_is_not_its_replacement() {
        let Some(d) = book("r2-deleted") else { return };
        write(&d, A1, &scene(60));
        enable(&d).unwrap();
        let then = sessions(&d, 1).unwrap().remove(0).hash;
        fs::remove_file(d.join(native_path(A1))).unwrap();
        commit_session(&d, Local::now()).unwrap().unwrap();
        write(&d, A1, "Light on the sea.\n");
        commit_session(&d, Local::now()).unwrap().unwrap();
        let found = where_now(&d, &then, &native_path(A1)).unwrap();
        let repo = outside_dir(&d).unwrap();
        cleanup(&[&d, &repo]);
        assert_eq!(found, None);
    }

    /// The copy was there before the scene went, so it isn't the scene.
    #[test]
    fn a_deleted_scene_is_not_its_copy() {
        let Some(d) = book("deleted-copy") else {
            return;
        };
        write(&d, A1, &scene(60));
        enable(&d).unwrap();
        let then = sessions(&d, 1).unwrap().remove(0).hash;
        write(&d, "manuscript/Copy.md", &scene(60));
        commit_session(&d, Local::now()).unwrap().unwrap();
        fs::remove_file(d.join(native_path(A1))).unwrap();
        let now = || where_now(&d, &then, &native_path(A1)).unwrap();
        let before = now();
        commit_session(&d, Local::now()).unwrap().unwrap();
        let after = now();
        let repo = outside_dir(&d).unwrap();
        cleanup(&[&d, &repo]);
        assert_eq!((before, after), (None, None));
    }

    #[test]
    fn a_scene_in_the_trash_of_a_timeline_is_gone() {
        let Some(d) = book("where-trash") else { return };
        write(&d, A1, &scene(60));
        crate::timeline::enable(&d).unwrap();
        let then = sessions(&d, 1).unwrap().remove(0).hash;
        let trash = d.join(".grimoire/trash/01-Scene-One.md");
        fs::rename(d.join(native_path(A1)), trash).unwrap();
        crate::timeline::record(&d, &crate::timeline::Entry::Save)
            .unwrap()
            .unwrap();
        assert_eq!(where_now(&d, &then, &native_path(A1)).unwrap(), None);
        let repo = outside_dir(&d).unwrap();
        cleanup(&[&d, &repo]);
    }

    #[test]
    fn a_scene_renamed_and_then_rewritten_is_found_again() {
        let Some(d) = book("where-rewritten") else {
            return;
        };
        write(&d, A1, &scene(60));
        enable(&d).unwrap();
        let then = sessions(&d, 1).unwrap().remove(0).hash;
        let moved = "manuscript/01-Act-One/01-Chapter-One/01-The-Crossing.md";
        fs::rename(d.join(native_path(A1)), d.join(native_path(moved))).unwrap();
        commit_session(&d, Local::now()).unwrap().unwrap();
        write(&d, moved, "Nothing here is what it said before.\n");
        commit_session(&d, Local::now()).unwrap().unwrap();
        let now = || where_now(&d, &then, &native_path(A1)).unwrap();
        assert_eq!(now(), Some(native_path(moved)));

        // Another scene takes the old name. It isn't the one that was there.
        write(&d, A1, "Somebody else's page.\n");
        assert_eq!(now(), Some(native_path(moved)));
        fs::remove_file(d.join(native_path(moved))).unwrap();
        assert_eq!(now(), None);
        let repo = outside_dir(&d).unwrap();
        cleanup(&[&d, &repo]);
    }

    #[expect(
        clippy::print_stderr,
        reason = "this test fixture explains a skip when git is unavailable"
    )]
    /// A folder shaped like `grimoire new` leaves it, or `None` (with a note)
    /// when there's no git to test against.
    fn book(tag: &str) -> Option<PathBuf> {
        if !git_available() {
            eprintln!("skipping {tag}: git isn't installed");
            return None;
        }
        let d = temp_dir(tag);
        write(&d, "novel.toml", "title = \"Test\"\npart_label = \"Act\"\n");
        write(&d, A1, &scene(10));
        write(&d, A2, &scene(0));
        write(&d, A3, &scene(0));
        write(&d, WREN, "---\nrole: lead\n---\nWren keeps the archive.\n");
        write(&d, ".grimoire/trash/01-Old-Scene.md", "words nobody wanted");
        write(&d, ".grimoire/progress.toml", "today = 0\n");
        write(&d, ".grimoire/resume.md", "Act One, Scene One\n");
        write(&d, ".gitignore", ".grimoire/\n");
        Some(d)
    }

    /// Every file of the writing — everything but `.git` and `.grimoire` —
    /// byte for byte, to prove history work never touched it.
    fn writing(root: &Path) -> BTreeSet<(String, Vec<u8>)> {
        fn walk(root: &Path, dir: &Path, out: &mut BTreeSet<(String, Vec<u8>)>) {
            for e in fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                let name = e.file_name().to_string_lossy().to_string();
                if name == ".git" || name == ".grimoire" {
                    continue;
                }
                if p.is_dir() {
                    walk(root, &p, out);
                } else {
                    let rel = p.strip_prefix(root).unwrap().to_string_lossy().to_string();
                    out.insert((rel, fs::read(&p).unwrap()));
                }
            }
        }
        let mut out = BTreeSet::new();
        walk(root, root, &mut out);
        out
    }

    #[test]
    fn a_new_history_lives_outside_the_book() {
        let Some(d) = book("outside") else { return };
        enable(&d).unwrap();
        assert!(
            !d.join(".git").exists(),
            "nothing a sync client could corrupt"
        );
        let repo = outside_dir(&d).expect("the book has an id");
        assert!(repo.join("HEAD").is_file(), "{}", repo.display());
        assert!(repo.starts_with(crate::paths::data_dir()));
        write(&d, A1, &scene(40));
        assert!(commit_session(&d, tuesday_evening()).unwrap().is_some());
        assert_eq!(sessions(&d, 10).unwrap().len(), 2);
        assert!(!d.join(".git").exists());
        cleanup(&[&d, &repo]);
    }

    #[test]
    fn an_older_books_history_moves_out_and_the_writing_is_untouched() {
        let Some(d) = book("move-out") else { return };
        run(&d, &["init", "-q", "."]);
        enable(&d).unwrap();
        write(&d, A1, &scene(30));
        commit_session(&d, tuesday_evening()).unwrap();
        assert!(history_in_book(&d));
        let before = writing(&d);
        let count = sessions(&d, 10).unwrap().len();

        let repo = move_history_out(&d).unwrap();
        assert!(!d.join(".git").exists(), "moved out");
        assert!(!history_in_book(&d));
        let trashed: Vec<String> = fs::read_dir(d.join(".grimoire/trash"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert!(
            trashed.iter().any(|n| n.starts_with(".git-moved-out-")),
            "kept in the trash: {trashed:?}"
        );
        assert_eq!(writing(&d), before, "the writing is byte-identical");
        assert!(is_enabled(&d));
        assert_eq!(
            sessions(&d, 10).unwrap().len(),
            count,
            "every session came along"
        );
        write(&d, A2, &scene(20));
        assert!(commit_session(&d, tuesday_evening()).unwrap().is_some());
        assert!(!d.join(".git").exists(), "and new ones land outside");
        cleanup(&[&d, &repo]);
    }

    #[test]
    fn a_damaged_history_is_left_where_it_is_and_nothing_is_touched() {
        let Some(d) = book("damaged") else { return };
        run(&d, &["init", "-q", "."]);
        enable(&d).unwrap();
        // What a sync client can leave: an object the commit needs, gone.
        let tree = run(&d, &["rev-parse", "HEAD^{tree}"]);
        let obj = d.join(".git/objects").join(&tree[..2]).join(&tree[2..]);
        fs::remove_file(&obj).unwrap();
        let before = writing(&d);
        let err = move_history_out(&d).unwrap_err().to_string();
        assert!(err.contains("damaged"), "{err}");
        assert!(d.join(".git").is_dir(), "left where it is");
        assert_eq!(writing(&d), before, "the writing is byte-identical");
        assert!(
            outside_dir(&d).is_none_or(|r| !r.exists()),
            "nothing half-made outside"
        );
        cleanup(&[&d]);
    }

    #[test]
    fn a_copied_book_keeps_out_of_the_originals_history() {
        let Some(a) = book("original") else { return };
        enable(&a).unwrap();
        let repo_a = outside_dir(&a).unwrap();
        let b = temp_dir("copy");
        copy_tree(&a, &b).unwrap();
        assert!(!is_enabled(&b), "the copy isn't the original's history");
        enable(&b).unwrap();
        let repo_b = outside_dir(&b).unwrap();
        assert_ne!(repo_a, repo_b, "a history of its own");
        write(&b, A1, &scene(50));
        commit_session(&b, tuesday_evening()).unwrap();
        assert_eq!(
            sessions(&a, 10).unwrap().len(),
            1,
            "the original's history is as it was"
        );
        assert_eq!(sessions(&b, 10).unwrap().len(), 2);
        cleanup(&[&a, &b, &repo_a, &repo_b]);
    }

    #[test]
    fn copied_id_whitespace_does_not_steal_history() {
        let Some(a) = book("maj-c-018-orig") else {
            return;
        };
        enable(&a).unwrap();
        let repo_a = outside_dir(&a).unwrap();
        let head_a = head_commit(&a).unwrap();
        let marker_path = repo_a.join("grimoire-book");
        let marker_a = fs::read_to_string(&marker_path).unwrap();
        let id_a = fs::read_to_string(id_file(&a)).unwrap();

        // 1. Copy the live project and remove the trailing LF from the copied ID.
        let b = temp_dir("maj-c-018-copy");
        copy_tree(&a, &b).unwrap();
        fs::write(id_file(&b), id_a.trim()).unwrap();

        assert!(
            !is_enabled(&b),
            "copy with trimmed ID must not claim the original's history"
        );
        assert_eq!(
            fs::read_to_string(&marker_path).unwrap(),
            marker_a,
            "original marker must stay intact"
        );
        enable(&b).unwrap();
        let repo_b = outside_dir(&b).unwrap();
        assert_ne!(repo_a, repo_b, "copy must get its own repository");
        write(&b, A1, &scene(50));
        commit_session(&b, tuesday_evening()).unwrap();
        assert_eq!(
            head_commit(&a).unwrap(),
            head_a,
            "original HEAD must stay intact"
        );
        assert_eq!(fs::read_to_string(&marker_path).unwrap(), marker_a);
        assert_eq!(fs::read_to_string(id_file(&a)).unwrap(), id_a);

        // 2. Unreadable or missing marker must not grant ownership.
        let c = temp_dir("maj-c-018-unreadable-marker");
        copy_tree(&a, &c).unwrap();
        fs::remove_file(&marker_path).unwrap();
        assert!(
            !claims(&repo_a, &c),
            "missing marker must not grant ownership"
        );
        fs::create_dir(&marker_path).unwrap();
        assert!(
            !claims(&repo_a, &c),
            "unreadable directory marker must not grant ownership"
        );
        fs::remove_dir(&marker_path).unwrap();
        fs::write(&marker_path, &marker_a).unwrap();

        // 3. A genuine move retains history and updates the marker.
        let moved = temp_dir("maj-c-018-moved");
        fs::remove_dir_all(&moved).unwrap();
        fs::rename(&a, &moved).unwrap();
        assert!(is_enabled(&moved), "genuine move must retain history");
        assert_eq!(outside_dir(&moved).unwrap(), repo_a);
        assert_eq!(head_commit(&moved).unwrap(), head_a);
        assert_eq!(
            PathBuf::from(fs::read_to_string(&marker_path).unwrap().trim()),
            fs::canonicalize(&moved).unwrap()
        );

        cleanup(&[&moved, &b, &c, &repo_a, &repo_b]);
    }

    #[test]
    fn a_signing_setup_never_stops_a_session_being_kept() {
        let Some(d) = book("rv-gpgsign") else { return };
        enable(&d).unwrap();
        let repo = outside_dir(&d);
        // A writer who signs their code commits, with the signer missing.
        run(&d, &["config", "commit.gpgsign", "true"]);
        run(
            &d,
            &["config", "gpg.program", "grimoire-test-no-such-signer"],
        );
        write(&d, A1, &scene(25));
        assert!(commit_session(&d, tuesday_evening()).unwrap().is_some());
        assert_eq!(sessions(&d, 10).unwrap().len(), 2);
        match repo {
            Some(r) => cleanup(&[&d, &r]),
            None => cleanup(&[&d]),
        }
    }

    #[test]
    fn a_book_without_parts_counts_chapters() {
        let Some(d) = book("rv-chapters-noun") else {
            return;
        };
        enable(&d).unwrap();
        let repo = outside_dir(&d);
        // No parts here: chapters sit straight under the manuscript.
        for (i, ch) in ["01-Chapter-One", "02-Chapter-Two", "03-Chapter-Three"]
            .iter()
            .enumerate()
        {
            write(&d, &format!("manuscript/{ch}/01-Scene.md"), &scene(i + 1));
        }
        let got = pending_label(&d, tuesday_evening()).unwrap().unwrap();
        commit_session(&d, tuesday_evening()).unwrap();
        assert_eq!(got, "Tuesday evening · 3 chapters · 6 words");
        // And the part label still names parts when there are parts.
        write(&d, A1, &scene(11));
        write(&d, A2, &scene(1));
        write(&d, A3, &scene(1));
        let got = pending_label(&d, tuesday_evening()).unwrap().unwrap();
        commit_session(&d, tuesday_evening()).unwrap();
        assert_eq!(got, "Tuesday evening · 3 acts · 3 words");
        match repo {
            Some(r) => cleanup(&[&d, &r]),
            None => cleanup(&[&d]),
        }
    }

    /// A fixed local time; the label reads the wall clock, so no time zone
    /// can change what these tests expect.
    fn at(month: u32, day: u32, hour: u32, minute: u32) -> DateTime<Local> {
        let naive = NaiveDate::from_ymd_opt(2026, month, day)
            .unwrap()
            .and_hms_opt(hour, minute, 0)
            .unwrap();
        Local.from_local_datetime(&naive).earliest().unwrap()
    }

    fn naive(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 9, day)
            .unwrap()
            .and_hms_opt(hour, minute, 0)
            .unwrap()
    }

    /// Tuesday 15 September 2026, 7:30 p.m.
    fn tuesday_evening() -> DateTime<Local> {
        at(9, 15, 19, 30)
    }

    fn run(root: &Path, args: &[&str]) -> String {
        git(root, args.iter().copied()).text().unwrap()
    }

    fn committed_files(root: &Path) -> Vec<String> {
        run(root, &["ls-tree", "-r", "--name-only", "HEAD"])
            .lines()
            .map(String::from)
            .collect()
    }

    fn tally(acts: &[&str], notes: bool, before: usize, after: usize) -> Tally {
        Tally {
            acts: acts.iter().map(|a| a.to_string()).collect(),
            notes,
            words_before: before,
            words_after: after,
            in_parts: true,
        }
    }

    // --- pure pieces --------------------------------------------------------

    #[test]
    fn parts_of_the_day_turn_over_on_the_hour() {
        assert_eq!(
            NaiveDate::from_ymd_opt(2026, 9, 15).unwrap().weekday(),
            Weekday::Tue
        );
        let cases = [
            (naive(15, 5, 0), "Tuesday morning"),
            (naive(15, 11, 59), "Tuesday morning"),
            (naive(15, 12, 0), "Tuesday lunchtime"),
            (naive(15, 13, 59), "Tuesday lunchtime"),
            (naive(15, 14, 0), "Tuesday afternoon"),
            (naive(15, 16, 59), "Tuesday afternoon"),
            (naive(15, 17, 0), "Tuesday evening"),
            (naive(15, 20, 59), "Tuesday evening"),
            (naive(15, 21, 0), "Tuesday night"),
            (naive(15, 23, 59), "Tuesday night"),
            // Past midnight is still the night before...
            (naive(16, 0, 0), "Tuesday night"),
            (naive(16, 4, 59), "Tuesday night"),
            // ...until morning.
            (naive(16, 5, 0), "Wednesday morning"),
        ];
        for (when, want) in cases {
            assert_eq!(when_phrase(when), want, "at {when}");
        }
    }

    #[test]
    fn numbers_get_thousands_separators() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1000), "1,000");
        assert_eq!(thousands(1240), "1,240");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(words(1), "1 word");
        assert_eq!(words(12_000), "12,000 words");
    }

    #[test]
    fn labels_read_like_a_diary() {
        let eve = naive(15, 19, 30);
        assert_eq!(
            label(eve, &tally(&["02-Act-Two"], false, 300, 1540), "act"),
            "Tuesday evening · Act Two · 1,240 words"
        );
        assert_eq!(
            label(eve, &tally(&["02-Act-Two"], false, 0, 1), "act"),
            "Tuesday evening · Act Two · 1 word"
        );
        assert_eq!(
            label(eve, &tally(&["02-Act-Two"], true, 1000, 688), "act"),
            "Tuesday evening · Act Two · revised, 312 words cut"
        );
        assert_eq!(
            label(eve, &tally(&["02-Act-Two"], false, 500, 500), "act"),
            "Tuesday evening · Act Two · revised"
        );
        assert_eq!(
            label(eve, &tally(&[], true, 0, 0), "act"),
            "Tuesday evening · notes"
        );
        assert_eq!(
            label(
                naive(15, 9, 0),
                &tally(&["01-Act-One", "02-Act-Two"], true, 10, 60),
                "act"
            ),
            "Tuesday morning · Act One and Act Two · 50 words"
        );
        assert_eq!(
            label(
                eve,
                &tally(
                    &["01-Act-One", "02-Act-Two", "03-Act-Three"],
                    false,
                    10,
                    1010
                ),
                "act"
            ),
            "Tuesday evening · 3 acts · 1,000 words"
        );
        assert_eq!(
            label(
                eve,
                &tally(
                    &[
                        "01-part-one",
                        "02-part-two",
                        "03-part-three",
                        "04-part-four"
                    ],
                    false,
                    9,
                    1
                ),
                "part"
            ),
            "Tuesday evening · 4 parts · revised, 8 words cut"
        );
        // A scene straight under manuscript/ stands for itself.
        assert_eq!(
            label(eve, &tally(&["00-Prologue.md"], false, 0, 200), "act"),
            "Tuesday evening · Prologue · 200 words"
        );
        assert_eq!(
            label(
                eve,
                &tally(&["27-Chapter-Twenty-Seven"], false, 0, 2),
                "act"
            ),
            "Tuesday evening · Chapter Twenty-Seven · 2 words"
        );
        // Nothing a writer would call writing: just when.
        assert_eq!(
            label(eve, &tally(&[], false, 0, 0), "act"),
            "Tuesday evening"
        );
    }

    #[test]
    fn frontmatter_is_not_words() {
        assert_eq!(
            body_words("---\ntitle: \"Three Word Title\"\npov: Wren\n---\n\nOne two three.\n"),
            3
        );
        assert_eq!(
            body_words("---\r\ntitle: \"Three Word Title\"\r\n---\r\n\r\nOne two three.\r\n"),
            3
        );
        assert_eq!(body_words("\u{feff}---\ntitle: x\n---\nOne two\n"), 2);
        assert_eq!(body_words("No frontmatter here at all\n"), 5);
        // An unclosed block is prose, as the tree treats it.
        assert_eq!(body_words("---\nnot closed\n"), 3);
        assert_eq!(body_words(""), 0);
    }

    #[test]
    fn a_bare_grimoire_line_becomes_the_pair_and_everything_else_stays() {
        assert_eq!(
            gitignore_keeping_resume(".grimoire/\n"),
            ".grimoire/*\n!.grimoire/resume.md\nexports/\n"
        );
        assert_eq!(
            gitignore_keeping_resume("# mine\n*.docx\n.grimoire/\n.DS_Store\n"),
            "# mine\n*.docx\n.grimoire/*\n!.grimoire/resume.md\n.DS_Store\nexports/\n"
        );
        assert_eq!(
            gitignore_keeping_resume(""),
            ".grimoire/*\n!.grimoire/resume.md\nexports/\n"
        );
        assert_eq!(
            gitignore_keeping_resume("*.pdf"),
            "*.pdf\n.grimoire/*\n!.grimoire/resume.md\nexports/\n"
        );
        assert_eq!(
            gitignore_keeping_resume(".grimoire/*\n*.pdf\n"),
            ".grimoire/*\n!.grimoire/resume.md\n*.pdf\nexports/\n"
        );
        assert_eq!(
            gitignore_keeping_resume("!.grimoire/resume.md\n.grimoire/*\n"),
            "!.grimoire/resume.md\n.grimoire/*\n!.grimoire/resume.md\nexports/\n"
        );
        assert_eq!(
            gitignore_keeping_resume("*.pdf\r\n.grimoire/\r\n"),
            "*.pdf\r\n.grimoire/*\r\n!.grimoire/resume.md\r\nexports/\r\n"
        );
        let done = ".grimoire/*\n!.grimoire/resume.md\nexports/\n";
        assert_eq!(
            gitignore_keeping_resume(done),
            done,
            "already right: unchanged"
        );
    }

    #[test]
    fn git_output_parses() {
        let raw =
            b"M\0manuscript/a.md\0R087\0notes/old name.md\0notes/new name.md\0A\0x.md\0D\0y.md\0";
        let e = parse_name_status(raw);
        assert_eq!(e.len(), 4);
        assert_eq!(e[1].status, Status::Renamed);
        assert_eq!(e[1].from.as_deref(), Some("notes/old name.md"));
        assert_eq!(e[1].path, "notes/new name.md");
        assert_eq!((e[2].status, e[3].status), (Status::Added, Status::Deleted));

        let batch = b"abc blob 5\nhello\nHEAD:my scene.md missing\ndef tree 3\nxyz\nfff blob 0\n\n";
        assert_eq!(
            parse_batch(batch, 4),
            vec![Some(b"hello".to_vec()), None, None, Some(Vec::new())]
        );

        let log = "1a2b3c4\x1f1789000000\x1fTuesday evening · Act Two, Act Three · 1,240 words\0\
                   9f8e7d6\x1f1788900000\x1fSession history begins";
        let s = parse_log(log.as_bytes());
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].hash, "1a2b3c4");
        assert_eq!(
            s[0].label,
            "Tuesday evening · Act Two, Act Three · 1,240 words"
        );
        assert_eq!(s[0].when.timestamp(), 1_789_000_000);
        assert_eq!(s[1].label, "Session history begins");
    }

    // --- with real git -----------------------------------------------------

    #[test]
    fn enabling_a_new_book_ignores_machine_state_and_saves_the_first_session() {
        let Some(d) = book("enable") else { return };
        assert!(!is_enabled(&d));
        enable(&d).unwrap();
        assert!(is_enabled(&d));
        assert_eq!(
            fs::read_to_string(d.join(".gitignore")).unwrap(),
            ".grimoire/*\n!.grimoire/resume.md\nexports/\n"
        );
        assert_eq!(run(&d, &["symbolic-ref", "--short", "HEAD"]), "main");

        let history = sessions(&d, 10).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].label, "Session history begins");
        assert!((Local::now() - history[0].when).num_minutes().abs() < 5);

        let files = committed_files(&d);
        for want in [
            A1,
            A2,
            A3,
            WREN,
            "novel.toml",
            ".gitignore",
            ".grimoire/resume.md",
        ] {
            assert!(
                files.iter().any(|f| f == want),
                "{want} should be committed: {files:?}"
            );
        }
        assert!(
            !files
                .iter()
                .any(|f| f.starts_with(".grimoire/trash") || f == ".grimoire/progress.toml")
        );
        // No identity configured anywhere: the fallback signs it.
        assert_eq!(
            run(&d, &["log", "-1", "--format=%an <%ae>"]),
            "Grimoire <grimoire@localhost>"
        );

        // Again changes nothing.
        enable(&d).unwrap();
        assert_eq!(sessions(&d, 10).unwrap().len(), 1);

        // The trash stays out of later sessions; resume.md comes along.
        write(&d, ".grimoire/trash/02-Cut-Chapter.md", "gone");
        write(&d, ".grimoire/resume.md", "Act Two, Scene One\n");
        assert_eq!(
            pending_label(&d, tuesday_evening()).unwrap().as_deref(),
            Some("Tuesday evening")
        );
        commit_session(&d, tuesday_evening()).unwrap().unwrap();
        let files = committed_files(&d);
        assert!(!files.iter().any(|f| f.starts_with(".grimoire/trash")));
        assert_eq!(
            file_at(&d, "HEAD", Path::new(".grimoire/resume.md"))
                .unwrap()
                .as_deref(),
            Some("Act Two, Scene One\n")
        );
        clean_book(&d);
    }

    #[test]
    fn pending_preview_detects_same_size_edits_with_racy_git_timestamps() {
        let d = book("racy-preview").expect("Git is required for this regression");
        enable(&d).unwrap();
        run(&d, &["config", "core.trustctime", "false"]);
        run(&d, &["config", "core.checkStat", "minimal"]);
        let old = std::time::SystemTime::now() - Duration::from_secs(120);
        let stamp = |path: &Path| {
            fs::OpenOptions::new()
                .write(true)
                .open(path)
                .unwrap()
                .set_times(fs::FileTimes::new().set_modified(old))
                .unwrap();
        };
        let source = d.join(native_path(A1));
        stamp(&source);
        stage_all(&d, None).unwrap();
        let index = d.join(run(&d, &["rev-parse", "--git-path", "index"]));
        let original = fs::read_to_string(&source).unwrap();
        let revised = original.replacen("w0", "x0", 1);
        assert_ne!(original, revised);
        assert_eq!(original.len(), revised.len());
        fs::write(&source, &revised).unwrap();
        stamp(&source);
        // Model a coarse/rapid clock: Git must hash content when the source
        // timestamp coincides with the original index timestamp. Copying an
        // index must not turn this racy entry into a falsely trusted stat hit.
        stamp(&index);
        let staged_before = fs::read(&index).unwrap();
        assert!(pending_label(&d, tuesday_evening()).unwrap().is_some());
        assert_eq!(fs::read(&index).unwrap(), staged_before);
        assert_eq!(fs::read_to_string(&source).unwrap(), revised);
        assert_eq!(
            file_at(&d, "HEAD", Path::new(A1)).unwrap().unwrap(),
            original
        );
        assert!(commit_session(&d, tuesday_evening()).unwrap().is_some());
        assert_eq!(
            file_at(&d, "HEAD", Path::new(A1)).unwrap().unwrap(),
            revised
        );
        clean_book(&d);
    }

    #[test]
    fn nothing_changed_means_no_session() {
        let Some(d) = book("unchanged") else { return };
        enable(&d).unwrap();
        assert_eq!(pending_label(&d, tuesday_evening()).unwrap(), None);
        assert_eq!(commit_session(&d, tuesday_evening()).unwrap(), None);
        // Rewriting a file with the same words, or touching only ignored
        // state, isn't a session either.
        fs::write(d.join(native_path(A1)), scene(10)).unwrap();
        write(&d, ".grimoire/progress.toml", "today = 900\n");
        assert_eq!(pending_label(&d, tuesday_evening()).unwrap(), None);
        assert_eq!(commit_session(&d, tuesday_evening()).unwrap(), None);
        assert_eq!(sessions(&d, 10).unwrap().len(), 1);
        clean_book(&d);
    }

    #[test]
    fn plain_copies_are_left_out_only_beside_a_book_file() {
        let Some(d) = book("plain-copies") else {
            return;
        };
        write(&d, "typst/mine.typ", "a writer's own");
        enable(&d).unwrap();
        assert!(committed_files(&d).contains(&"typst/mine.typ".to_string()));
        write(&d, ".grimoire/book/book.wros", "the book");
        write(&d, "typst/wros.typ", "the same words again");
        assert_eq!(pending_label(&d, tuesday_evening()).unwrap(), None);
        write(&d, A1, &scene(12));
        commit_session(&d, tuesday_evening()).unwrap().unwrap();
        let files = committed_files(&d);
        assert!(!files.contains(&"typst/wros.typ".to_string()), "{files:?}");
        assert!(files.contains(&"typst/mine.typ".to_string()), "{files:?}");
        clean_book(&d);
    }

    #[test]
    fn labels_come_from_what_actually_changed() {
        let Some(d) = book("labels") else { return };
        enable(&d).unwrap();

        // Words added in one act.
        write(&d, A2, &scene(1240));
        let want = "Tuesday evening · Act Two · 1,240 words";
        assert_eq!(
            pending_label(&d, tuesday_evening()).unwrap().as_deref(),
            Some(want)
        );
        // Looking didn't stage anything.
        assert!(
            git(&d, ["diff", "--cached", "--quiet"])
                .run()
                .ok()
                .unwrap()
                .success
        );
        let hash = commit_session(&d, tuesday_evening()).unwrap().unwrap();
        let latest = &sessions(&d, 1).unwrap()[0];
        assert_eq!(
            (latest.hash.as_str(), latest.label.as_str()),
            (hash.as_str(), want)
        );

        // Words cut.
        write(&d, A2, &scene(928));
        let wed_morning = at(9, 16, 8, 0);
        assert_eq!(
            commit_label(&d, wed_morning),
            "Wednesday morning · Act Two · revised, 312 words cut"
        );

        // Only the frontmatter changed: text changed, words didn't.
        write(
            &d,
            A2,
            &scene(928).replace("status: draft", "status: revised"),
        );
        assert_eq!(
            commit_label(&d, at(9, 16, 12, 30)),
            "Wednesday lunchtime · Act Two · revised"
        );

        // Only notes.
        write(
            &d,
            WREN,
            "---\nrole: lead\n---\nWren keeps the archive, and its secrets.\n",
        );
        assert_eq!(
            commit_label(&d, at(9, 16, 15, 0)),
            "Wednesday afternoon · notes"
        );

        // Two acts, and notes alongside don't change the where.
        write(&d, A1, &scene(30));
        write(&d, A3, &scene(5));
        write(&d, WREN, "Rewritten.\n");
        assert_eq!(
            commit_label(&d, at(9, 16, 22, 0)),
            "Wednesday night · Act One and Act Three · 25 words"
        );

        // Three acts.
        write(&d, A1, &scene(31));
        write(&d, A2, &scene(929));
        write(&d, A3, &scene(6));
        assert_eq!(
            commit_label(&d, at(9, 17, 2, 0)),
            "Wednesday night · 3 acts · 3 words"
        );

        // A scene moved from Act One to Act Two, unchanged.
        let moved = "manuscript/02-Act-Two/05-Chapter-Five/01-Scene-One.md";
        fs::create_dir_all(d.join(native_path(moved)).parent().unwrap()).unwrap();
        fs::rename(d.join(native_path(A1)), d.join(native_path(moved))).unwrap();
        assert_eq!(
            commit_label(&d, tuesday_evening()),
            "Tuesday evening · Act One and Act Two · revised"
        );

        // A scene deleted, and a new one added.
        fs::remove_file(d.join(native_path(A3))).unwrap();
        assert_eq!(
            commit_label(&d, tuesday_evening()),
            "Tuesday evening · Act Three · revised, 6 words cut"
        );
        write(
            &d,
            "manuscript/03-Act-Three/08-Chapter-Eight/01-Scene-One.md",
            &scene(12),
        );
        assert_eq!(
            commit_label(&d, tuesday_evening()),
            "Tuesday evening · Act Three · 12 words"
        );

        let labels: Vec<String> = sessions(&d, 100)
            .unwrap()
            .into_iter()
            .map(|s| s.label)
            .collect();
        assert_eq!(labels.len(), 10);
        assert_eq!(labels[0], "Tuesday evening · Act Three · 12 words");
        assert_eq!(labels[9], "Session history begins");
        assert_eq!(sessions(&d, 3).unwrap().len(), 3);
        clean_book(&d);
    }

    /// Check the pending label matches what gets committed, then return it.
    fn commit_label(d: &Path, now: DateTime<Local>) -> String {
        let pending = pending_label(d, now).unwrap().expect("something to commit");
        let hash = commit_session(d, now).unwrap().expect("a commit");
        let latest = sessions(d, 1).unwrap().remove(0);
        assert_eq!(latest.hash, hash);
        assert_eq!(latest.label, pending);
        pending
    }

    #[test]
    fn r3_box_sources_are_never_a_scene() {
        let Some(d) = book("sources_move") else {
            return;
        };
        write(&d, A1, "[]");
        enable(&d).unwrap();
        let scene = d.join(native_path(A1));
        let sources = d.join(crate::sources::FILENAME);
        for (a, b, kind) in [
            (&scene, &sources, ChangeKind::Deleted),
            (&sources, &scene, ChangeKind::Added),
        ] {
            fs::rename(a, b).unwrap();
            let hash = commit_session(&d, tuesday_evening()).unwrap().unwrap();
            let got = changes(&d, &hash).unwrap();
            assert_eq!(got.len(), 1);
            assert_eq!(got[0].path, native_path(A1));
            assert_eq!(got[0].kind, kind);
        }
        clean_book(&d);
    }

    #[test]
    fn changes_count_words_both_sides_and_follow_renames() {
        let Some(d) = book("changes") else { return };
        let long: String = (1..=20)
            .map(|i| format!("Line {i} of a scene that moves.\n"))
            .collect();
        let d_old = "manuscript/01-Act-One/01-Chapter-One/02-Scene-Two.md";
        let gone = "manuscript/01-Act-One/01-Chapter-One/03-Scene-Three.md";
        write(&d, d_old, &format!("---\ntitle: Two\n---\n{long}"));
        // Nothing like the scene added later, so git can't pair the two up
        // as a rename.
        write(&d, gone, "Five words that were cut.\n");
        enable(&d).unwrap();

        // The first session is everything, compared with nothing.
        let first = sessions(&d, 1).unwrap().remove(0);
        let root_changes = changes(&d, &first.hash).unwrap();
        assert_eq!(root_changes.len(), 6, "{root_changes:?}");
        assert!(
            root_changes
                .iter()
                .all(|c| c.kind == ChangeKind::Added && c.words_before == 0)
        );
        let a1 = root_changes
            .iter()
            .find(|c| c.path == native_path(A1))
            .unwrap();
        assert_eq!(a1.words_after, 10);

        write(&d, A1, &scene(25));
        let added = "manuscript/02-Act-Two/04-Chapter-Four/02-Scene-Two.md";
        write(&d, added, &scene(7));
        fs::remove_file(d.join(native_path(gone))).unwrap();
        let d_new = "manuscript/02-Act-Two/04-Chapter-Four/03-The-Move.md";
        fs::remove_file(d.join(native_path(d_old))).unwrap();
        write(
            &d,
            d_new,
            &format!("---\ntitle: Two\n---\n{long}One more line.\n"),
        );
        write(
            &d,
            "novel.toml",
            "title = \"Retitled\"\npart_label = \"Act\"\n",
        );
        let hash = commit_session(&d, tuesday_evening()).unwrap().unwrap();

        let got = changes(&d, &hash).unwrap();
        let want = vec![
            Change {
                title: "A Scene".into(),
                path: native_path(A1),
                kind: ChangeKind::Modified,
                words_before: 10,
                words_after: 25,
            },
            Change {
                title: "Scene Three".into(),
                path: native_path(gone),
                kind: ChangeKind::Deleted,
                words_before: 5,
                words_after: 0,
            },
            Change {
                title: "A Scene".into(),
                path: native_path(added),
                kind: ChangeKind::Added,
                words_before: 0,
                words_after: 7,
            },
            Change {
                title: "Two".into(),
                path: native_path(d_new),
                kind: ChangeKind::Renamed {
                    from: native_path(d_old),
                },
                words_before: 140,
                words_after: 143,
            },
        ];
        let mut got_sorted = got.clone();
        got_sorted.sort_by(|a, b| a.path.cmp(&b.path));
        let mut want_sorted = want;
        want_sorted.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(got_sorted, want_sorted);
        assert!(changes(&d, "no-such-session").is_err());
        assert!(changes(&d, "--output=oops").is_err());
        clean_book(&d);
    }

    #[test]
    fn a_file_as_it_stood_in_a_session() {
        let Some(d) = book("file-at") else { return };
        enable(&d).unwrap();
        let first = sessions(&d, 1).unwrap().remove(0).hash;
        write(&d, A1, &scene(3));
        fs::remove_file(d.join(native_path(A3))).unwrap();
        let second = commit_session(&d, tuesday_evening()).unwrap().unwrap();

        // Native separators in, forward slashes to git.
        let a1 = Path::new("manuscript")
            .join("01-Act-One")
            .join("01-Chapter-One")
            .join("01-Scene-One.md");
        assert_eq!(file_at(&d, &first, &a1).unwrap(), Some(scene(10)));
        assert_eq!(file_at(&d, &second, &a1).unwrap(), Some(scene(3)));
        assert_eq!(file_at(&d, &second, &d.join(&a1)).unwrap(), Some(scene(3)));
        assert_eq!(
            file_at(&d, &first, &native_path(A3)).unwrap(),
            Some(scene(0))
        );
        assert_eq!(file_at(&d, &second, &native_path(A3)).unwrap(), None);
        assert_eq!(
            file_at(&d, &first, Path::new("manuscript/nowhere.md")).unwrap(),
            None
        );
        // A folder isn't a file.
        assert_eq!(file_at(&d, &first, Path::new("manuscript")).unwrap(), None);
        assert!(file_at(&d, &first, Path::new("../outside.md")).is_err());
        assert!(file_at(&d, "0000000", &a1).is_err());
        clean_book(&d);
    }

    #[test]
    fn pushing_to_a_bare_repository() {
        let Some(d) = book("push") else { return };
        enable(&d).unwrap();
        assert_eq!(push(&d), PushOutcome::NoRemote);
        assert_eq!(unpushed(&d), None);

        let remote = temp_dir("push-remote");
        run(&remote, &["init", "--bare", "-q", "."]);
        git(&d, ["remote", "add", "origin"])
            .arg_path(&remote)
            .stdout()
            .unwrap();
        assert_eq!(unpushed(&d), None, "no upstream until the first push");

        assert_eq!(push(&d), PushOutcome::Pushed);
        assert_eq!(unpushed(&d), Some(0));

        write(&d, A2, &scene(50));
        commit_session(&d, tuesday_evening()).unwrap().unwrap();
        write(&d, A2, &scene(60));
        commit_session(&d, tuesday_evening()).unwrap().unwrap();
        assert_eq!(unpushed(&d), Some(2));

        assert_eq!(push(&d), PushOutcome::Pushed);
        assert_eq!(unpushed(&d), Some(0));
        assert_eq!(
            run(&remote, &["rev-parse", "refs/heads/main"]),
            run(&d, &["rev-parse", "HEAD"])
        );
        // Nothing new still counts as pushed.
        assert_eq!(push(&d), PushOutcome::Pushed);
        clean_book(&d);
        cleanup(&[&remote]);
    }

    #[test]
    fn a_broken_remote_fails_quickly() {
        let Some(d) = book("push-broken") else { return };
        enable(&d).unwrap();
        let nowhere = std::env::temp_dir().join(format!(
            "grimoire-sessions-no-remote-{}.git",
            std::process::id()
        ));
        git(&d, ["remote", "add", "origin"])
            .arg_path(&nowhere)
            .stdout()
            .unwrap();
        let started = Instant::now();
        let outcome = push(&d);
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "took {:?}",
            started.elapsed()
        );
        match outcome {
            PushOutcome::Failed(why) => assert!(!why.is_empty()),
            other => panic!("expected a failure, got {other:?}"),
        }
        assert_eq!(unpushed(&d), None);
        clean_book(&d);
    }

    #[test]
    fn a_remote_that_never_answers_is_given_up_on() {
        let Some(d) = book("push-silent") else { return };
        enable(&d).unwrap();
        // Accepts the connection (the OS does that), then says nothing, ever.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "http://127.0.0.1:{}/book.git",
            listener.local_addr().unwrap().port()
        );
        run(&d, &["remote", "add", "origin", &url]);
        let started = Instant::now();
        let outcome = push_within(&d, Duration::from_secs(2));
        let took = started.elapsed();
        assert!(took < Duration::from_secs(10), "took {took:?}");
        match outcome {
            PushOutcome::Failed(why) => assert!(why.contains("didn't answer"), "{why}"),
            other => panic!("expected a failure, got {other:?}"),
        }
        // Giving up has to mean git and its HTTP helper are gone, not left
        // hanging on the line: the far end of the connection is closed. (A
        // system that drops a dead connection before it's accepted is fine
        // too — a live client is always still waiting to be accepted.)
        listener.set_nonblocking(true).unwrap();
        let waiting = Instant::now();
        let conn = loop {
            match listener.accept() {
                Ok((conn, _)) => break Some(conn),
                Err(e)
                    if e.kind() == io::ErrorKind::WouldBlock
                        && waiting.elapsed() < Duration::from_secs(3) =>
                {
                    thread::sleep(Duration::from_millis(50));
                }
                Err(_) => break None,
            }
        };
        if let Some(mut conn) = conn {
            conn.set_nonblocking(false).unwrap();
            conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut request = Vec::new();
            match conn.read_to_end(&mut request) {
                Ok(_) => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted
                    ) => {}
                Err(e) => panic!("git is still holding the connection open ({e})"),
            }
        }
        clean_book(&d);
    }

    #[test]
    fn the_writers_own_identity_wins_over_the_fallback() {
        let Some(d) = book("identity") else { return };
        enable(&d).unwrap();
        run(&d, &["config", "user.name", "Wren Marsh"]);
        run(&d, &["config", "user.email", "wren@example.com"]);
        write(&d, A2, &scene(20));
        commit_session(&d, tuesday_evening()).unwrap().unwrap();
        assert_eq!(
            run(&d, &["log", "-1", "--format=%an <%ae>"]),
            "Wren Marsh <wren@example.com>"
        );
        clean_book(&d);
    }

    #[test]
    #[expect(
        clippy::print_stderr,
        reason = "this test explains a skip when git is unavailable"
    )]
    fn a_book_inside_someone_elses_repository_is_left_alone_until_enabled() {
        if !git_available() {
            eprintln!("skipping nested: git isn't installed");
            return;
        }
        let outer = temp_dir("outer");
        run(&outer, &["init", "-q", "."]);
        let d = outer.join("book");
        write(&d, A1, &scene(10));
        assert!(!is_enabled(&d));
        assert!(commit_session(&d, tuesday_evening()).is_err());
        assert!(pending_label(&d, tuesday_evening()).is_err());
        assert!(sessions(&d, 10).is_err());
        assert_eq!(
            push(&d),
            PushOutcome::Failed(format!(
                "session history isn't turned on for {}",
                d.display()
            ))
        );
        assert!(
            git(&outer, ["rev-parse", "--verify", "-q", "HEAD"])
                .lookup()
                .unwrap()
                .is_none()
        );

        enable(&d).unwrap();
        assert!(is_enabled(&d));
        assert_eq!(sessions(&d, 10).unwrap().len(), 1);
        // The outer repository still has no commits and nothing staged.
        assert!(
            git(&outer, ["rev-parse", "--verify", "-q", "HEAD"])
                .lookup()
                .unwrap()
                .is_none()
        );
        assert_eq!(run(&outer, &["ls-files"]), "");
        clean_book(&d);
        cleanup(&[&outer]);
    }

    #[test]
    fn without_git_everything_says_so() {
        TEST_GIT_PROGRAM.with(|p| p.set(Some("grimoire-test-no-such-git")));
        let d = temp_dir("no-git");
        write(&d, A1, &scene(10));
        write(&d, ".gitignore", ".grimoire/\n");

        assert!(!git_available());
        assert!(!is_enabled(&d));
        let err = enable(&d).unwrap_err().to_string();
        assert!(err.contains("git isn't installed"), "{err}");
        assert!(pending_label(&d, tuesday_evening()).is_err());
        assert!(commit_session(&d, tuesday_evening()).is_err());
        assert!(sessions(&d, 10).is_err());
        assert!(changes(&d, "HEAD").is_err());
        assert!(file_at(&d, "HEAD", Path::new(A1)).is_err());
        assert_eq!(unpushed(&d), None);
        match push(&d) {
            PushOutcome::Failed(why) => assert!(why.contains("git isn't installed"), "{why}"),
            other => panic!("expected a failure, got {other:?}"),
        }
        // Nothing was written on the way to failing.
        assert!(!d.join(".git").exists());
        assert_eq!(
            fs::read_to_string(d.join(".gitignore")).unwrap(),
            ".grimoire/\n"
        );

        TEST_GIT_PROGRAM.with(|p| p.set(None));
        cleanup(&[&d]);
    }

    impl Git {
        fn arg_path(mut self, p: &Path) -> Self {
            self.args.push(p.as_os_str().to_owned());
            self
        }
    }

    #[test]
    fn cr264_4972257844_try_claims_reports_unreadable_marker_as_error() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let root = dir.path().join("project");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&root).unwrap();
        // A directory at the marker path causes read_to_string to fail with EISDIR,
        // working reliably even when running as root in CI containers.
        fs::create_dir_all(repo.join("grimoire-book")).unwrap();
        assert!(
            try_claims(&repo, &root).is_err(),
            "unreadable owner marker must return Err rather than Ok(false)"
        );
    }

    #[test]
    fn cr264_4974097222_transfers_claim_when_old_path_becomes_regular_file() {
        let d = tempfile::tempdir().unwrap();
        let repo = d.path().join("repo.git");
        let old_path = d.path().join("old-novel");
        let new_path = d.path().join("new-novel");
        fs::create_dir_all(&repo).unwrap();
        fs::write(&old_path, "not a directory").unwrap();
        fs::create_dir_all(&new_path).unwrap();
        assign_id(&new_path, false).unwrap();
        fs::write(
            repo.join("grimoire-book"),
            old_path.to_string_lossy().as_bytes(),
        )
        .unwrap();
        assert!(try_claims(&repo, &new_path).unwrap());
    }
}
