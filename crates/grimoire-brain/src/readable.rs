//! Publish affected Markdown pages from a consistent SQLite read snapshot.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};

use rusqlite::{Connection, OptionalExtension, params};

use crate::model::{Change, NodeId};
use crate::projection::{Result, op_key};
use crate::search;
#[cfg(not(target_os = "linux"))]
use crate::storage;

pub(crate) fn create_tables(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS readable_pending(
            page TEXT PRIMARY KEY, stamp BLOB NOT NULL
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS readable_reset(
            singleton INTEGER PRIMARY KEY CHECK(singleton=1), stamp BLOB NOT NULL
         );",
    )?;
    Ok(())
}

pub(crate) fn rebuilt(db: &Connection, stamp: &[u8]) -> Result<()> {
    db.prepare_cached(
        "INSERT OR REPLACE INTO readable_pending SELECT node,?1 FROM live_outline WHERE parent=''",
    )?
    .execute([stamp])?;
    db.execute(
        "INSERT OR REPLACE INTO readable_reset VALUES (1,?1)",
        [stamp],
    )?;
    Ok(())
}

fn root_of(db: &Connection, node: &str) -> Result<Option<String>> {
    Ok(db
        .prepare_cached(
            "WITH RECURSIVE ancestors(node,parent) AS (
            SELECT node,parent FROM live_outline WHERE node=?1
            UNION ALL
            SELECT above.node,above.parent FROM live_outline AS above
            JOIN ancestors ON above.node=ancestors.parent
         ) SELECT node FROM ancestors WHERE parent=''",
        )?
        .query_row([node], |row| row.get(0))
        .optional()?)
}

pub(crate) fn affected_root(db: &Connection, change: &Change) -> Result<Option<String>> {
    let node = match change {
        Change::Create { node, .. }
        | Change::InsertText { node, .. }
        | Change::Move { node, .. }
        | Change::SetField { node, .. }
        | Change::SetTag { node, .. }
        | Change::SetLink { node, .. }
        | Change::SetSearch { node, .. } => serde_json::to_string(node)?,
        Change::PutEdition { key, .. } => serde_json::to_string(&key.work)?,
        Change::EditText { token, .. } => {
            let node = db
                .prepare_cached("SELECT node FROM live_notes WHERE token=?1")?
                .query_row([op_key(*token)], |row| row.get::<_, String>(0))
                .optional()?;
            return match node {
                Some(node) => root_of(db, &node),
                None => Ok(None),
            };
        }
        _ => return Ok(None),
    };
    root_of(db, &node)
}

pub(crate) fn mark_edit(
    db: &Connection,
    change: &Change,
    created: NodeId,
    previous: Option<String>,
    stamp: &[u8],
) -> Result<()> {
    let current = match change {
        Change::CreateWithText { .. } | Change::CreateWork { .. } => {
            root_of(db, &serde_json::to_string(&created)?)?
        }
        _ => affected_root(db, change)?,
    };
    for page in [previous, current].into_iter().flatten() {
        db.prepare_cached("INSERT OR REPLACE INTO readable_pending VALUES (?1,?2)")?
            .execute(params![page, stamp])?;
    }
    if let Change::DefineField { tag, .. } = change {
        db.prepare_cached(
            "WITH RECURSIVE branches(node,parent) AS (
               SELECT o.node,o.parent FROM live_outline AS o
               JOIN note_tags AS t ON t.node=o.node WHERE t.target=?1
               UNION
               SELECT o.node,o.parent FROM live_outline AS o JOIN branches AS b ON o.node=b.parent
             ) INSERT OR REPLACE INTO readable_pending SELECT node,?2 FROM branches WHERE parent=''",
        )?.execute(params![serde_json::to_string(tag)?, stamp])?;
    }
    let target = match change {
        Change::Move { node, .. } => Some(serde_json::to_string(node)?),
        Change::EditText { token, .. } => db
            .prepare_cached("SELECT node FROM live_notes WHERE token=?1")?
            .query_row([op_key(*token)], |row| row.get::<_, String>(0))
            .optional()?,
        _ => None,
    };
    if let Some(target) = target {
        db.prepare_cached(
            "WITH RECURSIVE moved(node) AS (
                 SELECT ?1 UNION ALL SELECT o.node FROM live_outline AS o
                 JOIN moved ON o.parent=moved.node WHERE ?2
             ), branches(node,parent) AS (
                 SELECT o.node,o.parent FROM live_outline AS o WHERE o.node IN (
                     SELECT l.node FROM note_links AS l JOIN moved ON moved.node=l.target
                     UNION SELECT t.node FROM note_tags AS t JOIN moved ON moved.node=t.target
                 )
                 UNION SELECT o.node,o.parent FROM live_outline AS o JOIN branches AS b ON o.node=b.parent
             ) INSERT OR REPLACE INTO readable_pending SELECT node,?3 FROM branches WHERE parent=''",
        )?.execute(params![target, matches!(change, Change::Move { .. }), stamp])?;
    }
    Ok(())
}

