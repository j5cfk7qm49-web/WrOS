//! Words of a project that can't take them: its drive was pulled out, a network
//! drive dropped, its folder was moved while it was open.
//!
//! They're kept on this computer, in WrOS's own data folder, and brought home
//! when the project is opened again, there or at its new place. From then on
//! they're a recovered copy like any other.

use super::*;
use crate::names;
use crate::sync::Fingerprint;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

/// What this computer keeps for projects that were out of reach, a folder each.
fn on_this_computer() -> PathBuf {
    #[cfg(test)]
    if let Some(dir) = TEST_STORAGE.with(|d| d.borrow().as_ref().map(|d| d.path().to_owned())) {
        return dir;
    }
    crate::paths::data_dir().join("recovery")
}

/// The folder there for this project: its name, to be found by a person, and a
/// number for the place it's in, as two projects can have one name. When the
/// words of another project that was in this place still wait there, one more.
pub fn folder(root: &Path) -> PathBuf {
    let name = root.file_name().unwrap_or_default().to_string_lossy();
    let place = Fingerprint::of_bytes(root.as_os_str().as_encoded_bytes()).hash;
    let name = format!("{}-{place:016x}", names::cut(&names::stem(&name), 60));
    let id = ids().get(root).cloned();
    if let Some(at) = selected().get(root) {
        return at.clone();
    }
    let mut at = on_this_computer().join(&name);
    let mut n = 2;
    while at.join(Record::FILE).try_exists().unwrap_or(false)
        && Record::read(&at).is_none_or(|r| r.id != id)
    {
        at = on_this_computer().join(format!("{name}-{n}"));
        n += 1;
    }
    at
}

// An unidentified project also needs a stable destination while it is
// away. Choose it while the manuscript can still be compared.
fn selected() -> MutexGuard<'static, BTreeMap<PathBuf, PathBuf>> {
    static SELECTED: Mutex<BTreeMap<PathBuf, PathBuf>> = Mutex::new(BTreeMap::new());
    SELECTED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The id of each project this run has opened, by its place, as it was when the
/// project was last known to be there. Once it's away, another one can be.
fn ids() -> MutexGuard<'static, BTreeMap<PathBuf, String>> {
    static IDS: Mutex<BTreeMap<PathBuf, String>> = Mutex::new(BTreeMap::new());
    IDS.lock().unwrap_or_else(PoisonError::into_inner)
}

// A short starter scene cannot distinguish two folders at one path.
#[cfg(test)]
thread_local! {
    // Tests that deliberately break or remove records must not interrupt
    // another test's scan of this computer's recovery storage.
    static TEST_STORAGE: std::cell::RefCell<Option<tempfile::TempDir>> = const { std::cell::RefCell::new(None) };
    static NO_BIRTH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn directory(root: &Path) -> Option<String> {
    #[cfg(test)]
    if NO_BIRTH.get() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = fs::metadata(root).ok()?;
        let born = m
            .created()
            .ok()?
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()?;
        Some(format!("{}:{}:{}", m.dev(), m.ino(), born.as_nanos()))
    }
    #[cfg(not(unix))]
    {
        let _ = root;
        None
    }
}

/// Is it the folder that was written down, maybe before a restart? The disk
/// can have another number since. The folder keeps its own, and its birthday.
fn same_directory(now: Option<&str>, kept: Option<&str>) -> bool {
    let own = |it: &str| it.split_once(':').map(|(_, own)| own.to_string());
    now.is_some() && now.and_then(own) == kept.and_then(own)
}

fn opened() -> MutexGuard<'static, BTreeMap<PathBuf, String>> {
    static OPENED: Mutex<BTreeMap<PathBuf, String>> = Mutex::new(BTreeMap::new());
    OPENED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Identity captured by the open project, independent of a later open at
/// the same path.
#[derive(Clone, Default)]
pub(crate) struct Identity {
    id: Option<String>,
    directory: Option<String>,
}

impl Identity {
    pub(crate) fn read(root: &Path) -> Self {
        Self {
            id: crate::sessions::id_of(root),
            directory: directory(root),
        }
    }

    fn id(&self) -> Option<String> {
        self.directory
            .as_ref()
            .and_then(|dir| assigned().get(dir).cloned())
            .filter(|change| change.assigned_here || self.id.is_none())
            .map(|change| change.id)
            .or_else(|| self.id.clone())
    }

    pub(crate) fn is_at(&self, root: &Path) -> Option<bool> {
        if let Some(id) = self.id() {
            return Some(crate::sessions::id_of(root).as_ref() == Some(&id));
        }
        self.directory
            .as_ref()
            .map(|was| directory(root).as_ref() == Some(was))
    }
}

#[derive(Clone)]
struct IdChange {
    id: String,
    assigned_here: bool,
}

/// An ID can be assigned after opening. Remember it by the directory that
/// acquired it so an older window can still recover its words if moved away.
fn assigned() -> MutexGuard<'static, BTreeMap<String, IdChange>> {
    static ASSIGNED: Mutex<BTreeMap<String, IdChange>> = Mutex::new(BTreeMap::new());
    ASSIGNED.lock().unwrap_or_else(PoisonError::into_inner)
}

// Serialize reservation with removing the last empty run. The project
// may be offline, so only this computer's recovery directory is used.
#[cfg(target_os = "linux")]
fn reservation() -> io::Result<fs::File> {
    let dir = on_this_computer();
    fs::create_dir_all(&dir)?;
    let file = fs::File::open(dir)?;
    file.lock()?;
    Ok(file)
}

/// The folder in there for what this run of WrOS keeps. Every run has its own,
/// so none ever writes over words another one left.
fn this_run() -> &'static str {
    static RUN: OnceLock<String> = OnceLock::new();
    RUN.get_or_init(|| {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        format!(
            "{}-{}-{}",
            std::process::id(),
            now.as_secs(),
            now.subsec_nanos()
        )
    })
}

/// The copies this run has made there, so a save knows which are out of date.
struct Checkpoint {
    root: PathBuf,
    base: PathBuf,
    rel: PathBuf,
    identity: Identity,
    seen: Option<Fingerprint>,
    kept: Fingerprint,
}

fn mine() -> MutexGuard<'static, BTreeMap<PathBuf, Checkpoint>> {
    static MINE: Mutex<BTreeMap<PathBuf, Checkpoint>> = Mutex::new(BTreeMap::new());
    MINE.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
thread_local! {
    static RACE: std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
}

fn reserve_folder(p: &Project) -> Result<PathBuf> {
    let first = folder(&p.root);
    let mut base = first.clone();
    let mut suffix = 2;
    loop {
        fs::create_dir_all(&base)?;
        #[cfg(test)]
        RACE.with(|f| {
            if let Some(run) = f.take() {
                run(&base);
            }
        });
        if Record::note(&base, p)? {
            break;
        }
        base = first.with_file_name(format!(
            "{}-{suffix}",
            first.file_name().unwrap_or_default().to_string_lossy()
        ));
        suffix += 1;
    }
    if p.recovery_identity.is_at(&p.root) != Some(false) {
        selected().insert(p.root.clone(), base.clone());
    }
    Ok(base)
}

/// A detached draft is raw Typst, and a note is no scene either: never a
/// replacement for one. A file at the top of a run cannot match any
/// manuscript entry in the record. Says where the words are, for [`let_go`].
///
/// They're offered when the project opens the next time, and nothing sees them
/// while this run of WrOS still has it open.
pub fn keep_apart(p: &Project, name: &str, text: &str) -> Result<PathBuf> {
    #[cfg(target_os = "linux")]
    let _turn = reservation()?;
    // A folder for each, so that two can have the name they're offered under.
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let folder = reserve_folder(p)?.join(this_run()).join(n.to_string());
    fs::create_dir_all(&folder)?;
    let file = folder.join(format!("{name}.md"));
    let kept =
        write_apart(&file, text).and_then(|()| Ok(make_sure(&crate::paths::data_dir(), &folder)?));
    if kept.is_err() {
        // Nobody would know of it, or take it away when its words are saved.
        let _ = fs::remove_file(&file);
        let _ = fs::remove_dir(&folder);
    }
    kept.map(|()| file)
}

