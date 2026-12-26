//! The graph cache's own folders, opened without following links.
//!
//! `graph-v1`, `graph-v1/generations` and `graph-v1/staging` are opened when
//! the manager opens, refusing any of them that is a symlink (or not a folder).
//! Every later file operation names a file inside one of those open folders, so
//! a folder that is swapped for a link afterwards can't redirect it. A folder
//! that was deleted is made and opened again, by the same rules, when the next
//! rebuild starts staging. On Linux the open folders
//! are reached through `/proc/self/fd`; listing and clean-up use the folder
//! handle itself and never follow a link.
//!
//! Only names the cache itself makes are ever removed. Anything else found in
//! the folders, including links that carry a cache name, is left alone.

use std::fs::{self, File, TryLockError};
use std::io;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::graph::projection::GRAPH_CACHE_SUBDIR;

use super::{GENERATIONS_DIR, STAGING_DIR};
use crate::graph::projection::rebuild::RebuildError;

const LOCK_FILE: &str = "LOCK";

/// Suffixes the cache's own writers add to a generation file name: SQLite's
/// sidecars and the temporary name used by checked writes.
const SIDECARS: [&str; 5] = ["", "-wal", "-shm", "-journal", ".new"];

/// Which of the cache's folders a name lives in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Folder {
    Root,
    Generations,
    Staging,
}

/// The three open cache folders plus the owner lock. They are shared with the
/// `CacheDirs` that follows when only some of the folders had to be opened
/// again.
pub(super) struct CacheDirs {
    root: Arc<OpenDir>,
    generations: Arc<OpenDir>,
    staging: Arc<OpenDir>,
    /// Held for the manager's whole life: one owner per cache at a time.
    _lock: Arc<OwnerLock>,
}

/// It ends when this is dropped. Closing the file alone isn't enough: a
/// program that is being started at that moment still has it open for an
/// instant, and the next manager would hear that the cache is in use.
struct OwnerLock(File);

impl Deref for OwnerLock {
    type Target = File;

    fn deref(&self) -> &File {
        &self.0
    }
}

impl Drop for OwnerLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

impl CacheDirs {
    /// Open (creating if needed) the cache folders under `cache_root` and take
    /// the owner lock.
    pub(super) fn open(cache_root: &Path) -> Result<Self, RebuildError> {
        fs::create_dir_all(cache_root)?;
        let base = OpenDir::open_base(cache_root)?;
        let root = base.child(GRAPH_CACHE_SUBDIR)?;
        let generations = root.child(GENERATIONS_DIR)?;
        let staging = root.child(STAGING_DIR)?;
        let lock = root.create_lock_file(LOCK_FILE)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(RebuildError::CacheBusy),
            Err(TryLockError::Error(err)) => return Err(err.into()),
        }
        Ok(Self {
            root: Arc::new(root),
            generations: Arc::new(generations),
            staging: Arc::new(staging),
            _lock: Arc::new(OwnerLock(lock)),
        })
    }

    /// Open the folders that were deleted (or moved away) since `self` was
    /// opened again, or return `None` if all of them are still in place.
    ///
    /// A new `graph-v1` comes with a new owner lock. If only a folder inside
    /// it is gone, the lock that is held stays the one that counts.
    pub(super) fn reopen_missing(&self, cache_root: &Path) -> Result<Option<Self>, RebuildError> {
        if !self.root.is_in_place() {
            return Self::open(cache_root).map(Some);
        }
        let child = |dir: &Arc<OpenDir>, name| -> Result<Arc<OpenDir>, RebuildError> {
            if dir.is_in_place() {
                Ok(Arc::clone(dir))
            } else {
                self.root.child(name).map(Arc::new)
            }
        };
        let generations = child(&self.generations, GENERATIONS_DIR)?;
        let staging = child(&self.staging, STAGING_DIR)?;
        if Arc::ptr_eq(&generations, &self.generations) && Arc::ptr_eq(&staging, &self.staging) {
            return Ok(None);
        }
        Ok(Some(Self {
            root: Arc::clone(&self.root),
            generations,
            staging,
            _lock: Arc::clone(&self._lock),
        }))
    }

    /// Whether both name the same open `generations` folder.
    pub(super) fn shares_generations(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.generations, &other.generations)
    }

    fn dir(&self, folder: Folder) -> &OpenDir {
        match folder {
            Folder::Root => &self.root,
            Folder::Generations => &self.generations,
            Folder::Staging => &self.staging,
        }
    }

    /// The folder's path as the caller named it, for messages and tests.
    pub(super) fn display_path(&self, folder: Folder) -> &Path {
        &self.dir(folder).display
    }

    /// A path to `name` inside the open folder, safe to hand to path-based
    /// APIs (SQLite, renames) for as long as `self` lives.
    pub(super) fn path(&self, folder: Folder, name: &str) -> PathBuf {
        self.dir(folder).inner_path(name)
    }

    /// The open folder itself, as a path that resolves through its handle.
    pub(super) fn folder_path(&self, folder: Folder) -> PathBuf {
        self.dir(folder).inner_path("")
    }

    /// Every entry name in the folder, without following anything.
    pub(super) fn names(&self, folder: Folder) -> io::Result<Vec<String>> {
        self.dir(folder).names()
    }

    /// Remove `name` from the folder only if it is a regular file (never a
    /// link or a folder). Missing files are fine.
    pub(super) fn remove_regular(&self, folder: Folder, name: &str) {
        let dir = self.dir(folder);
        if dir.is_regular_file(name) {
            let _ = dir.unlink(name);
        }
    }
}