pub(crate) struct ReadableWorker {
    wake: mpsc::SyncSender<()>,
    errors: mpsc::Receiver<String>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl ReadableWorker {
    pub(crate) fn start(db: PathBuf, directory: PathBuf) -> Result<Self> {
        let (wake, work) = mpsc::sync_channel(1);
        let (report, errors) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_worker = stop.clone();
        let thread = thread::Builder::new()
            .name("Brain Markdown".into())
            .spawn(move || {
                let mut first = true;
                let mut last_dir: Option<(u64, u64)> = None;
                while work.recv().is_ok() && !stop_worker.load(Ordering::Relaxed) {
                    if let Err(error) =
                        export(&db, &directory, &stop_worker, first, &mut last_dir)
                    {
                        first = true;
                        let _ = report.try_send(error.to_string());
                    } else {
                        first = false;
                    }
                }
            })?;
        Ok(Self {
            wake,
            errors,
            stop,
            thread: Some(thread),
        })
    }

    pub(crate) fn notify(&self) {
        let _ = self.wake.try_send(());
    }

    pub(crate) fn error(&self) -> Option<String> {
        self.errors.try_recv().ok()
    }
}

impl Drop for ReadableWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.notify();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn ensure_dir_unchanged(dir: &ReadableDir, directory: &Path) -> Result<()> {
    if !dir.matches_path(directory) {
        return Err(io::Error::other(
            "Markdown copies directory changed; waiting to retry",
        )
        .into());
    }
    Ok(())
}

fn export(
    path: &Path,
    directory: &Path,
    stop: &AtomicBool,
    first: bool,
    last_dir: &mut Option<(u64, u64)>,
) -> Result<()> {
    let dir = ReadableDir::open_or_create(directory)?;
    let dir_changed = last_dir.is_some() && *last_dir != dir.identity();
    let db = Connection::open(path)?;
    db.busy_timeout(std::time::Duration::from_secs(2))?;
    db.pragma_update(None, "synchronous", "NORMAL")?;
    if first || dir_changed {
        recover_copies(&db, &dir, stop)?;
    }
    let reset: Option<Vec<u8>> = db
        .query_row("SELECT stamp FROM readable_reset", [], |row| row.get(0))
        .optional()?;
    if let Some(reset) = reset {
        for name in dir.list_names()? {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            if let Some(id) = name
                .strip_suffix(".md")
                .and_then(|stem| stem.parse::<NodeId>().ok())
                && !is_page(&db, &serde_json::to_string(&id)?)?
            {
                dir.remove_file(&name)?;
            }
        }
        db.execute("DELETE FROM readable_reset WHERE stamp=?1", [reset])?;
    }
    while !stop.load(Ordering::Relaxed) {
        let read = db.unchecked_transaction()?;
        let job: Option<(String, Vec<u8>)> = read
            .prepare_cached("SELECT page,stamp FROM readable_pending ORDER BY page LIMIT 1")?
            .query_row([], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        let Some((page, stamp)) = job else {
            let stamp: Option<Vec<u8>> = read
                .prepare_cached("SELECT stamp FROM view_state")?
                .query_row([], |row| row.get(0))
                .optional()?;
            read.commit()?;
            ensure_dir_unchanged(&dir, directory)?;
            if let Some(stamp) = stamp {
                let version = stamp_text(&stamp);
                if dir.read_to_string(".version").ok().as_deref() != Some(&version) {
                    dir.write_atomic(".version", version.as_bytes())?;
                }
                ensure_dir_unchanged(&dir, directory)?;
            }
            let _: (i64, i64, i64) = db.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?;
            *last_dir = dir.identity();
            return Ok(());
        };
        let id: NodeId = serde_json::from_str(&page)?;
        let file_name = format!("{}.md", id.external_id());
        if is_page(&read, &page)? {
            let mut staged = dir.stage(&file_name)?;
            if !render(&read, &mut staged, id, &page, stop)? {
                return Ok(());
            }
            read.commit()?;
            ensure_dir_unchanged(&dir, directory)?;
            staged.publish()?;
            ensure_dir_unchanged(&dir, directory)?;
        } else {
            read.commit()?;
            ensure_dir_unchanged(&dir, directory)?;
            dir.remove_file(&file_name)?;
            ensure_dir_unchanged(&dir, directory)?;
        }
        db.prepare_cached("DELETE FROM readable_pending WHERE page=?1 AND stamp=?2")?
            .execute(params![page, stamp])?;
    }
    Ok(())
}

fn stamp_text(stamp: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(stamp.len() * 2);
    for byte in stamp {
        text.push(char::from(HEX[(byte >> 4) as usize]));
        text.push(char::from(HEX[(byte & 0xf) as usize]));
    }
    text
}

fn recover_copies(db: &Connection, dir: &ReadableDir, stop: &AtomicBool) -> Result<()> {
    let stamp: Option<Vec<u8>> = db
        .query_row("SELECT stamp FROM view_state", [], |row| row.get(0))
        .optional()?;
    let Some(stamp) = stamp else {
        return Ok(());
    };
    let pending: bool =
        db.query_row("SELECT EXISTS(SELECT 1 FROM readable_pending)", [], |row| {
            row.get(0)
        })?;
    let version = dir.read_to_string(".version").ok();
    if !pending && version.as_deref() != Some(&stamp_text(&stamp)) {
        return rebuilt(db, &stamp);
    }
    // Detect a removed or truncated copy even when the last recorded version is current.
    let mut last = String::new();
    while !stop.load(Ordering::Relaxed) {
        let keys: Vec<String> = db
            .prepare_cached(
                "SELECT node FROM live_outline WHERE parent='' AND node>?1 ORDER BY node LIMIT 64",
            )?
            .query_map([&last], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let Some(end) = keys.last() else {
            break;
        };
        for key in &keys {
            let node: NodeId = serde_json::from_str(key)?;
            let copy_name = format!("{}.md", node.external_id());
            let needs_refresh = if !dir.is_regular_file(&copy_name) {
                true
            } else {
                copy_is_incomplete(db, node, key, dir, &copy_name, stop)?
            };
            if needs_refresh {
                db.prepare_cached("INSERT OR IGNORE INTO readable_pending VALUES (?1,?2)")?
                    .execute(params![key, stamp])?;
            }
        }
        last.clone_from(end);
    }
    Ok(())
}

struct CompareWriter<R: Read> {
    reader: R,
    buf: [u8; 8192],
    pos: usize,
    len: usize,
    mismatch: bool,
}

impl<R: Read> CompareWriter<R> {
    fn new(reader: R) -> Self {
        Self {
            reader,
            buf: [0; 8192],
            pos: 0,
            len: 0,
            mismatch: false,
        }
    }

    fn fill(&mut self) -> io::Result<usize> {
        self.pos = 0;
        self.len = self.reader.read(&mut self.buf)?;
        Ok(self.len)
    }

    fn at_eof(&mut self) -> io::Result<bool> {
        if self.mismatch {
            return Ok(false);
        }
        if self.pos < self.len {
            return Ok(false);
        }
        Ok(self.fill()? == 0)
    }
}

impl<R: Read> Write for CompareWriter<R> {
    fn write(&mut self, mut data: &[u8]) -> io::Result<usize> {
        let total = data.len();
        if self.mismatch {
            return Ok(total);
        }
        while !data.is_empty() {
            if self.pos == self.len && self.fill()? == 0 {
                self.mismatch = true;
                return Ok(total);
            }
            let take = data.len().min(self.len - self.pos);
            if data[..take] != self.buf[self.pos..self.pos + take] {
                self.mismatch = true;
                return Ok(total);
            }
            self.pos += take;
            data = &data[take..];
        }
        Ok(total)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Stream-compare an existing copy against the rendered output so missing root
/// bodies, truncated children, and stale files are detected without buffering
/// the entire page in memory.
fn copy_is_incomplete(
    db: &Connection,
    node: NodeId,
    key: &str,
    dir: &ReadableDir,
    copy_name: &str,
    stop: &AtomicBool,
) -> Result<bool> {
    let exists: bool = db
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM live_notes WHERE node=?1)")?
        .query_row([key], |row| row.get(0))?;
    if !exists {
        return Ok(false);
    }
    let Ok(file) = dir.open_regular_read(copy_name) else {
        return Ok(true);
    };
    let mut cmp = CompareWriter::new(file);
    let rendered = match render(db, &mut cmp, node, key, stop) {
        Ok(done) => done,
        Err(err)
            if err.downcast_ref::<rusqlite::Error>()
                == Some(&rusqlite::Error::QueryReturnedNoRows) =>
        {
            return Ok(false);
        }
        Err(err) => return Err(err),
    };
    if !rendered {
        return Ok(false);
    }
    Ok(cmp.mismatch || !cmp.at_eof()?)
}

fn is_page(db: &Connection, key: &str) -> Result<bool> {
    Ok(db
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM live_outline WHERE node=?1 AND parent='')")?
        .query_row([key], |row| row.get(0))?)
}

#[cfg(target_os = "linux")]
struct ReadableDir {
    fd: std::os::fd::OwnedFd,
    id: (u64, u64),
}

#[cfg(target_os = "linux")]
impl ReadableDir {
    fn open_or_create(directory: &Path) -> Result<Self> {
        use std::ffi::CString;
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        use std::os::unix::ffi::OsStrExt;

        let parent = directory
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let leaf = directory
            .file_name()
            .ok_or_else(|| io::Error::other("missing Markdown directory name"))?;
        fs::create_dir_all(parent)?;
        let parent_c = CString::new(parent.as_os_str().as_bytes())
            .map_err(|_| io::Error::other("invalid Markdown parent directory path"))?;
        let leaf_c = CString::new(leaf.as_bytes())
            .map_err(|_| io::Error::other("invalid Markdown directory name"))?;
        // SAFETY: valid NUL-terminated C strings passed to open/mkdirat/openat; returned fds are owned.
        let parent_fd = unsafe {
            let raw = libc::open(
                parent_c.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            );
            if raw < 0 {
                return Err(io::Error::last_os_error().into());
            }
            OwnedFd::from_raw_fd(raw)
        };
        let mk = unsafe { libc::mkdirat(parent_fd.as_raw_fd(), leaf_c.as_ptr(), 0o777) };
        if mk < 0 {
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::AlreadyExists {
                return Err(err.into());
            }
        }
        let dir_fd = unsafe {
            let raw = libc::openat(
                parent_fd.as_raw_fd(),
                leaf_c.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            );
            if raw < 0 {
                let err = io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::ELOOP) {
                    return Err(io::Error::other(
                        "Markdown copies directory must not be a symlink",
                    )
                    .into());
                }
                return Err(err.into());
            }
            OwnedFd::from_raw_fd(raw)
        };
        let mut stat = std::mem::MaybeUninit::<libc::stat>::zeroed();
        let rc = unsafe { libc::fstat(dir_fd.as_raw_fd(), stat.as_mut_ptr()) };
        if rc != 0 {
            return Err(io::Error::last_os_error().into());
        }
        let st = unsafe { stat.assume_init() };
        Ok(Self {
            fd: dir_fd,
            id: (st.st_dev, st.st_ino),
        })
    }

    fn identity(&self) -> Option<(u64, u64)> {
        Some(self.id)
    }

    fn matches_path(&self, directory: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        fs::symlink_metadata(directory).is_ok_and(|meta| {
            !meta.file_type().is_symlink()
                && meta.file_type().is_dir()
                && (meta.dev(), meta.ino()) == self.id
        })
    }

    fn list_names(&self) -> Result<Vec<String>> {
        use std::ffi::CStr;
        use std::os::fd::AsRawFd;

        let dup = unsafe { libc::fcntl(self.fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
        if dup < 0 {
            return Err(io::Error::last_os_error().into());
        }
        let stream = unsafe { libc::fdopendir(dup) };
        if stream.is_null() {
            let err = io::Error::last_os_error();
            unsafe { libc::close(dup) };
            return Err(err.into());
        }
        let mut names = Vec::new();
        loop {
            unsafe { *libc::__errno_location() = 0 };
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() {
                let err = unsafe { *libc::__errno_location() };
                unsafe { libc::closedir(stream) };
                if err != 0 {
                    return Err(io::Error::from_raw_os_error(err).into());
                }
                break;
            }
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
            let bytes = name.to_bytes();
            if bytes == b"." || bytes == b".." {
                continue;
            }
            if let Ok(text) = std::str::from_utf8(bytes) {
                names.push(text.to_owned());
            }
        }
        Ok(names)
    }

    fn is_regular_file(&self, name: &str) -> bool {
        use std::ffi::CString;
        use std::os::fd::AsRawFd;

        let Ok(c_name) = CString::new(name) else {
            return false;
        };
        let mut stat = std::mem::MaybeUninit::<libc::stat>::zeroed();
        let rc = unsafe {
            libc::fstatat(
                self.fd.as_raw_fd(),
                c_name.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if rc != 0 {
            return false;
        }
        let st = unsafe { stat.assume_init() };
        (st.st_mode & libc::S_IFMT) == libc::S_IFREG
    }

    fn open_regular_read(&self, name: &str) -> io::Result<fs::File> {
        use std::ffi::CString;
        use std::os::fd::{AsRawFd, FromRawFd};

        let c_name =
            CString::new(name).map_err(|_| io::Error::other("invalid Markdown copy file name"))?;
        let raw = unsafe {
            libc::openat(
                self.fd.as_raw_fd(),
                c_name.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        let file = unsafe { fs::File::from_raw_fd(raw) };
        if !file.metadata()?.file_type().is_file() {
            return Err(io::Error::other("Markdown copy is not a regular file"));
        }
        Ok(file)
    }

    fn read_to_string(&self, name: &str) -> io::Result<String> {
        let mut file = self.open_regular_read(name)?;
        let mut text = String::new();
        file.read_to_string(&mut text)?;
        Ok(text)
    }

    fn sync(&self) -> io::Result<()> {
        use std::os::fd::AsRawFd;
        let rc = unsafe { libc::fsync(self.fd.as_raw_fd()) };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn stage(&self, name: &str) -> Result<StagedCopy<'_>> {
        use std::ffi::CString;
        use std::os::fd::{AsRawFd, FromRawFd};
        use std::sync::atomic::AtomicU64;

        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dest =
            CString::new(name).map_err(|_| io::Error::other("invalid Markdown copy file name"))?;
        let tmp_name = format!(
            ".readable-{}-{}.tmp",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let tmp = CString::new(tmp_name.as_str())
            .map_err(|_| io::Error::other("invalid temporary copy file name"))?;
        let raw = unsafe {
            libc::openat(
                self.fd.as_raw_fd(),
                tmp.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600,
            )
        };
        if raw < 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(StagedCopy {
            dir: self,
            file: Some(unsafe { fs::File::from_raw_fd(raw) }),
            tmp,
            dest,
            published: false,
        })
    }

    fn write_atomic(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let mut staged = self.stage(name)?;
        staged.write_all(bytes)?;
        staged.publish()
    }

    fn remove_file(&self, name: &str) -> Result<()> {
        use std::ffi::CString;
        use std::os::fd::AsRawFd;

        let c_name =
            CString::new(name).map_err(|_| io::Error::other("invalid Markdown copy file name"))?;
        let rc = unsafe { libc::unlinkat(self.fd.as_raw_fd(), c_name.as_ptr(), 0) };
        if rc < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::NotFound {
                return Ok(());
            }
            return Err(err.into());
        }
        self.sync()?;
        Ok(())
    }
}

#[cfg(target_os = "linux")]
struct StagedCopy<'a> {
    dir: &'a ReadableDir,
    file: Option<fs::File>,
    tmp: std::ffi::CString,
    dest: std::ffi::CString,
    published: bool,
}

#[cfg(target_os = "linux")]
impl Write for StagedCopy<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.file
            .as_mut()
            .ok_or_else(|| io::Error::other("staging file closed"))?
            .write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file
            .as_mut()
            .ok_or_else(|| io::Error::other("staging file closed"))?
            .flush()
    }
}

#[cfg(target_os = "linux")]
impl StagedCopy<'_> {
    fn publish(mut self) -> Result<()> {
        use std::os::fd::AsRawFd;

        if let Some(mut file) = self.file.take() {
            file.flush()?;
            file.sync_all()?;
        }
        let rc = unsafe {
            libc::renameat(
                self.dir.fd.as_raw_fd(),
                self.tmp.as_ptr(),
                self.dir.fd.as_raw_fd(),
                self.dest.as_ptr(),
            )
        };
        if rc < 0 {
            return Err(io::Error::last_os_error().into());
        }
        self.published = true;
        self.dir.sync()?;
        Ok(())
    }
}

#[cfg(target_os = "linux")]
impl Drop for StagedCopy<'_> {
    fn drop(&mut self) {
        let _ = self.file.take();
        if !self.published {
            use std::os::fd::AsRawFd;
            unsafe { libc::unlinkat(self.dir.fd.as_raw_fd(), self.tmp.as_ptr(), 0) };
        }
    }
}

#[cfg(not(target_os = "linux"))]
struct ReadableDir {
    path: PathBuf,
}

#[cfg(not(target_os = "linux"))]
impl ReadableDir {
    fn open_or_create(directory: &Path) -> Result<Self> {
        if let Ok(meta) = fs::symlink_metadata(directory) {
            if meta.file_type().is_symlink() {
                return Err(
                    io::Error::other("Markdown copies directory must not be a symlink").into(),
                );
            }
        }
        fs::create_dir_all(directory)?;
        Ok(Self {
            path: directory.to_path_buf(),
        })
    }

    fn identity(&self) -> Option<(u64, u64)> {
        None
    }

    fn matches_path(&self, directory: &Path) -> bool {
        fs::symlink_metadata(directory)
            .is_ok_and(|meta| !meta.file_type().is_symlink() && meta.file_type().is_dir())
    }

    fn list_names(&self) -> Result<Vec<String>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(&self.path)? {
            if let Ok(name) = entry?.file_name().into_string() {
                names.push(name);
            }
        }
        Ok(names)
    }

    fn is_regular_file(&self, name: &str) -> bool {
        fs::symlink_metadata(self.path.join(name)).is_ok_and(|meta| meta.file_type().is_file())
    }

    fn open_regular_read(&self, name: &str) -> io::Result<fs::File> {
        let path = self.path.join(name);
        if !fs::symlink_metadata(&path)?.file_type().is_file() {
            return Err(io::Error::other("Markdown copy is not a regular file"));
        }
        let file = fs::File::open(path)?;
        if !file.metadata()?.file_type().is_file() {
            return Err(io::Error::other("Markdown copy is not a regular file"));
        }
        Ok(file)
    }

    fn read_to_string(&self, name: &str) -> io::Result<String> {
        let mut file = self.open_regular_read(name)?;
        let mut text = String::new();
        file.read_to_string(&mut text)?;
        Ok(text)
    }

    fn stage(&self, name: &str) -> Result<StagedCopy<'_>> {
        Ok(StagedCopy {
            dir: self,
            file: tempfile::NamedTempFile::new_in(&self.path)?,
            dest: self.path.join(name),
        })
    }

    fn write_atomic(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let mut staged = self.stage(name)?;
        staged.write_all(bytes)?;
        staged.publish()
    }

    fn remove_file(&self, name: &str) -> Result<()> {
        match fs::remove_file(self.path.join(name)) {
            Ok(()) => storage::sync_directory(&self.path)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }
}

#[cfg(not(target_os = "linux"))]
struct StagedCopy<'a> {
    dir: &'a ReadableDir,
    file: tempfile::NamedTempFile,
    dest: PathBuf,
}

#[cfg(not(target_os = "linux"))]
impl Write for StagedCopy<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.file.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(not(target_os = "linux"))]
impl StagedCopy<'_> {
    fn publish(mut self) -> Result<()> {
        self.file.flush()?;
        self.file.as_file().sync_all()?;
        self.file.persist(&self.dest)?;
        storage::sync_directory(&self.dir.path)?;
        Ok(())
    }
}

