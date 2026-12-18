//! Stage a regular EPUB and address the library through held directory descriptors.

use std::ffi::{CString, OsStr};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use grimoire_core::epub::{EpubError, EpubReader, LimitKind, Package, limits::MAX_ARCHIVE_BYTES};

use super::{Media, MediaKind, hash_media, hash_media_until};
use crate::projection::Result;

pub(crate) const RESERVE: u64 = 512 * 1024 * 1024;

#[derive(Debug)]
pub struct StagedEpub {
    pub(crate) media: Media,
    pub package: Package,
    pub(crate) file: File,
    _lock: File,
}

impl StagedEpub {
    pub fn media(&self) -> &Media {
        &self.media
    }
}

pub fn is_epub(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("epub"))
}

pub fn is_download_ticket(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("acsm"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalPin {
    pub size: u64,
    pub mtime_secs: i64,
    pub mtime_nanos: i64,
    pub ctime_secs: i64,
    pub ctime_nanos: i64,
    pub ino: u64,
    pub dev: u64,
}

impl LocalPin {
    pub fn from_meta(meta: &fs::Metadata) -> Self {
        Self {
            size: meta.len(),
            mtime_secs: meta.mtime(),
            mtime_nanos: meta.mtime_nsec(),
            ctime_secs: meta.ctime(),
            ctime_nanos: meta.ctime_nsec(),
            ino: meta.ino(),
            dev: meta.dev(),
        }
    }

    fn matches(&self, meta: &fs::Metadata) -> bool {
        meta.len() == self.size
            && meta.mtime() == self.mtime_secs
            && meta.mtime_nsec() == self.mtime_nanos
            && meta.ctime() == self.ctime_secs
            && meta.ctime_nsec() == self.ctime_nanos
            && meta.ino() == self.ino
            && meta.dev() == self.dev
    }
}

pub fn stage_local(
    library: &Path,
    source_root: &Path,
    input: &Path,
    cancel: &AtomicBool,
    progress: impl FnMut(u64, u64),
) -> Result<StagedEpub> {
    stage_local_pinned(library, source_root, input, None, cancel, progress)
}

pub fn stage_local_pinned(
    library: &Path,
    source_root: &Path,
    input: &Path,
    expected: Option<LocalPin>,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, u64),
) -> Result<StagedEpub> {
    let source_root = Directory::open(source_root)?;
    let path = input
        .strip_prefix(source_root.original)
        .map_err(|_| "The selected EPUB is outside the import folder")?;
    let parent = source_root.walk(path.parent().ok_or("Choose an EPUB file")?)?;
    let name = path.file_name().ok_or("Choose an EPUB file")?;
    if is_download_ticket(path) {
        return Err("This is a DRM download ticket. WrOS needs the actual DRM-free EPUB.".into());
    }
    let mut source = parent.open_file(name)?;
    let before = source.metadata()?;
    if let Some(pin) = expected
        && !pin.matches(&before)
    {
        return Err(
            "This file changed since the list was loaded. Refresh and review it again.".into(),
        );
    }
    stage_stream(
        library,
        name,
        before.len(),
        cancel,
        &mut progress,
        |writer| {
            let input = &mut (&mut source).take(MAX_ARCHIVE_BYTES + 1);
            let (hash, size) = hash_media(input, writer)?;
            let after = source.metadata()?;
            let selected = parent.open_file(name)?.metadata()?;
            if before.len() != size
                || before.modified()? != after.modified()?
                || before.ctime() != after.ctime()
                || before.ctime_nsec() != after.ctime_nsec()
                || before.ino() != selected.ino()
                || before.dev() != selected.dev()
            {
                return Err(io::Error::other(
                    "The EPUB changed while it was being copied",
                ));
            }
            Ok((hash, size))
        },
    )
}

fn stage_stream(
    library: &Path,
    name: &OsStr,
    limit: u64,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(u64, u64),
    copy: impl FnOnce(&mut dyn Write) -> io::Result<(String, u64)>,
) -> Result<StagedEpub> {
    let library = Directory::open(library)?;
    let display = name.to_str().ok_or("Choose a file with a readable name")?;
    if limit > MAX_ARCHIVE_BYTES {
        return Err(EpubError::LimitExceeded(LimitKind::ArchiveBytes).into());
    }
    ensure_space(&library.file, limit)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(library.fd_path().join(".wros-epub-stage-lock"))?;
    if !lock.metadata()?.is_file() {
        return Err("The Commonplace EPUB staging lock is unavailable".into());
    }
    lock.try_lock().map_err(|error| match error {
        fs::TryLockError::WouldBlock => io::Error::other("An EPUB is already being added"),
        fs::TryLockError::Error(error) => error,
    })?;

    // O_TMPFILE leaves a linkable inode without a directory entry after an
    // interruption. Only the guarded publication can give it a durable name.
    let mut stage = OpenOptions::new()
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_TMPFILE)
        .open(library.fd_path())?;
    let mut copied = 0;
    let mut write = |data: &[u8]| {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("EPUB import cancelled"));
        }
        copied += data.len() as u64;
        if copied > MAX_ARCHIVE_BYTES {
            return Err(io::Error::other(EpubError::LimitExceeded(
                LimitKind::ArchiveBytes,
            )));
        }
        ensure_space(&stage, data.len() as u64)?;
        stage.write_all(data)?;
        progress(copied, limit);
        Ok(())
    };
    let (sha256, size) = copy(&mut WriteChunk(&mut write))?;
    let media = Media {
        sha256,
        size,
        name: display.to_owned(),
        kind: MediaKind::Epub,
    };
    if !media.is_valid() {
        return Err("The EPUB has an unsupported filename".into());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("EPUB import cancelled".into());
    }
    stage.rewind()?;
    let mut reader = EpubReader::open(&stage)?;
    let check = || {
        if cancel.load(Ordering::Relaxed) {
            Err(EpubError::Cancelled)
        } else {
            Ok(())
        }
    };
    reader.probe_readable_spine(&check)?;
    let package = reader.package().clone();
    stage.set_permissions(fs::Permissions::from_mode(0o444))?;
    stage.sync_all()?;
    let file = File::open(Path::new("/proc/self/fd").join(stage.as_raw_fd().to_string()))?;
    check()?;
    Ok(StagedEpub {
        media,
        package,
        file,
        _lock: lock,
    })
}