/// What [`keep_apart`] kept in `file` is safe somewhere else now, or was thrown
/// away. Only a file with exactly those words goes.
pub fn let_go(file: &Path, text: &str) -> io::Result<()> {
    match fs::read(file) {
        Ok(kept) if kept == text.as_bytes() => fs::remove_file(file)?,
        Ok(_) => return Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    tidy(file);
    Ok(())
}

/// Keep scene `i`'s text on this computer until its project can take it.
pub fn keep(p: &Project, i: usize) -> Result<()> {
    let n = &p.nodes[i];
    let rel = n.path.strip_prefix(&p.root)?;
    anyhow::ensure!(
        !rel.as_os_str().is_empty() && rel.components().all(|c| matches!(c, Component::Normal(_))),
        "{} isn't inside this project",
        n.path.display()
    );
    let mut mine = mine();
    #[cfg(target_os = "linux")]
    let turn = reservation()?;
    let base = reserve_folder(p)?;
    let file = base.join(this_run()).join(rel);
    let text = n.file_text();
    if let Some(d) = file.parent() {
        fs::create_dir_all(d).with_context(|| format!("creating {}", d.display()))?;
    }
    if !fs::read_to_string(&file).is_ok_and(|kept| kept == text) {
        crate::atomic::write_private(&file, text.as_bytes())?;
    }
    #[cfg(target_os = "linux")]
    drop(turn);
    mine.insert(
        file.clone(),
        Checkpoint {
            root: p.root.clone(),
            base: base.clone(),
            rel: rel.to_owned(),
            identity: p.recovery_identity.clone(),
            seen: n.seen,
            kept: Fingerprint::of(&text),
        },
    );
    // The new folders' names have to be on disk too.
    make_sure(&crate::paths::data_dir(), file.parent().unwrap_or(&base))
        .with_context(|| format!("making sure of {}", file.display()))
}

/// The scene saved properly, so a copy this run made of it is out of date.
pub(super) fn clear(root: &Path, scene: &Path) {
    note_id(root);
    let mut mine = mine();
    if mine.is_empty() {
        return;
    }
    let Ok(rel) = scene.strip_prefix(root) else {
        return;
    };
    let current = folder(root).join(this_run()).join(rel);
    let Some(latest) = mine.get(&current) else {
        return;
    };
    let seen = latest.seen;
    let here = directory(root);
    let id = crate::sessions::id_of(root);
    let superseded: Vec<_> = mine
        .iter()
        .filter(|(file, copy)| {
            copy.root == root
                && copy.rel == rel
                && copy.identity.directory == here
                && copy.identity.id() == id
                && (here.is_some() || id.is_some() || **file == current)
                && (**file == current || seen.is_some() && copy.seen == seen)
        })
        .map(|(file, copy)| (file.clone(), copy.kept))
        .collect();
    for (file, kept) in superseded {
        if Fingerprint::read(&file) == Some(kept) && fs::remove_file(&file).is_ok()
            || matches!(file.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound)
        {
            mine.remove(&file);
            tidy(&file);
        }
    }
}

/// The project is there, and can have been given an id since it opened. While
/// copies of this run are kept, they stay under the one they were kept with.
pub(crate) fn note_id(root: &Path) {
    note_id_change(root, None, false);
}

/// Keep both IDs usable before publishing the new ID. A stop on either
/// side of publication then still finds the saved words.
pub(crate) fn publish_id(
    root: &Path,
    previous: Option<&str>,
    id: &str,
    publish: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let here = directory(root);
    let mine = mine();
    let mut bases = BTreeSet::new();
    for (file, copy) in mine.iter() {
        if copy.root == root && file.try_exists()? {
            bases.insert(copy.base.clone());
        }
    }
    if bases.is_empty() && !on_this_computer().try_exists()? {
        return publish();
    }
    #[cfg(target_os = "linux")]
    let _turn = reservation()?;
    // A prior run has no entry in mine. A failed read cannot rule it out.
    for entry in fs::read_dir(on_this_computer())? {
        let entry = entry?;
        if entry.file_type()?.is_dir() && fs::read_dir(entry.path())?.next().transpose()?.is_some()
        {
            bases.insert(entry.path());
        }
    }
    for base in bases {
        let path = base.join(Record::FILE);
        let read = || format!("reading the recovery record at {}", path.display());
        let bytes = match crate::atomic::read_ordinary(&path) {
            // The power went before it had one. A record comes before the
            // words, so none are waiting here.
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            bytes => bytes.with_context(read)?,
        };
        let raw = std::str::from_utf8(&bytes).with_context(read)?;
        let mut r: Record = toml::from_str(raw).with_context(read)?;
        let matches = match previous {
            Some(old) => r.has_id(old),
            None => {
                r.id.is_none()
                    && (same_directory(here.as_deref(), r.directory.as_deref())
                        || names::same_path(root, Path::new(&r.project)))
            }
        };
        if !matches {
            continue;
        }
        anyhow::ensure!(
            here.is_some() && r.directory.is_some(),
            "Can't identify the folder for a recovery copy."
        );
        if same_directory(here.as_deref(), r.directory.as_deref()) {
            r.id = previous.map(String::from);
            r.next_id = Some(id.into());
            let text = toml::to_string(&r)?;
            crate::atomic::write_private(&path, text.as_bytes())?;
        }
    }
    publish()
}

pub(crate) fn note_assignment(root: &Path, previous: Option<&str>) {
    note_id_change(root, previous, true);
}

fn note_id_change(root: &Path, previous: Option<&str>, assigned_here: bool) {
    let Some(id) = crate::sessions::id_of(root) else {
        return;
    };
    let dir = directory(root);
    if let Some(dir) = &dir {
        let mut changes = assigned();
        if assigned_here || !changes.get(dir).is_some_and(|change| change.assigned_here) {
            changes.insert(
                dir.clone(),
                IdChange {
                    id: id.clone(),
                    assigned_here,
                },
            );
        }
    }
    if ids().get(root) == Some(&id) {
        return;
    }
    // A new project can have been created at the old address while
    // the first project is still open. Its ID belongs to that new folder.
    if opened()
        .get(root)
        .is_some_and(|was| dir.as_ref() != Some(was))
    {
        return;
    }
    let bases: BTreeSet<_> = mine()
        .values()
        .filter(|copy| copy.root == root && copy.identity.directory == dir)
        .map(|copy| copy.base.clone())
        .collect();
    if !bases.is_empty() && dir.is_some() {
        #[cfg(target_os = "linux")]
        let Ok(_turn) = reservation() else { return };
        for base in bases {
            let Some(mut r) = Record::read(&base) else {
                continue;
            };
            if r.directory == dir && (r.id.is_none() || previous.is_some_and(|was| r.has_id(was))) {
                r.id = Some(id.clone());
                r.next_id = None;
                if let Ok(text) = toml::to_string(&r) {
                    let _ = crate::atomic::write_private(&base.join(Record::FILE), text.as_bytes());
                }
            }
        }
    }
    ids().insert(root.to_path_buf(), id);
}

/// Take away what a copy leaves behind: empty folders, and the record of a
/// project that has nothing here any more.
fn tidy(file: &Path) {
    #[cfg(target_os = "linux")]
    let Ok(_turn) = reservation() else { return };
    let away = on_this_computer();
    for d in file.ancestors().skip(1) {
        if d == away || !d.starts_with(&away) {
            break;
        }
        if d.parent() == Some(&away) {
            let only = fs::read_dir(d).is_ok_and(|r| {
                let mut names = r.flatten().map(|e| e.file_name());
                names.all(|n| n == Record::FILE)
            });
            if only {
                let record = d.join(Record::FILE);
                let was = fs::read(&record);
                let _ = fs::remove_file(&record);
                // Words another window kept just now still need it.
                if fs::remove_dir(d).is_err()
                    && let Ok(was) = was
                    && !record.exists()
                {
                    let _ = crate::atomic::write_private(&record, &was);
                }
            }
            break;
        }
        if fs::remove_dir(d).is_err() {
            break;
        }
    }
}

/// What scenes of a project look like, by their place in it.
type Looks = BTreeMap<String, String>;

fn key(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// The scenes of the manuscript, as they are on disk.
fn looks(p: &Project) -> Looks {
    p.nodes
        .iter()
        .filter_map(|n| {
            let seen = n.seen?;
            let rel = n.path.strip_prefix(&p.root).ok()?;
            rel.starts_with("manuscript")
                .then(|| (key(rel), format!("{}-{:016x}", seen.len, seen.hash)))
        })
        .collect()
}

/// How long the scene is that looks like this.
fn length(look: &str) -> u64 {
    let len = look.split('-').next().and_then(|n| n.parse().ok());
    len.unwrap_or(0)
}

/// Which project a folder on this computer is for: where it was, its id, and
/// what its longest scenes looked like, to know it again.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Record {
    project: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    next_id: Option<String>,
    #[serde(default)]
    scenes: Looks,
    #[serde(default)]
    directory: Option<String>,
}

impl Record {
    const FILE: &'static str = "project.toml";

    fn read(folder: &Path) -> Option<Record> {
        let bytes = crate::atomic::read_ordinary(&folder.join(Record::FILE)).ok()?;
        toml::from_str(std::str::from_utf8(&bytes).ok()?).ok()
    }

    fn has_id(&self, id: &str) -> bool {
        self.id.as_deref() == Some(id) || self.next_id.as_deref() == Some(id)
    }

    fn note(folder: &Path, p: &Project) -> Result<bool> {
        let record = Record {
            project: p.root.to_string_lossy().to_string(),
            id: p.recovery_identity.id(),
            next_id: None,
            scenes: looks(p),
            directory: p.recovery_identity.directory.clone(),
        };
        let same = |r: Record| {
            record
                .id
                .as_deref()
                .map_or(r.id.is_none(), |id| r.has_id(id))
                && r.scenes == record.scenes
                && (r.id.is_some() || r.directory == record.directory)
        };
        if let Some(r) = Record::read(folder) {
            return Ok(same(r));
        }
        let text = toml::to_string(&record).context("writing down which project this is")?;
        let path = folder.join(Record::FILE);
        let tmp = crate::atomic::stage_private(&path, text.as_bytes())?;
        match crate::atomic::publish_new(&tmp, &path) {
            Ok(()) => Ok(true),
            Err(e) => {
                let _ = fs::remove_file(tmp);
                if e.kind() == io::ErrorKind::AlreadyExists {
                    Ok(Record::read(folder).is_some_and(same))
                } else {
                    Err(e.into())
                }
            }
        }
    }

    /// Is `p` this project? Its id says so, whatever has been written in it
    /// since. When one of the two has none, a long scene that's the same to the
    /// letter does, also when it has another number by now. The name of a scene
    /// says nothing: every new project has the same ones. In doubt the words
    /// wait here.
    fn is_of(&self, p: &Project) -> bool {
        let old = Path::new(&self.project);
        let id = crate::sessions::id_of(&p.root);
        let same_id = id.as_deref().is_some_and(|id| self.has_id(id));
        let real = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        // Another window can have given it a new one that this one never
        // heard of. It's still this folder, with the same scenes.
        let here = directory(&p.root);
        let same_folder =
            same_directory(here.as_deref(), self.directory.as_deref()) && self.looks_the_same(p);
        if names::same_path(&real(&p.root), &real(old)) {
            if self.id.is_some() && id.is_some() {
                return same_id || same_folder;
            }
            return same_id || self.shares_a_scene(p) || (self.id.is_none() && same_folder);
        }
        // At another place, nothing of it is left at the old one, or `p` could
        // be a copy.
        let still_there = match crate::sessions::id_of(old) {
            Some(there) if self.id.is_some() => self.has_id(&there),
            _ => self.scenes.keys().any(|at| old.join(at).is_file()),
        };
        let no_ids = self.id.is_none() || id.is_none();
        !still_there && (same_id || same_folder || (no_ids && self.shares_a_scene(p)))
    }

    /// Not a short one: every new project starts out with the same page.
    fn shares_a_scene(&self, p: &Project) -> bool {
        const TOO_SHORT: u64 = 400;
        let theirs = looks(p);
        let mut long = self.scenes.values().filter(|l| length(l) >= TOO_SHORT);
        long.any(|look| theirs.values().any(|l| l == look))
    }

    /// Every scene written down here is still in its place and still the same,
    /// or there are none in either.
    fn looks_the_same(&self, p: &Project) -> bool {
        let theirs = looks(p);
        let mut mine = self.scenes.iter();
        self.scenes.is_empty() == theirs.is_empty()
            && mine.all(|(at, look)| theirs.get(at) == Some(look))
    }
}

/// The folders inside `d`, never through a link. What can't be looked at goes
/// into `all` as an error.
fn folders_in(d: &Path, all: &mut Result<()>) -> Vec<PathBuf> {
    let mut found = Vec::new();
    match fs::read_dir(d) {
        Ok(list) => {
            for entry in list {
                match entry.and_then(|e| Ok((e.file_type()?, e.path()))) {
                    Ok((kind, path)) if kind.is_dir() => found.push(path),
                    Ok(_) => {}
                    Err(e) => cant_look(e, d, all),
                }
            }
        }
        Err(e) => cant_look(e, d, all),
    }
    found
}

/// The first error stays. What isn't there is none.
fn cant_look(e: std::io::Error, at: &Path, all: &mut Result<()>) {
    if e.kind() != std::io::ErrorKind::NotFound && all.is_ok() {
        *all = Err(e).with_context(|| format!("looking in {}", at.display()));
    }
}

/// Is another window still using what's in this run's folder?
fn still_open(run: &Path) -> bool {
    let pid = run
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.split('-').next())
        .and_then(|n| n.parse::<u32>().ok());
    let written = fs::metadata(run).and_then(|m| m.modified());
    match (pid, written) {
        (Some(pid), Ok(written)) if cfg!(target_os = "linux") && pid != std::process::id() => {
            still_saving(pid, written)
        }
        _ => false,
    }
}