fn render(
    db: &Connection,
    output: &mut impl Write,
    root: NodeId,
    key: &str,
    stop: &AtomicBool,
) -> Result<bool> {
    let title: String = db
        .prepare_cached("SELECT body FROM live_notes WHERE node=?1")?
        .query_row([key], |row| row.get(0))?;
    let mut lines = title.lines();
    let heading = match root {
        NodeId::Today(date) => date.to_string(),
        NodeId::Builtin(tag) if title.is_empty() => tag.name().into(),
        _ => lines.next().unwrap_or("").into(),
    };
    let rest: Vec<&str> = match root {
        NodeId::Today(_) => title.lines().collect(),
        NodeId::Builtin(_) if title.is_empty() => Vec::new(),
        _ => lines.collect(),
    };
    writeln!(
        output,
        "<a id=\"{}\"></a>\n# {}\n",
        root.external_id(),
        heading
    )?;
    let start = rest
        .iter()
        .position(|line| !line.is_empty())
        .unwrap_or(rest.len());
    if start < rest.len() {
        let mut open_fence: Option<(char, usize)> = None;
        let mut open_html: Option<OpenHtmlBlock> = None;
        for line in &rest[start..] {
            writeln!(output, "{line}")?;
            if open_fence.is_none() {
                if let Some(block) = open_html {
                    match block {
                        OpenHtmlBlock::UntilMarker(end_marker) => {
                            if line.to_ascii_lowercase().contains(end_marker) {
                                open_html = None;
                            }
                        }
                        OpenHtmlBlock::UntilBlankLine => {
                            if line.trim().is_empty() {
                                open_html = None;
                            }
                        }
                    }
                    continue;
                }
                if let Some(block) = html_block_start(line) {
                    match block {
                        OpenHtmlBlock::UntilMarker(end_marker) => {
                            if !line.to_ascii_lowercase().contains(end_marker) {
                                open_html = Some(block);
                            }
                        }
                        OpenHtmlBlock::UntilBlankLine => {
                            open_html = Some(block);
                        }
                    }
                    continue;
                }
            }
            open_fence = next_code_fence_state(open_fence, line);
        }
        if let Some((ch, len)) = open_fence {
            for _ in 0..len {
                write!(output, "{ch}")?;
            }
            writeln!(output)?;
        }
        writeln!(output)?;
    }
    write_details(db, output, root, "")?;
    let mut parents = vec![(key.to_owned(), -1)];
    while !parents.is_empty() {
        if stop.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let depth = parents.len() - 1;
        let (parent, offset) = &mut parents[depth];
        let child: Option<(String, String, i64)> = db
            .prepare_cached(
                "SELECT outline.node,notes.body,outline.position FROM live_outline AS outline
             JOIN live_notes AS notes ON notes.node=outline.node
             WHERE outline.parent=?1 AND outline.position>?2 ORDER BY outline.position LIMIT 1",
            )?
            .query_row(params![&*parent, *offset], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()?;
        if let Some((key, text, position)) = child {
            *offset = position;
            let id: NodeId = serde_json::from_str(&key)?;
            let indent = "  ".repeat(depth);
            let mut lines = text.lines();
            writeln!(
                output,
                "{indent}- <a id=\"{}\"></a>{}",
                id.external_id(),
                lines.next().unwrap_or("")
            )?;
            for line in lines {
                writeln!(output, "{indent}  {line}")?;
            }
            write_details(db, output, id, &format!("{indent}  "))?;
            parents.push((key, -1));
        } else {
            parents.pop();
        }
    }
    Ok(true)
}

fn write_details(
    db: &Connection,
    output: &mut impl Write,
    node: NodeId,
    indent: &str,
) -> Result<()> {
    let details = search::details(db, node)?;
    let mut schema = std::collections::BTreeMap::new();
    for tag in details.tags {
        let name = match tag {
            NodeId::Builtin(tag) => tag.name().into(),
            _ => crate::projection::read_note(db, tag)?.unwrap_or_else(|| tag.external_id()),
        };
        writeln!(output, "{indent}  Tag: {name}")?;
        schema.extend(search::fields_for_tag(db, tag)?);
    }
    for (field, value) in details.fields {
        let name = schema
            .get(&field)
            .map(|spec| spec.name.clone())
            .unwrap_or(serde_json::to_string(&field)?);
        writeln!(output, "{indent}  {name}: {value}")?;
    }
    for target in details.links {
        let id = target.external_id();
        let title = crate::projection::read_note(db, target)?.unwrap_or_else(|| id.clone());
        let title = title.lines().next().unwrap_or(&id).replace(['[', ']'], "");
        if let Some(root) = root_of(db, &serde_json::to_string(&target)?)? {
            let root: NodeId = serde_json::from_str(&root)?;
            writeln!(
                output,
                "{indent}  [{title}]({}.md#{id})",
                root.external_id()
            )?;
        } else {
            writeln!(output, "{indent}  Unresolved link: {id}")?;
        }
    }
    if let Some(query) = details.query {
        writeln!(
            output,
            "{indent}  Saved search: {}",
            serde_json::to_string(&query)?
        )?;
    }
    Ok(())
}

fn next_code_fence_state(open: Option<(char, usize)>, line: &str) -> Option<(char, usize)> {
    let leading_spaces = line.bytes().take_while(|b| *b == b' ').count();
    if leading_spaces > 3 {
        return open;
    }
    let trimmed = &line[leading_spaces..];
    let mut chars = trimmed.chars();
    let Some(marker) = chars.next().filter(|c| *c == '`' || *c == '~') else {
        return open;
    };
    let count = 1 + chars.clone().take_while(|c| *c == marker).count();
    if count < 3 {
        return open;
    }
    let after = &trimmed[count * marker.len_utf8()..];
    match open {
        None => {
            if marker == '`' && after.contains('`') {
                None
            } else {
                Some((marker, count))
            }
        }
        Some((open_char, open_len)) => {
            if marker == open_char && count >= open_len && after.trim().is_empty() {
                None
            } else {
                open
            }
        }
    }
}

#[derive(Clone, Copy)]
enum OpenHtmlBlock {
    UntilMarker(&'static str),
    UntilBlankLine,
}

fn is_html_block_tag(name: &str) -> bool {
    matches!(
        name,
        "address"
            | "article"
            | "aside"
            | "base"
            | "basefont"
            | "blockquote"
            | "body"
            | "caption"
            | "center"
            | "col"
            | "colgroup"
            | "dd"
            | "details"
            | "dialog"
            | "dir"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "frame"
            | "frameset"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "head"
            | "header"
            | "hr"
            | "html"
            | "iframe"
            | "legend"
            | "li"
            | "link"
            | "main"
            | "menu"
            | "menuitem"
            | "nav"
            | "noframes"
            | "ol"
            | "optgroup"
            | "option"
            | "p"
            | "param"
            | "search"
            | "section"
            | "summary"
            | "table"
            | "tbody"
            | "td"
            | "tfoot"
            | "th"
            | "thead"
            | "title"
            | "tr"
            | "track"
            | "ul"
    )
}

fn is_complete_html_tag_alone(trimmed: &str) -> bool {
    let Some(inner) = trimmed.strip_prefix('<') else {
        return false;
    };
    let (closing, rest) = match inner.strip_prefix('/') {
        Some(r) => (true, r),
        None => (false, inner),
    };
    let name_len = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'-')
        .count();
    if name_len == 0 || !rest.as_bytes()[0].is_ascii_alphabetic() {
        return false;
    }
    let after_name = rest[name_len..].trim_end();
    if closing {
        return after_name == ">";
    }
    let Some(before_close) = after_name.strip_suffix('>') else {
        return false;
    };
    let before_close = before_close.strip_suffix('/').unwrap_or(before_close);
    !before_close.contains('<') && !before_close.contains('>')
}

fn html_block_start(line: &str) -> Option<OpenHtmlBlock> {
    let leading_spaces = line.bytes().take_while(|&b| b == b' ').count();
    if leading_spaces > 3 {
        return None;
    }
    let trimmed = &line[leading_spaces..];
    if trimmed.starts_with("<!--") {
        return Some(OpenHtmlBlock::UntilMarker("-->"));
    }
    let lower = trimmed.to_ascii_lowercase();
    for (tag, end) in [
        ("<pre", "</pre>"),
        ("<script", "</script>"),
        ("<style", "</style>"),
        ("<textarea", "</textarea>"),
    ] {
        if let Some(rest) = lower.strip_prefix(tag)
            && (rest.is_empty()
                || rest.starts_with('>')
                || rest.starts_with(|c: char| c.is_ascii_whitespace()))
        {
            return Some(OpenHtmlBlock::UntilMarker(end));
        }
    }
    if let Some(after_lt) = lower.strip_prefix('<') {
        let after_slash = after_lt.strip_prefix('/').unwrap_or(after_lt);
        let name_len = after_slash
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric())
            .count();
        if name_len > 0 && is_html_block_tag(&after_slash[..name_len]) {
            let rest = &after_slash[name_len..];
            if rest.is_empty()
                || rest.starts_with('>')
                || rest.starts_with("/>")
                || rest.starts_with(|c: char| c.is_ascii_whitespace())
            {
                return Some(OpenHtmlBlock::UntilBlankLine);
            }
        }
    }
    if is_complete_html_tag_alone(trimmed) {
        return Some(OpenHtmlBlock::UntilBlankLine);
    }
    None
}