/// The generation number in a file name the cache makes in `folder`:
/// `gen-<20 digits>.<ext>` in `generations`, `gen-<20 digits>.staging.<ext>`
/// in `staging`, optionally with one of the cache's sidecar suffixes. `None`
/// for any other name.
pub(super) fn generation_number(folder: Folder, name: &str) -> Option<u64> {
    for suffix in SIDECARS {
        let Some(base) = name.strip_suffix(suffix) else {
            continue;
        };
        if let Some(number) = base_generation_number(folder, base) {
            return Some(number);
        }
    }
    None
}

fn base_generation_number(folder: Folder, base: &str) -> Option<u64> {
    let rest = base.strip_prefix("gen-")?;
    let (digits, rest) = rest.split_at_checked(20)?;
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let rest = rest.strip_prefix('.')?;
    let ext = match folder {
        Folder::Staging => rest.strip_prefix("staging.")?,
        Folder::Generations => rest,
        Folder::Root => return None,
    };
    if ext.is_empty()
        || !ext
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    {
        return None;
    }
    digits.parse().ok()
}

/// The exact file name the cache gives generation `number` with `ext`.
pub(super) fn generation_filename(number: u64, ext: &str) -> String {
    format!("gen-{number:020}.{ext}")
}

pub(super) fn staging_filename(number: u64, ext: &str) -> String {
    format!("gen-{number:020}.staging.{ext}")
}