struct WriteChunk<F>(F);

impl<F: FnMut(&[u8]) -> io::Result<()>> Write for WriteChunk<F> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        (self.0)(data)?;
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn ensure_space(file: &File, additional: u64) -> io::Result<()> {
    ensure_space_with_reserve(file, additional, RESERVE)
}

pub(crate) fn ensure_space_with_reserve(
    file: &File,
    additional: u64,
    reserve: u64,
) -> io::Result<()> {
    let mut info = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // The descriptor is live and statvfs initializes the output on success.
    if unsafe { libc::fstatvfs(file.as_raw_fd(), info.as_mut_ptr()) } == -1 {
        return Err(io::Error::last_os_error());
    }
    let info = unsafe { info.assume_init() };
    let required = u128::from(reserve).saturating_add(u128::from(additional));
    if u128::from(info.f_bavail) * u128::from(info.f_frsize) < required {
        return Err(io::Error::other(
            "Keep at least 512 MiB free in Commonplace to add media",
        ));
    }
    Ok(())
}

pub(crate) struct Directory<'a> {
    pub(crate) file: File,
    pub(crate) original: &'a Path,
}

impl<'a> Directory<'a> {
    pub(crate) fn open(path: &'a Path) -> io::Result<Self> {
        if !path.is_absolute() {
            return Err(io::Error::other("Choose an absolute folder"));
        }
        let root = Self {
            file: directory(Path::new("/"))?,
            original: path,
        };
        let relative = path.strip_prefix("/").map_err(io::Error::other)?;
        root.walk(relative)
    }

    pub(crate) fn walk(&self, path: &Path) -> io::Result<Self> {
        let mut at = Self {
            file: self.file.try_clone()?,
            original: self.original,
        };
        for component in path.components() {
            let Component::Normal(name) = component else {
                return Err(io::Error::other("Unsafe EPUB folder path"));
            };
            at = at.child(name, false)?;
        }
        Ok(at)
    }

    pub(crate) fn fd_path(&self) -> PathBuf {
        Path::new("/proc/self/fd").join(self.file.as_raw_fd().to_string())
    }