#[cfg(test)]
mod cr264g_fence_tests {
    use super::*;

    fn scan_open_fence(lines: &[&str]) -> Option<(char, usize)> {
        let mut open_fence: Option<(char, usize)> = None;
        let mut open_html: Option<OpenHtmlBlock> = None;
        for line in lines {
            if open_fence.is_none() {
                if let Some(block) = open_html {
                    match block {
                        OpenHtmlBlock::UntilMarker(end_marker) => {
                            if line.to_ascii_lowercase().contains(end_marker) {
                                open_html = None;
                            }
                        }
                        OpenHtmlBlock::UntilBlankLine => {
                            if line.trim().is_empty() {
                                open_html = None;
                            }
                        }
                    }
                    continue;
                }
                if let Some(block) = html_block_start(line) {
                    match block {
                        OpenHtmlBlock::UntilMarker(end_marker) => {
                            if !line.to_ascii_lowercase().contains(end_marker) {
                                open_html = Some(block);
                            }
                        }
                        OpenHtmlBlock::UntilBlankLine => {
                            open_html = Some(block);
                        }
                    }
                    continue;
                }
            }
            open_fence = next_code_fence_state(open_fence, line);
        }
        open_fence
    }

    #[test]
    fn cr264_4976658526_html_blocks_do_not_open_fences() {
        assert_eq!(scan_open_fence(&["<!--", "```", "-->"]), None);
        assert_eq!(scan_open_fence(&["<pre>", "```", "</pre>"]), None);
        assert_eq!(
            scan_open_fence(&["<div>", "```", "</div>", "", "after"]),
            None
        );
        assert_eq!(scan_open_fence(&["```rust", "let x = 1;"]), Some(('`', 3)));
    }
}