/// Bring words kept on this computer into the project's own recovery folder,
/// where [`pending`] finds them. Each stays here until its copy there is on
/// disk. An error, with the folder they're in, when some couldn't come.
pub fn bring_home(p: &Project) -> Result<()> {
    match crate::sessions::id_of(&p.root) {
        Some(id) => ids().insert(p.root.clone(), id),
        None => ids().remove(&p.root),
    };
    opened().remove(&p.root);
    if let Some(dir) = directory(&p.root) {
        opened().insert(p.root.clone(), dir);
    }
    selected().remove(&p.root);
    if !ids().contains_key(&p.root) {
        let first = folder(&p.root);
        let mut at = first.clone();
        let mut n = 2;
        while Record::read(&at).is_some_and(|r| r.id.is_some() || !r.is_of(p)) {
            at = first.with_file_name(format!(
                "{}-{n}",
                first.file_name().unwrap_or_default().to_string_lossy()
            ));
            n += 1;
        }
        selected().insert(p.root.clone(), at);
    }
    let mut all = Ok(());
    let mut kept = folders_in(&on_this_computer(), &mut all);
    kept.retain(|d| {
        // Whose words they are is in there.
        let record = d.join(Record::FILE);
        let known = Record::read(d);
        match crate::atomic::read_ordinary(&record) {
            Err(e) => cant_look(e, &record, &mut all),
            Ok(_) if known.is_none() && all.is_ok() => {
                all = Err(anyhow::anyhow!(
                    "{} is damaged. Words that couldn't be saved may still be in its folder",
                    record.display()
                ));
            }
            Ok(_) => {}
        }
        known.is_some_and(|r| r.is_of(p))
    });
    if kept.is_empty() {
        return all;
    }
    let _turn = take_turn(&p.root)?;
    let now = looks(p);
    for from in kept {
        let Some(record) = Record::read(&from).filter(|r| r.is_of(p)) else {
            continue;
        };
        for run in folders_in(&from, &mut all) {
            if still_open(&run) {
                continue;
            }
            let mut files = Vec::new();
            let listed = collect(&run, &mut files);
            let mut came = listed.map_err(anyhow::Error::from);
            for file in files {
                let rel = file.strip_prefix(&run)?;
                let original = record.scenes.get(&key(rel));
                let mut matches = now.iter().filter(|(_, seen)| Some(*seen) == original);
                let dest = match (matches.next(), matches.next()) {
                    (Some((place, _)), None) => PathBuf::from(place),
                    _ => Path::new(NO_SCENE).join(rel),
                };
                let one = bring_one(&p.root, &run, &file, &dest);
                if one.is_ok() {
                    // Newer words can be there by now.
                    if !file.exists() {
                        mine().remove(&file);
                    }
                    tidy(&file);
                }
                came = came.and(one);
            }
            if came.is_err() && all.is_ok() {
                all = came.with_context(|| {
                    format!("some of its words are still kept in {}", from.display())
                });
            }
        }
    }
    all
}