    pub(crate) fn child(&self, name: &OsStr, create: bool) -> io::Result<Self> {
        let path = self.fd_path().join(name);
        if create {
            match fs::create_dir(&path) {
                Ok(()) => self.file.sync_all()?,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Ok(Self {
            file: directory(&path)?,
            original: self.original,
        })
    }

    pub(crate) fn open_file(&self, name: &OsStr) -> io::Result<File> {
        let entry = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
            .open(self.fd_path().join(name))?;
        if !entry.metadata()?.is_file() {
            return Err(io::Error::other("Choose a regular file"));
        }
        File::open(Path::new("/proc/self/fd").join(entry.as_raw_fd().to_string()))
    }

    pub(crate) fn link(&self, file: &File, name: &str) -> io::Result<()> {
        let source = CString::new(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
        let target = CString::new(name.as_bytes())?;
        // Link the already verified, live inode into the held directory.
        if unsafe {
            libc::linkat(
                libc::AT_FDCWD,
                source.as_ptr(),
                self.file.as_raw_fd(),
                target.as_ptr(),
                libc::AT_SYMLINK_FOLLOW,
            )
        } == -1
        {
            return Err(io::Error::last_os_error());
        }
        self.file.sync_all()
    }

    pub(crate) fn rename(&self, before: &str, target: &Self, after: &str) -> io::Result<()> {
        self.rename_unsynced(before, target, after)?;
        target.file.sync_all()?;
        self.file.sync_all()
    }

    /// The same no-replace rename without syncing either folder, for a caller
    /// that must finish handling the moved entry before a sync can fail.
    pub(crate) fn rename_unsynced(
        &self,
        before: &str,
        target: &Self,
        after: &str,
    ) -> io::Result<()> {
        let before = CString::new(before.as_bytes())?;
        let after = CString::new(after.as_bytes())?;
        // No external entry can be replaced by this same-filesystem rename.
        if unsafe {
            libc::renameat2(
                self.file.as_raw_fd(),
                before.as_ptr(),
                target.file.as_raw_fd(),
                after.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        } == -1
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub(crate) const DIFFERS: &'static str = "The stored attachment differs from its fingerprint";

    pub(crate) fn verify(&self, name: &str, media: &Media) -> Result<File> {
        self.verify_with_limit_until(name, media, MAX_ARCHIVE_BYTES, || false)
    }

    pub(crate) fn verify_with_limit_until(
        &self,
        name: &str,
        media: &Media,
        max_bytes: u64,
        cancelled: impl Fn() -> bool,
    ) -> Result<File> {
        let mut file = self.open_file(OsStr::new(name))?;
        let before = file.metadata()?;
        if before.len() != media.size || before.len() > max_bytes {
            return Err(Self::DIFFERS.into());
        }
        let (hash, size) = hash_media_until(
            &mut (&mut file).take(max_bytes.saturating_add(1)),
            io::sink(),
            cancelled,
        )?;
        let after = file.metadata()?;
        if hash != media.sha256
            || size != media.size
            || before.ctime() != after.ctime()
            || before.ctime_nsec() != after.ctime_nsec()
        {
            return Err(Self::DIFFERS.into());
        }
        file.rewind()?;
        Ok(file)
    }
}

fn directory(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_local_pinned_rejects_swapped_epub_before_copying_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let drop_dir = temp.path().join("drop");
        let library = temp.path().join("library");
        fs::create_dir_all(&drop_dir).unwrap();
        fs::create_dir_all(&library).unwrap();

        let original = drop_dir.join("book.epub");
        fs::write(&original, b"original-epub-bytes").unwrap();
        let pin = LocalPin::from_meta(&fs::metadata(&original).unwrap());

        // Replace the path with a different file (new inode) after the pin was captured.
        let replacement = drop_dir.join("replacement.epub");
        fs::write(&replacement, b"replacement-epub-bytes-longer").unwrap();
        fs::rename(&replacement, &original).unwrap();

        let cancel = AtomicBool::new(false);
        let mut progress_calls = 0usize;
        let err = stage_local_pinned(
            &library,
            &drop_dir,
            &original,
            Some(pin),
            &cancel,
            |_, _| {
                progress_calls += 1;
            },
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("changed since the list was loaded"),
            "{err}"
        );
        assert_eq!(
            progress_calls, 0,
            "no bytes should be copied on pin mismatch"
        );
    }
}