#[cfg(all(test, unix))]
mod cr264h_dir_tests {
    use super::*;

    #[test]
    fn cr264_4974106323_recovers_replacement_dir_and_keeps_pending_on_move() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db_path = tmp.path().join("projection.db");
        let dir_path = tmp.path().join("readable");
        let moved_path = tmp.path().join("readable-moved");
        let db = Connection::open(&db_path).expect("open db");
        db.execute_batch(
            "CREATE TABLE view_state(stamp BLOB);
             CREATE TABLE live_notes(node TEXT PRIMARY KEY, body TEXT NOT NULL);
             CREATE TABLE live_outline(parent TEXT NOT NULL, node TEXT NOT NULL, position INTEGER NOT NULL);
             CREATE TABLE note_links(node TEXT NOT NULL, target TEXT NOT NULL);
             CREATE TABLE note_tags(node TEXT NOT NULL, target TEXT NOT NULL);
             CREATE TABLE note_fields(node TEXT NOT NULL, field TEXT NOT NULL, value TEXT NOT NULL);
             CREATE TABLE saved_queries(node TEXT NOT NULL, query TEXT NOT NULL);
             CREATE TABLE readable_reset(stamp BLOB);
             CREATE TABLE readable_pending(page TEXT PRIMARY KEY, stamp BLOB);",
        )
        .expect("schema");
        let root_id = NodeId::Note(crate::model::OpId {
            clock: 1,
            device: 1,
        });
        let root_key = serde_json::to_string(&root_id).expect("json");
        let stamp = vec![1u8, 2, 3, 4];
        db.execute("INSERT INTO view_state VALUES (?1)", [&stamp])
            .expect("stamp");
        db.execute(
            "INSERT INTO live_notes VALUES (?1, ?2)",
            params![&root_key, "Root Title\nBody text"],
        )
        .expect("note");
        db.execute(
            "INSERT INTO live_outline VALUES ('', ?1, 0)",
            params![&root_key],
        )
        .expect("outline");
        drop(db);