#[cfg(target_os = "linux")]
use linux::OpenDir;
#[cfg(not(target_os = "linux"))]
use portable::OpenDir;

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::{CStr, CString};
    use std::fs::{self, File, OpenOptions};
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};

    use crate::graph::projection::rebuild::RebuildError;

    pub(super) struct OpenDir {
        fd: OwnedFd,
        pub(super) display: PathBuf,
        /// Device and inode, which stay this folder's while `fd` is open.
        identity: Option<(u64, u64)>,
        /// `/proc/self/fd/<fd>` if it resolves to this very folder.
        through: Option<PathBuf>,
    }

    impl OpenDir {
        /// Open the caller's cache root. The caller chose this path, so links
        /// above the cache's own folders are followed as usual.
        pub(super) fn open_base(path: &Path) -> Result<Self, RebuildError> {
            let c_path = c_string(path.as_os_str().as_bytes())?;
            // SAFETY: valid NUL-terminated path; the returned fd is owned.
            let raw = unsafe {
                libc::open(
                    c_path.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
                )
            };
            if raw < 0 {
                return Err(io::Error::last_os_error().into());
            }
            // SAFETY: `raw` is a fresh fd we own.
            let fd = unsafe { OwnedFd::from_raw_fd(raw) };
            Ok(Self::new(fd, path.to_path_buf()))
        }

        /// Create (if missing) and open the child folder `name`, refusing a
        /// link or anything that isn't a folder.
        pub(super) fn child(&self, name: &str) -> Result<Self, RebuildError> {
            let c_name = c_string(name.as_bytes())?;
            // SAFETY: valid fd and NUL-terminated name.
            let made = unsafe { libc::mkdirat(self.fd.as_raw_fd(), c_name.as_ptr(), 0o777) };
            if made < 0 {
                let err = io::Error::last_os_error();
                if err.kind() != io::ErrorKind::AlreadyExists {
                    return Err(err.into());
                }
            }
            // SAFETY: valid fd and NUL-terminated name; the fd is owned.
            let raw = unsafe {
                libc::openat(
                    self.fd.as_raw_fd(),
                    c_name.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            let display = self.display.join(name);
            if raw < 0 {
                let err = io::Error::last_os_error();
                return Err(match err.raw_os_error() {
                    Some(libc::ELOOP) | Some(libc::ENOTDIR) => unsafe_folder(&display),
                    _ => err.into(),
                });
            }
            // SAFETY: `raw` is a fresh fd we own.
            let fd = unsafe { OwnedFd::from_raw_fd(raw) };
            Ok(Self::new(fd, display))
        }

        fn new(fd: OwnedFd, display: PathBuf) -> Self {
            let through = PathBuf::from(format!("/proc/self/fd/{}", fd.as_raw_fd()));
            let mut stat = std::mem::MaybeUninit::<libc::stat>::zeroed();
            // SAFETY: valid fd and writable stat buffer.
            let rc = unsafe { libc::fstat(fd.as_raw_fd(), stat.as_mut_ptr()) };
            let identity = (rc == 0).then(|| {
                // SAFETY: `fstat` succeeded and filled `stat`.
                let st = unsafe { stat.assume_init() };
                (st.st_dev, st.st_ino)
            });
            let same = identity.is_some()
                && fs::metadata(&through).is_ok_and(|m| Some((m.dev(), m.ino())) == identity);
            Self {
                fd,
                display,
                identity,
                through: same.then_some(through),
            }
        }

        /// Whether the folder's path still leads to this very folder: it
        /// wasn't deleted, moved away or replaced since it was opened.
        pub(super) fn is_in_place(&self) -> bool {
            fs::symlink_metadata(&self.display)
                .is_ok_and(|m| Some((m.dev(), m.ino())) == self.identity)
        }

        pub(super) fn inner_path(&self, name: &str) -> PathBuf {
            let base = self.through.as_ref().unwrap_or(&self.display);
            if name.is_empty() {
                base.clone()
            } else {
                base.join(name)
            }
        }

        pub(super) fn create_lock_file(&self, name: &str) -> Result<File, RebuildError> {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(self.inner_path(name))
                .map_err(|err| {
                    if err.raw_os_error() == Some(libc::ELOOP) {
                        unsafe_folder(&self.display.join(name))
                    } else {
                        err.into()
                    }
                })?;
            if !file.metadata()?.is_file() {
                return Err(unsafe_folder(&self.display.join(name)));
            }
            Ok(file)
        }

        pub(super) fn names(&self) -> io::Result<Vec<String>> {
            // SAFETY: duplicating a valid fd; the duplicate is handed to
            // `fdopendir`, which owns it until `closedir`.
            let dup = unsafe { libc::fcntl(self.fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
            if dup < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: `dup` is a valid directory fd.
            let stream = unsafe { libc::fdopendir(dup) };
            if stream.is_null() {
                let err = io::Error::last_os_error();
                // SAFETY: `dup` was not taken by `fdopendir`.
                unsafe { libc::close(dup) };
                return Err(err);
            }
            // Start from the beginning even if the fd was read before.
            // SAFETY: `stream` is a valid directory stream.
            unsafe { libc::rewinddir(stream) };
            let mut names = Vec::new();
            loop {
                // SAFETY: errno is thread-local.
                unsafe { *libc::__errno_location() = 0 };
                // SAFETY: `stream` is valid until `closedir` below.
                let entry = unsafe { libc::readdir(stream) };
                if entry.is_null() {
                    // SAFETY: errno is thread-local.
                    let err = unsafe { *libc::__errno_location() };
                    // SAFETY: closes `stream` and `dup` exactly once.
                    unsafe { libc::closedir(stream) };
                    if err != 0 {
                        return Err(io::Error::from_raw_os_error(err));
                    }
                    break;
                }
                // SAFETY: `d_name` is NUL-terminated within the entry.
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

        /// Put something that isn't a folder behind the handle, so that
        /// listing it fails.
        #[cfg(test)]
        pub(super) fn stop_listing(&self) {
            let file = tempfile::tempfile().unwrap();
            // SAFETY: both fds are valid, and `self.fd` stays owned by `self`.
            let rc = unsafe { libc::dup3(file.as_raw_fd(), self.fd.as_raw_fd(), libc::O_CLOEXEC) };
            assert!(rc >= 0);
        }

        pub(super) fn is_regular_file(&self, name: &str) -> bool {
            let Ok(c_name) = CString::new(name) else {
                return false;
            };
            let mut stat = std::mem::MaybeUninit::<libc::stat>::zeroed();
            // SAFETY: valid fd, NUL-terminated name, writable stat buffer.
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
            // SAFETY: `fstatat` succeeded and filled `stat`.
            let st = unsafe { stat.assume_init() };
            (st.st_mode & libc::S_IFMT) == libc::S_IFREG
        }

        pub(super) fn unlink(&self, name: &str) -> io::Result<()> {
            let c_name = CString::new(name).map_err(|_| io::Error::other("invalid cache name"))?;
            // SAFETY: valid fd and NUL-terminated name.
            let rc = unsafe { libc::unlinkat(self.fd.as_raw_fd(), c_name.as_ptr(), 0) };
            if rc < 0 {
                let err = io::Error::last_os_error();
                if err.kind() != io::ErrorKind::NotFound {
                    return Err(err);
                }
            }
            Ok(())
        }
    }

    fn c_string(bytes: &[u8]) -> Result<CString, RebuildError> {
        CString::new(bytes)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in cache path").into())
    }

    fn unsafe_folder(path: &Path) -> RebuildError {
        RebuildError::UnsafeCacheFolder(path.to_path_buf())
    }
}

#[cfg(not(target_os = "linux"))]
mod portable {
    use std::fs::{self, File, OpenOptions};
    use std::io;
    use std::path::{Path, PathBuf};

    use crate::graph::projection::rebuild::RebuildError;

    /// Without `openat`, folders are checked by path when opened.
    pub(super) struct OpenDir {
        pub(super) display: PathBuf,
    }

    impl OpenDir {
        pub(super) fn open_base(path: &Path) -> Result<Self, RebuildError> {
            Ok(Self {
                display: path.to_path_buf(),
            })
        }

        pub(super) fn child(&self, name: &str) -> Result<Self, RebuildError> {
            let display = self.display.join(name);
            match fs::create_dir(&display) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err.into()),
            }
            let meta = fs::symlink_metadata(&display)?;
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(RebuildError::UnsafeCacheFolder(display));
            }
            Ok(Self { display })
        }

        /// Whether there is a folder at the path. Without a handle, one that
        /// was deleted and made again by somebody else looks the same.
        pub(super) fn is_in_place(&self) -> bool {
            fs::symlink_metadata(&self.display).is_ok_and(|m| m.is_dir())
        }

        pub(super) fn inner_path(&self, name: &str) -> PathBuf {
            if name.is_empty() {
                self.display.clone()
            } else {
                self.display.join(name)
            }
        }

        pub(super) fn create_lock_file(&self, name: &str) -> Result<File, RebuildError> {
            let path = self.display.join(name);
            if fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file()) {
                return Err(RebuildError::UnsafeCacheFolder(path));
            }
            Ok(OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(path)?)
        }

        pub(super) fn names(&self) -> io::Result<Vec<String>> {
            let mut names = Vec::new();
            for entry in fs::read_dir(&self.display)? {
                if let Some(name) = entry?.file_name().to_str() {
                    names.push(name.to_owned());
                }
            }
            Ok(names)
        }

        pub(super) fn is_regular_file(&self, name: &str) -> bool {
            fs::symlink_metadata(self.display.join(name)).is_ok_and(|m| m.file_type().is_file())
        }

        pub(super) fn unlink(&self, name: &str) -> io::Result<()> {
            match fs::remove_file(self.display.join(name)) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
                _ => Ok(()),
            }
        }
    }
}