/// Another window can keep newer words under this name at any moment. So the
/// file goes to a folder of its own first, like a run's, and only what came
/// home is removed.
fn bring_one(root: &Path, run: &Path, file: &Path, dest: &Path) -> Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let rel = file.strip_prefix(run)?;
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let taken = run.with_file_name(format!("{}-{n}", this_run())).join(rel);
    let parent = taken.parent().context("the copy has no folder")?;
    fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    let came = fs::rename(file, &taken)
        .with_context(|| format!("moving {}", file.display()))
        .and_then(|()| take_in(root, dest, &taken));
    if came.is_err() {
        // Back, unless newer words have the name. They're found in both places.
        let _ = crate::atomic::publish_new(&taken, file);
    }
    tidy(&taken);
    came
}

#[cfg(test)]
thread_local! {
    /// Be another program, once, when the words were found in their scene.
    static IS_THERE: std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
}

fn take_in(root: &Path, rel: &Path, file: &Path) -> Result<()> {
    let text = words(&fs::read(file)?).context("it isn't text")?;
    // Whoever wrote them may not have waited for the disk.
    let sure = |at: &Path| -> Result<()> {
        crate::atomic::flush(&fs::File::open(at)?)
            .with_context(|| format!("making sure of {}", at.display()))?;
        make_sure(root, at.parent().context("the copy has no folder")?)?;
        Ok(())
    };
    let saved = root.join(rel);
    let here =
        || !rel.starts_with(NO_SCENE) && fs::read(&saved).is_ok_and(|b| b == text.as_bytes());
    let mut home = here();
    if home {
        #[cfg(test)]
        if let Some(other) = IS_THERE.take() {
            other(&saved);
        }
        sure(&saved)?;
        // Another program can have saved there since.
        home = here();
    }
    if home {
        // They're in the scene, for good.
    } else if let Some(at) = set_aside_with(root, rel, &text) {
        sure(&at)?;
    } else {
        // Out of the way of the usual copy, and of whatever is saved meanwhile.
        let to = fresh_set_aside(root).join(rel);
        let parent = to.parent().context("the copy has no folder")?;
        anyhow::ensure!(project::is_here(root), project::AWAY);
        verify_real_dir_chain(root, parent, true)?;
        crate::atomic::write_private(&to, text.as_bytes())?;
        // Listed by when the words were kept, not when they came.
        if let Ok(when) = fs::metadata(file).and_then(|m| m.modified()) {
            let _ = fs::OpenOptions::new()
                .write(true)
                .open(&to)
                .and_then(|f| f.set_modified(when));
        }
        make_sure(root, parent)?;
    }
    fs::remove_file(file).with_context(|| format!("removing {}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project_at(tag: &str) -> PathBuf {
        crate::sessions::tests::own_data();
        let root = std::env::temp_dir().join(format!("grimoire-away-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("manuscript/01-One")).unwrap();
        // A project that moved is known by its scenes, so no two tests may share one.
        let scene = format!("She drove all night to {tag}, and the road drove with her. ");
        fs::write(scene_in(&root), scene.repeat(20)).unwrap();
        fs::canonicalize(root).unwrap()
    }

    fn scene_in(root: &Path) -> PathBuf {
        root.join("manuscript/01-One/01-Gravel.md")
    }

    /// The project as it is open, with new words in its scene.
    fn open_with(root: &Path, body: &str) -> (Project, usize) {
        let mut p = Project::load(root).unwrap();
        let i = (p.nodes.iter())
            .position(|n| n.path == scene_in(root))
            .unwrap();
        p.nodes[i].body = body.into();
        (p, i)
    }

    /// Nobody knows of a copy that wasn't made, so nobody would take it away when its note is saved.
    #[test]
    fn a_copy_that_may_not_last_leaves_nothing_behind() {
        let root = project_at("unsure");
        let p = Project::load(&root).unwrap();
        crate::recovery::FAIL_DIRECTORY_SYNC.set(true);
        let kept = keep_apart(&p, "Note", "Lamp oil");
        crate::recovery::FAIL_DIRECTORY_SYNC.set(false);
        assert!(kept.is_err());
        let mut left = Vec::new();
        collect(&folder(&root), &mut left).unwrap();
        left.retain(|f| f.extension().is_some_and(|e| e == "md"));
        assert!(left.is_empty(), "{left:?}");
        assert!(keep_apart(&p, "Note", "Lamp oil").is_ok());
        let mut kept = Vec::new();
        collect(&folder(&root), &mut kept).unwrap();
        assert!(
            kept.iter()
                .any(|f| f.extension().is_some_and(|e| e == "md"))
        );
    }

    #[test]
    fn r5_a_successful_save_clears_older_copies_of_the_same_scene() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        fs::create_dir_all(root.join("manuscript/01-One")).unwrap();
        let scene = scene_in(root);
        let other = scene.with_file_name("02-Reed.md");
        fs::write(&scene, "First opening.").unwrap();
        fs::write(&other, "Other opening.").unwrap();
        crate::sessions::tests::own_data();
        with_id(root);
        let (p, i) = open_with(root, "First draft.");
        bring_home(&p).unwrap();
        keep(&p, i).unwrap();
        let earlier = folder(root);

        fs::write(&other, "Other opening rewritten.").unwrap();
        let (q, i) = open_with(root, "Final text.");
        keep(&q, i).unwrap();
        assert_ne!(earlier, folder(root));
        fs::write(&scene, "Final text.").unwrap();
        crate::recovery::clear(root, &scene);
        let q = Project::load(root).unwrap();
        bring_home(&q).unwrap();
        assert!(pending(&q).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn r5_a_checkpoint_uses_the_id_assigned_after_the_project_opened() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        fs::create_dir_all(root.join("manuscript/01-One")).unwrap();
        fs::write(scene_in(root), "First opening.").unwrap();
        crate::sessions::tests::own_data();
        with_id(root);
        let (p, i) = open_with(root, "Kept in the open editor.");
        bring_home(&p).unwrap();
        crate::sessions::assign_id(root, true).unwrap();
        keep(&p, i).unwrap();
        let q = Project::load(root).unwrap();
        bring_home(&q).unwrap();
        let found = pending(&q);
        assert_eq!(found.len(), 1);
        assert!(found[0].text.contains("Kept in the open editor."));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_interrupted_id_change_keeps_the_away_copy_discoverable() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("manuscript/01-One")).unwrap();
        fs::write(scene_in(root), "First opening.").unwrap();
        crate::sessions::tests::own_data();
        with_id(root);
        let (p, i) = open_with(root, "Words saved elsewhere.");
        bring_home(&p).unwrap();
        keep(&p, i).unwrap();
        crate::sessions::AFTER_ID_WRITE.set(true);
        assert!(std::panic::catch_unwind(|| crate::sessions::assign_id(root, true)).is_err());
        let q = Project::load(root).unwrap();
        bring_home(&q).unwrap();
        let found = pending(&q);
        assert_eq!(found.len(), 1);
        assert!(found[0].text.contains("Words saved elsewhere."));
    }

    /// Nobody would know that there are words to ask for.
    #[test]
    fn words_that_cant_be_looked_for_are_an_error() {
        TEST_STORAGE.set(Some(tempfile::tempdir().unwrap()));
        let root = project_at("cant_look");
        let (p, i) = open_with(&root, "Words to keep.");
        bring_home(&p).unwrap();
        keep(&p, i).unwrap();
        let storage = on_this_computer();
        let record = folder(&root).join(Record::FILE);
        for hidden in [&storage, &record] {
            let aside = hidden.with_extension("aside");
            fs::rename(hidden, &aside).unwrap();
            if *hidden == storage {
                fs::write(hidden, "").unwrap();
            } else {
                fs::create_dir(hidden).unwrap();
            }
            let said = bring_home(&p);
            let _ = fs::remove_file(hidden).or_else(|_| fs::remove_dir(hidden));
            fs::rename(&aside, hidden).unwrap();
            let said = format!("{:#}", said.unwrap_err());
            assert!(said.contains(&*hidden.to_string_lossy()), "{said}");
        }
        // Nor if the note about whose words they are is damaged.
        let note = fs::read(&record).unwrap();
        for damaged in [&note[..note.len() / 2], b"project = \"\xff\""] {
            fs::write(&record, damaged).unwrap();
            let said = format!("{:#}", bring_home(&p).unwrap_err());
            assert!(said.contains(&*record.to_string_lossy()), "{said}");
        }
        fs::write(&record, &note).unwrap();
        bring_home(&Project::load(&root).unwrap()).unwrap();
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_unreadable_away_record_stops_the_id_change() {
        TEST_STORAGE.set(Some(tempfile::tempdir().unwrap()));
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("manuscript/01-One")).unwrap();
        fs::write(scene_in(root), "First opening.").unwrap();
        crate::sessions::tests::own_data();
        with_id(root);
        let id = crate::sessions::id_of(root);
        let (p, i) = open_with(root, "Words saved elsewhere.");
        bring_home(&p).unwrap();
        keep(&p, i).unwrap();
        let record = folder(root).join(Record::FILE);
        let bytes = fs::read(&record).unwrap();
        fs::remove_file(&record).unwrap();
        fs::create_dir(&record).unwrap();
        let changed = crate::sessions::assign_id(root, true);
        fs::remove_dir(&record).unwrap();
        fs::write(&record, bytes).unwrap();
        assert!(changed.is_err());
        assert_eq!(crate::sessions::id_of(root), id);
        let q = Project::load(root).unwrap();
        bring_home(&q).unwrap();
        assert_eq!(pending(&q).len(), 1);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn r7c_prior_unreadable_away_record_stops_the_id_change() {
        TEST_STORAGE.set(Some(tempfile::tempdir().unwrap()));
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("manuscript/01-One")).unwrap();
        fs::write(scene_in(root), "First opening.").unwrap();
        crate::sessions::tests::own_data();
        with_id(root);
        let id = crate::sessions::id_of(root);
        let (p, i) = open_with(root, "Words saved elsewhere.");
        bring_home(&p).unwrap();
        keep(&p, i).unwrap();
        mine().retain(|_, copy| copy.root != root);
        let record = folder(root).join(Record::FILE);
        let bytes = fs::read(&record).unwrap();
        fs::remove_file(&record).unwrap();
        fs::create_dir(&record).unwrap();
        let changed = crate::sessions::assign_id(root, true);
        fs::remove_dir(&record).unwrap();
        fs::write(&record, bytes).unwrap();
        assert!(changed.is_err());
        assert_eq!(crate::sessions::id_of(root), id);
        let q = Project::load(root).unwrap();
        bring_home(&q).unwrap();
        assert_eq!(pending(&q).len(), 1);
    }

    /// The power went before a record had its name, so there are no words yet.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_record_cut_short_never_stops_a_new_project() {
        TEST_STORAGE.set(Some(tempfile::tempdir().unwrap()));
        let old = on_this_computer().join("grimoire-old");
        fs::create_dir_all(&old).unwrap();
        let cut = crate::atomic::temp_path(&old.join(Record::FILE));
        fs::write(cut, "project = ").unwrap();
        let root = tempfile::tempdir().unwrap();
        crate::sessions::assign_id(root.path(), false).unwrap();
        assert!(crate::sessions::id_of(root.path()).is_some());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn r7c_first_id_survives_a_move_before_notification() {
        let dir = tempfile::tempdir().unwrap();
        let root = &dir.path().join("before");
        fs::create_dir_all(root.join("manuscript/01-One")).unwrap();
        fs::write(scene_in(root), "Short.").unwrap();
        crate::sessions::tests::own_data();
        let (p, i) = open_with(root, "Away words.");
        bring_home(&p).unwrap();
        keep(&p, i).unwrap();
        crate::sessions::AFTER_ID_WRITE.set(true);
        assert!(std::panic::catch_unwind(|| crate::sessions::assign_id(root, true)).is_err());
        let new = dir.path().join("after");
        fs::rename(root, &new).unwrap();
        let q = Project::load(&new).unwrap();
        bring_home(&q).unwrap();
        assert_eq!(pending(&q).len(), 1);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn r7c_rotation_without_birth_time_keeps_recovery() {
        NO_BIRTH.set(true);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("manuscript/01-One")).unwrap();
        fs::write(scene_in(root), "Short.").unwrap();
        crate::sessions::tests::own_data();
        with_id(root);
        let (p, i) = open_with(root, "Away words.");
        bring_home(&p).unwrap();
        keep(&p, i).unwrap();
        let old = crate::sessions::id_of(root);
        if crate::sessions::assign_id(root, true).is_err() {
            assert_eq!(crate::sessions::id_of(root), old);
        }
        let q = Project::load(root).unwrap();
        bring_home(&q).unwrap();
        NO_BIRTH.set(false);
        assert_eq!(pending(&q).len(), 1);
    }

    #[test]
    fn r3_reuse_scene() {
        let root = project_at("reuse_scene");
        fs::write(scene_in(&root), "Start.").unwrap();
        with_id(&root);
        let (p, i) = open_with(&root, "Words to keep.");
        bring_home(&p).unwrap();
        keep(&p, i).unwrap();
        let moved = scene_in(&root).with_file_name("02-Stone.md");
        fs::rename(scene_in(&root), &moved).unwrap();
        fs::write(scene_in(&root), "Different.").unwrap();
        let q = Project::load(&root).unwrap();
        bring_home(&q).unwrap();
        let found = pending(&q);
        assert_eq!(found.len(), 1);
        assert!(found[0].scene == moved || found[0].scene.starts_with(root.join(NO_SCENE)));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn r4_a_late_keep_still_belongs_to_the_open_project() {
        let d = tempfile::tempdir().unwrap();
        let root = project_at("late-keep");
        let other = project_at("late-other");
        with_id(&root);
        with_id(&other);
        let (p, i) = open_with(&root, "Only the first writer's words.");
        bring_home(&p).unwrap();
        let gone = d.path().join("gone");
        fs::rename(&root, &gone).unwrap();
        fs::rename(&other, &root).unwrap();
        let replacement = Project::load(&root).unwrap();
        bring_home(&replacement).unwrap();
        keep(&p, i).unwrap();
        bring_home(&replacement).unwrap();
        assert!(pending(&replacement).is_empty());
        let returned = Project::load(&gone).unwrap();
        bring_home(&returned).unwrap();
        assert_eq!(pending(&returned).len(), 1);
    }

    #[test]
    fn r4_later_copies_have_their_own_scene_fingerprints() {
        let root = project_at("later-scene");
        with_id(&root);
        let first = scene_in(&root);
        let second = first.with_file_name("02-Stone.md");
        let third = first.with_file_name("03-Reed.md");
        fs::write(&first, "First opening.").unwrap();
        fs::write(&second, "Other opening.").unwrap();
        let (mut p, _) = open_with(&root, "Tentative words.");
        let i = p.nodes.iter().position(|n| n.path == second).unwrap();
        p.nodes[i].body = "Other unsaved words.".into();
        bring_home(&p).unwrap();
        keep(&p, i).unwrap();

        fs::write(&first, "New opening.").unwrap();
        fs::write(&third, "First opening.").unwrap();
        let (q, i) = open_with(&root, "Tentative words.");
        keep(&q, i).unwrap();
        let q = Project::load(&root).unwrap();
        bring_home(&q).unwrap();
        let found = pending(&q);
        assert_eq!(found.len(), 2);
        assert!(
            found
                .iter()
                .any(|item| item.scene == first && item.text.contains("Tentative words."))
        );
        assert!(
            found
                .iter()
                .any(|item| item.scene == second && item.text.contains("Other unsaved words."))
        );
    }

    #[test]
    fn r4_a_matching_internal_file_is_not_a_saved_scene() {
        let root = project_at("reserved-recovery");
        with_id(&root);
        let (p, i) = open_with(&root, "Words with no scene.");
        let rel = scene_in(Path::new(""));
        let reserved = root.join(NO_SCENE).join(rel);
        fs::create_dir_all(reserved.parent().unwrap()).unwrap();
        fs::write(&reserved, p.nodes[i].file_text()).unwrap();
        bring_home(&p).unwrap();
        keep(&p, i).unwrap();
        fs::remove_file(scene_in(&root)).unwrap();
        let q = Project::load(&root).unwrap();
        bring_home(&q).unwrap();
        let found = pending(&q);
        assert_eq!(found.len(), 1);
        assert!(found[0].text.contains("Words with no scene."));
    }

    #[test]
    fn r3_id_after_keep() {
        let root = project_at("id_after_keep");
        fs::write(scene_in(&root), "Start.").unwrap();

        let (p, i) = open_with(&root, "Words to keep.");
        bring_home(&p).unwrap();
        keep(&p, i).unwrap();
        with_id(&root);
        let gone = beside(&root);
        fs::rename(&root, &gone).unwrap();
        let q = Project::load(&gone).unwrap();
        bring_home(&q).unwrap();
        assert_eq!(pending(&q).len(), 1);
        fs::rename(gone, &root).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    /// The disk can have another number after a restart. A project gets its ID
    /// then, and its words still belong to it.
    #[cfg(target_os = "linux")]
    #[test]
    fn words_from_before_a_restart_belong_to_a_project_that_gets_its_id_after() {
        for id in [false, true] {
            let root = project_at(&format!("other_number_{id}"));
            fs::write(scene_in(&root), "Start.").unwrap();
            let (p, i) = open_with(&root, "Words to keep.");
            bring_home(&p).unwrap();
            keep(&p, i).unwrap();
            drop(p);
            let base = folder(&root);
            let mut r = Record::read(&base).unwrap();
            let was = r.directory.take().unwrap();
            let (disk, rest) = was.split_once(':').unwrap();
            r.directory = Some(format!("{}:{rest}", disk.parse::<u64>().unwrap() + 1));
            fs::write(base.join(Record::FILE), toml::to_string(&r).unwrap()).unwrap();
            mine().retain(|_, copy| copy.root != root);
            if id {
                with_id(&root);
            }
            let q = Project::load(&root).unwrap();
            bring_home(&q).unwrap();
            assert_eq!(pending(&q).len(), 1, "with an ID: {id}");
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn r3_empty_match() {
        let root = project_at("empty_match");
        fs::write(scene_in(&root), "").unwrap();
        with_id(&root);
        let (p, _) = open_with(&root, "Words to keep.");
        bring_home(&p).unwrap();
        assert!(p.is_still_there());
        let gone = beside(&root);
        fs::rename(&root, &gone).unwrap();
        fs::create_dir_all(scene_in(&root).parent().unwrap()).unwrap();
        fs::write(scene_in(&root), "").unwrap();
        with_id(&root);
        assert!(!p.is_still_there());
        fs::remove_dir_all(gone).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn r3_starter() {
        let root = project_at("starter");
        fs::write(scene_in(&root), "Start.").unwrap();

        let (p, i) = open_with(&root, "Words to keep.");
        bring_home(&p).unwrap();
        keep(&p, i).unwrap();
        let old = folder(&root);
        let gone = beside(&root);
        fs::rename(&root, &gone).unwrap();
        fs::create_dir_all(scene_in(&root).parent().unwrap()).unwrap();
        fs::write(scene_in(&root), "Start.").unwrap();
        let q = Project::load(&root).unwrap();
        bring_home(&q).unwrap();
        assert!(pending(&q).is_empty());
        throw_away(&old);
        fs::remove_dir_all(gone).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn r3_reserve_recovery() {
        TEST_STORAGE.set(Some(tempfile::tempdir().unwrap()));
        let root = project_at("reserve_recovery");
        fs::write(scene_in(&root), "Start.").unwrap();
        with_id(&root);
        let (p, i) = open_with(&root, "Words to keep.");
        bring_home(&p).unwrap();
        let first = folder(&root);
        RACE.with(|f| {
            f.set(Some(|base| {
                fs::create_dir_all(base).unwrap();
                fs::write(base.join(Record::FILE), "project='other'\nid='other'").unwrap();
            }))
        });
        keep(&p, i).unwrap();
        assert!(
            !first
                .join(this_run())
                .join(scene_in(Path::new("")))
                .exists()
        );
        assert_eq!(Record::read(&first).unwrap().id.as_deref(), Some("other"));
        assert_eq!(
            Record::read(&folder(&root)).unwrap().id,
            crate::sessions::id_of(&root)
        );
        fs::remove_dir_all(first).unwrap();
        bring_home(&p).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_project_out_of_reach_keeps_its_words_on_this_computer() {
        for elsewhere in [false, true] {
            let root = project_at(if elsewhere { "moved" } else { "unplugged" });
            let gone = root.with_extension("gone");
            let _ = fs::remove_dir_all(&gone);
            let (p, i) = open_with(&root, "Typed on the train.\n");
            fs::rename(&root, &gone).unwrap();
            assert!(recovery_keep(&p, i).is_err(), "nothing is made there");
            keep(&p, i).unwrap();
            assert!(!root.exists());

            let back = if elsewhere {
                gone.clone()
            } else {
                fs::rename(&gone, &root).unwrap();
                root.clone()
            };
            let p = Project::load(&back).unwrap();
            bring_home(&p).unwrap();
            assert!(!folder(&root).exists(), "nothing left behind");
            let found = pending(&p);
            assert_eq!(found.len(), 1);
            assert!(found[0].text.contains("Typed on the train."));
            assert_eq!(found[0].scene, scene_in(&back));
            fs::remove_dir_all(&back).unwrap();
        }
    }

    fn recovery_keep(p: &Project, i: usize) -> Result<()> {
        super::super::keep(&p.root, &p.nodes[i].path, &p.nodes[i].file_text())
    }

    #[test]
    fn another_project_never_gets_the_words() {
        let root = project_at("whose");
        let other = project_at("other");
        fs::write(scene_in(&other), "Someone else's page. ".repeat(40)).unwrap();
        let (p, i) = open_with(&root, "Private words.\n");
        fs::remove_dir_all(&root).unwrap();
        keep(&p, i).unwrap();
        let original = folder(&root);
        // Neither where it is, nor in the place of the one that's away.
        fs::rename(
            other.join("manuscript/01-One"),
            other.join("manuscript/01-Theirs"),
        )
        .unwrap();
        for at in [&other, &root] {
            if at == &root {
                fs::rename(&other, &root).unwrap();
            }
            let q = Project::load(at).unwrap();
            bring_home(&q).unwrap();
            assert!(pending(&q).is_empty());
        }
        assert!(original.is_dir(), "still waiting for its own project");
        throw_away(&original);
        fs::remove_dir_all(&root).unwrap();
    }

    /// Take away a folder that all tests share the parent of, in its turn.
    fn throw_away(folder: &Path) {
        #[cfg(target_os = "linux")]
        let _turn = reservation().unwrap();
        let _ = fs::remove_dir_all(folder);
    }

    /// Give the project at `root` the id a project has once WrOS has made or opened it.
    fn with_id(root: &Path) {
        crate::sessions::assign_id(root, false).unwrap();
    }

    /// A place beside `root` with nothing in it.
    fn beside(root: &Path) -> PathBuf {
        let gone = root.with_extension("gone");
        let _ = fs::remove_dir_all(&gone);
        gone
    }

    /// Another window of WrOS gave the project a new ID, and this one doesn't know.
    #[test]
    fn words_kept_under_an_id_that_was_just_replaced_come_home() {
        let root = project_at("id-replaced");
        with_id(&root);
        let gone = beside(&root);
        let (p, i) = open_with(&root, "Typed on the train.\n");
        bring_home(&p).unwrap();
        let id = crate::project_files::path(&root, crate::project_files::FileKind::Id);
        fs::write(id, "0123456789abcdef\n").unwrap();
        fs::rename(&root, &gone).unwrap();
        keep(&p, i).unwrap();
        fs::rename(&gone, &root).unwrap();
        let p = Project::load(&root).unwrap();
        bring_home(&p).unwrap();
        assert_eq!(pending(&p).len(), 1);
        fs::remove_dir_all(&root).unwrap();
    }

    /// The same, and the project is at another place from then on. A copy of it
    /// is another project.
    #[cfg(target_os = "linux")]
    #[test]
    fn words_kept_under_a_replaced_id_find_a_project_that_moved() {
        for copied in [false, true] {
            let root = project_at("id-replaced-moved");
            with_id(&root);
            let gone = beside(&root);
            let (p, i) = open_with(&root, "Typed on the train.\n");
            bring_home(&p).unwrap();
            let id = crate::project_files::path(&root, crate::project_files::FileKind::Id);
            fs::write(id, "0123456789abcdef\n").unwrap();
            if copied {
                let cp = std::process::Command::new("cp")
                    .args([std::ffi::OsStr::new("-a"), root.as_ref(), gone.as_ref()])
                    .status();
                assert!(cp.unwrap().success());
                fs::remove_dir_all(&root).unwrap();
            } else {
                fs::rename(&root, &gone).unwrap();
            }
            keep(&p, i).unwrap();
            let q = Project::load(&gone).unwrap();
            bring_home(&q).unwrap();
            assert_eq!(pending(&q).len(), usize::from(!copied), "copied: {copied}");
            fs::remove_dir_all(&gone).unwrap();
        }
    }

    /// The words are in the scene, and another program saves there just then.
    #[test]
    fn words_that_leave_the_scene_while_they_come_home_are_kept() {
        let root = project_at("left-again");
        with_id(&root);
        let gone = beside(&root);
        fs::write(scene_in(&root), "Typed on the train.\n").unwrap();
        let (p, i) = open_with(&root, "Typed on the train.\n");
        bring_home(&p).unwrap();
        fs::rename(&root, &gone).unwrap();
        keep(&p, i).unwrap();
        fs::rename(&gone, &root).unwrap();
        IS_THERE.set(Some(|scene| fs::write(scene, "Theirs.\n").unwrap()));
        let p = Project::load(&root).unwrap();
        bring_home(&p).unwrap();
        assert!(IS_THERE.take().is_none());
        assert_eq!(pending(&p).len(), 1);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_moved_project_of_short_scenes_gets_its_words() {
        let root = project_at("short-moved");
        fs::write(scene_in(&root), "A short start.\n").unwrap();
        with_id(&root);
        let gone = beside(&root);
        let (p, i) = open_with(&root, "Typed on the train.\n");
        bring_home(&p).unwrap();
        fs::rename(&root, &gone).unwrap();
        keep(&p, i).unwrap();
        let kept = folder(&root);

        let p = Project::load(&gone).unwrap();
        bring_home(&p).unwrap();
        assert!(!kept.exists(), "nothing left behind");
        let found = pending(&p);
        assert_eq!(found.len(), 1);
        assert!(found[0].text.contains("Typed on the train."));
        fs::remove_dir_all(&gone).unwrap();
    }

    #[test]
    fn a_project_with_the_same_layout_never_gets_anothers_words() {
        for ids in [false, true] {
            let tag = if ids { "layout-ids" } else { "layout" };
            let root = project_at(tag);
            let other = project_at(&format!("{tag}-other"));
            if ids {
                with_id(&root);
                with_id(&other);
            }
            let gone = beside(&root);
            let (p, i) = open_with(&root, "Private words.\n");
            bring_home(&p).unwrap();
            fs::rename(&root, &gone).unwrap();
            keep(&p, i).unwrap();
            let kept = folder(&root);

            fs::rename(&other, &root).unwrap();
            let q = Project::load(&root).unwrap();
            bring_home(&q).unwrap();
            assert!(pending(&q).is_empty(), "{tag}: another project's words");
            assert!(kept.is_dir(), "{tag}: still waiting for its own project");

            fs::rename(&root, &other).unwrap();
            fs::rename(&gone, &root).unwrap();
            if ids {
                // Somebody wrote in it on another computer meanwhile.
                fs::write(scene_in(&root), "Another page by now.\n").unwrap();
            }
            let p = Project::load(&root).unwrap();
            bring_home(&p).unwrap();
            assert_eq!(pending(&p).len(), 1, "{tag}");
            fs::remove_dir_all(&root).unwrap();
            fs::remove_dir_all(&other).unwrap();
        }
    }

    #[test]
    fn r2_a_shared_scene_does_not_overrule_different_ids() {
        let d = tempfile::tempdir().unwrap();
        crate::sessions::tests::own_data();
        let root = d.path().join("Tide");
        for p in [&root, &d.path().join("new")] {
            fs::create_dir_all(scene_in(p).parent().unwrap()).unwrap();
            fs::write(scene_in(p), "Ink and fire and salt. ".repeat(40)).unwrap();
            with_id(p);
        }
        let (p, i) = open_with(&root, "First.\n");
        bring_home(&p).unwrap();
        keep(&p, i).unwrap();
        fs::rename(&root, d.path().join("old")).unwrap();
        fs::rename(d.path().join("new"), &root).unwrap();
        let q = Project::load(&root).unwrap();
        bring_home(&q).unwrap();
        let wrong = pending(&q);
        fs::rename(&root, d.path().join("new")).unwrap();
        fs::rename(d.path().join("old"), &root).unwrap();
        bring_home(&p).unwrap();
        assert!(wrong.is_empty());
    }

    #[test]
    fn r2_two_projects_without_ids_keep_their_own_copies() {
        crate::sessions::tests::own_data();
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        fs::create_dir_all(scene_in(r).parent().unwrap()).unwrap();
        fs::write(scene_in(r), "One.").unwrap();
        let (p, i) = open_with(r, "First.\n");
        bring_home(&p).unwrap();
        keep(&p, i).unwrap();
        let a = folder(r);
        fs::write(scene_in(r), "Two.").unwrap();
        let (q, j) = open_with(r, "Second.\n");
        bring_home(&q).unwrap();
        keep(&q, j).unwrap();
        let b = folder(r);
        clear(r, &scene_in(r));
        fs::write(scene_in(r), "One.").unwrap();
        let p = Project::load(r).unwrap();
        bring_home(&p).unwrap();
        assert_ne!(a, b);
        assert!(pending(&p).iter().any(|item| item.text.contains("First.")));
    }

    #[test]
    fn two_projects_at_one_place_keep_their_words_apart() {
        let root = project_at("apart");
        let other = project_at("apart-other");
        with_id(&root);
        with_id(&other);
        let gone = beside(&root);
        let (p, i) = open_with(&root, "The first one's words.\n");
        bring_home(&p).unwrap();
        fs::rename(&root, &gone).unwrap();
        keep(&p, i).unwrap();
        fs::rename(&other, &root).unwrap();
        let (q, j) = open_with(&root, "The second one's words.\n");
        bring_home(&q).unwrap();
        fs::rename(&root, &other).unwrap();
        keep(&q, j).unwrap();

        for (at, words) in [(&gone, "The first"), (&other, "The second")] {
            fs::rename(at, &root).unwrap();
            let back = Project::load(&root).unwrap();
            bring_home(&back).unwrap();
            let found = pending(&back);
            assert_eq!(found.len(), 1, "{words}");
            assert!(found[0].text.contains(words), "{}", found[0].text);
            fs::rename(&root, at).unwrap();
        }
        fs::remove_dir_all(&gone).unwrap();
        fs::remove_dir_all(&other).unwrap();
    }

    /// One window brings words home while another is still keeping newer ones under that name.
    #[test]
    fn words_kept_while_others_come_home_are_never_lost() {
        let root = project_at("newer");
        let (mut p, i) = open_with(&root, "");
        for round in 0..160 {
            p.nodes[i].body = format!("Early words {round}.\n");
            keep(&p, i).unwrap();
            p.nodes[i].body = format!("Later words {round}.\n");
            std::thread::scope(|s| {
                let home = s.spawn(|| bring_home(&Project::load(&root).unwrap()));
                std::thread::sleep(std::time::Duration::from_micros(round % 40 * 25));
                // The empty folders can go just as this is written. WrOS tries again then, too.
                assert!((0..1000).any(|_| keep(&p, i).is_ok()));
                let _ = home.join().unwrap();
            });
            let later = p.nodes[i].file_text();
            // Opening can give the project a directory identity between keeps.
            // The later copy may be in a second folder. It must be offered on reopen.
            let back = Project::load(&root).unwrap();
            bring_home(&back).unwrap();
            assert!(
                pending(&back)
                    .iter()
                    .any(|item| item.scene == scene_in(&root) && item.text == later),
                "round {round}: the later words are gone"
            );
            let _ = fs::remove_dir_all(dir(&root));
        }
        throw_away(&folder(&root));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_project_that_was_renumbered_meanwhile_still_gets_its_words() {
        let root = project_at("renumbered");
        let (p, i) = open_with(
            &root,
            "Kept for later.
",
        );
        keep(&p, i).unwrap();
        let chapters = root.join("manuscript");
        fs::rename(chapters.join("01-One"), chapters.join("02-One")).unwrap();
        let p = Project::load(&root).unwrap();
        bring_home(&p).unwrap();
        assert!(!folder(&root).exists(), "nothing left behind");
        assert_eq!(pending(&p).len(), 1);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn words_that_cant_come_home_stay_where_they_are() {
        let root = project_at("blocked");
        let (p, i) = open_with(&root, "Not to be lost.\n");
        keep(&p, i).unwrap();
        fs::create_dir_all(root.join(".grimoire")).unwrap();
        fs::write(dir(&root), "in the way").unwrap();
        let p = Project::load(&root).unwrap();
        let why = format!("{:#}", bring_home(&p).unwrap_err());
        assert!(why.contains(&folder(&root).display().to_string()), "{why}");
        fs::remove_file(dir(&root)).unwrap();
        bring_home(&p).unwrap();
        assert_eq!(pending(&p).len(), 1);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn r2_keeping_the_same_words_retries_directory_sync() {
        crate::sessions::tests::own_data();
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        fs::create_dir_all(scene_in(r).parent().unwrap()).unwrap();
        fs::write(scene_in(r), "Rain.").unwrap();
        let (p, i) = open_with(r, "Wet ink.");
        bring_home(&p).unwrap();
        FAIL_DIRECTORY_SYNC.set(true);
        let first = keep(&p, i);
        let retry = keep(&p, i);
        FAIL_DIRECTORY_SYNC.set(false);
        clear(r, &scene_in(r));
        assert!(first.is_err() && retry.is_err());
    }

    #[test]
    fn r2_bringing_home_retries_directory_sync() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        fs::create_dir(r.join("manuscript")).unwrap();
        let from = r.join("kept");
        fs::write(&from, "Wet ink.").unwrap();
        let rel = Path::new("manuscript/Dawn.md");
        FAIL_DIRECTORY_SYNC.set(true);
        let first = take_in(r, rel, &from);
        let retry = take_in(r, rel, &from);
        FAIL_DIRECTORY_SYNC.set(false);
        assert!(first.is_err() && retry.is_err() && from.exists());
    }

    #[test]
    fn r8_a_copy_stays_until_the_same_words_in_the_scene_are_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        fs::create_dir(r.join("manuscript")).unwrap();
        let rel = Path::new("manuscript/Dawn.md");
        // Another program just wrote them, and the disk doesn't have them yet.
        fs::write(r.join(rel), "Wet ink.").unwrap();
        let from = r.join("kept");
        fs::write(&from, "Wet ink.").unwrap();
        crate::atomic::drive::FLUSH_FAILS.set(true);
        let first = take_in(r, rel, &from);
        crate::atomic::drive::FLUSH_FAILS.set(false);
        assert!(first.is_err() && from.exists());
        take_in(r, rel, &from).unwrap();
        assert!(!from.exists());
    }

    #[test]
    fn a_save_lets_go_of_the_copy() {
        let root = project_at("saved");
        let (p, i) = open_with(&root, "Words.\n");
        keep(&p, i).unwrap();
        assert!(folder(&root).is_dir());
        super::super::clear(&root, &p.nodes[i].path);
        assert!(!folder(&root).exists());
        fs::remove_dir_all(&root).unwrap();
    }
}