        let stop = AtomicBool::new(false);
        let mut last_dir = None;
        // 1. First export creates the file in the original directory.
        export(&db_path, &dir_path, &stop, true, &mut last_dir).expect("first export");
        let expected_name = format!("{}.md", root_id.external_id());
        assert!(dir_path.join(&expected_name).is_file());
        assert!(last_dir.is_some());

        // 2. Move the directory aside and create an empty replacement.
        fs::rename(&dir_path, &moved_path).expect("rename");
        fs::create_dir(&dir_path).expect("recreate");

        // Even with first=false, changed directory identity must trigger recovery.
        export(&db_path, &dir_path, &stop, false, &mut last_dir).expect("recovery export");
        assert!(
            dir_path.join(&expected_name).is_file(),
            "replacement directory must receive missing copy after move"
        );

        // 3. After moving the opened directory, ensure_dir_unchanged must fail before ack.
        let opened = ReadableDir::open_or_create(&dir_path).expect("open dir");
        let moved2 = tmp.path().join("readable-moved-2");
        fs::rename(&dir_path, &moved2).expect("rename 2");
        fs::create_dir(&dir_path).expect("recreate 2");
        assert!(
            ensure_dir_unchanged(&opened, &dir_path).is_err(),
            "moved directory must fail identity check so pending job is not acknowledged"
        );
    }
}