#[cfg(test)]
mod name_tests {
    use super::*;

    fn is_cache_name(folder: Folder, name: &str) -> bool {
        generation_number(folder, name).is_some()
    }

    #[test]
    fn only_cache_names_match() {
        let g = Folder::Generations;
        let s = Folder::Staging;
        assert_eq!(
            generation_number(g, "gen-00000000000000000003.ref"),
            Some(3)
        );
        assert_eq!(
            generation_number(g, "gen-00000000000000000003.sqlite-wal"),
            Some(3)
        );
        assert_eq!(
            generation_number(s, "gen-00000000000000000004.staging.ref.new"),
            Some(4)
        );
        assert!(!is_cache_name(g, "gen-00000000000000000003.staging.ref"));
        assert!(!is_cache_name(s, "gen-00000000000000000003.ref"));
        assert!(!is_cache_name(g, "gen-3.ref"));
        assert!(!is_cache_name(g, "gen-00000000000000000003.ref.bak"));
        assert!(!is_cache_name(g, "gen-00000000000000000003.r/f"));
        assert!(!is_cache_name(g, "gen-00000000000000000003."));
        assert!(!is_cache_name(g, "../gen-00000000000000000003.ref"));
        assert!(!is_cache_name(Folder::Root, "ACTIVE"));
        assert_eq!(
            generation_filename(5, "ref"),
            "gen-00000000000000000005.ref"
        );
        assert_eq!(
            staging_filename(5, "ref"),
            "gen-00000000000000000005.staging.ref"
        );
    }
}

#[cfg(test)]
mod lock_tests {
    use super::*;

    #[test]
    fn it_is_free_even_if_a_program_that_starts_still_has_the_file() {
        let cache = tempfile::tempdir().unwrap();
        let dirs = CacheDirs::open(cache.path()).unwrap();
        let program = dirs._lock.try_clone().unwrap();
        drop(dirs);
        assert!(CacheDirs::open(cache.path()).is_ok());
        drop(program);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod listing_tests {
    use super::*;

    #[test]
    fn a_folder_that_cannot_be_listed_is_not_an_empty_one() {
        let cache = tempfile::tempdir().unwrap();
        let dirs = CacheDirs::open(cache.path()).unwrap();
        assert_eq!(dirs.names(Folder::Staging).unwrap(), Vec::<String>::new());
        dirs.staging.stop_listing();
        assert!(dirs.names(Folder::Staging).is_err());
    }
}
