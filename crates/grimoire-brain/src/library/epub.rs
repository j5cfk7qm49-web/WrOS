//! Stage a regular EPUB and address the library through held directory descriptors.

use std::ffi::{CString, OsStr};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use grimoire_core::epub::{EpubError, EpubReader, LimitKind, Package, limits::MAX_ARCHIVE_BYTES};

use super::{Media, MediaKind, hash_media};
use crate::projection::Result;

const RESERVE: u64 = 512 * 1024 * 1024;
const STAGED: &str = ".wros-epub-staged";

#[derive(Debug)]
pub struct StagedEpub {
    pub(super) media: Media,
    pub package: Package,
    pub(super) file: File,
    _stage: tempfile::NamedTempFile,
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

pub fn stage_local(
    library: &Path,
    source_root: &Path,
    input: &Path,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, u64),
) -> Result<StagedEpub> {
    let library = Directory::open(library)?;
    let source_root = Directory::open(source_root)?;
    let path = input
        .strip_prefix(source_root.original)
        .map_err(|_| "The selected EPUB is outside the import folder")?;
    let parent = source_root.walk(path.parent().ok_or("Choose an EPUB file")?)?;
    let name = path.file_name().ok_or("Choose an EPUB file")?;
    let display = name.to_str().ok_or("Choose a file with a readable name")?;
    if path.extension().and_then(OsStr::to_str).is_some_and(|e| e.eq_ignore_ascii_case("acsm")) {
        return Err("This is a DRM download ticket. WrOS needs the actual DRM-free EPUB.".into());
    }
    let mut source = parent.open_file(name)?;
    let before = source.metadata()?;
    let limit = before.len();
    if limit > MAX_ARCHIVE_BYTES {
        return Err(EpubError::LimitExceeded(LimitKind::ArchiveBytes).into());
    }
    ensure_space(&library.file, limit)?;

    let mut stage = tempfile::Builder::new().prefix(STAGED).tempfile_in(library.fd_path())?;
    let mut copied = 0;
    let mut input = (&mut source).take(MAX_ARCHIVE_BYTES + 1);
    let mut write = |data: &[u8]| {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("EPUB import cancelled"));
        }
        copied += data.len() as u64;
        if copied > MAX_ARCHIVE_BYTES {
            return Err(io::Error::other(EpubError::LimitExceeded(LimitKind::ArchiveBytes)));
        }
        ensure_space(stage.as_file(), data.len() as u64)?;
        stage.write_all(data)?;
        progress(copied, limit);
        Ok(())
    };
    let (sha256, size) = hash_media(&mut input, WriteChunk(&mut write))?;
    let after = source.metadata()?;
    if before.len() != size
        || before.modified()? != after.modified()?
        || before.ctime() != after.ctime()
        || before.ctime_nsec() != after.ctime_nsec()
    {
        return Err("The EPUB changed while it was being copied".into());
    }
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
    let mut reader = EpubReader::open(stage.as_file())?;
    let package = reader.package().clone();
    let mut found = false;
    let mut chapter_error = None;
    for (index, _) in package.spine.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("EPUB import cancelled".into());
        }
        match reader.read_spine_item(index) {
            Ok(_) => {
                found = true;
                break;
            }
            Err(err @ EpubError::LimitExceeded(LimitKind::BookScanBytes)) => return Err(err.into()),
            Err(err) => chapter_error = Some(err),
        }
    }
    if !found {
        return Err(chapter_error.unwrap_or_else(|| EpubError::Damaged("EPUB has no readable spine".into())).into());
    }
    stage.as_file().set_permissions(fs::Permissions::from_mode(0o444))?;
    stage.as_file().sync_all()?;
    Ok(StagedEpub { media, package, file: stage.reopen()?, _stage: stage })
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

fn ensure_space(file: &File, additional: u64) -> io::Result<()> {
    let mut info = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // The descriptor is live and statvfs initializes the output on success.
    if unsafe { libc::fstatvfs(file.as_raw_fd(), info.as_mut_ptr()) } == -1 {
        return Err(io::Error::last_os_error());
    }
    let info = unsafe { info.assume_init() };
    if u128::from(info.f_bavail) * u128::from(info.f_frsize) < u128::from(RESERVE + additional) {
        return Err(io::Error::other("Keep at least 512 MiB free in Commonplace to add an EPUB"));
    }
    Ok(())
}

pub(super) struct Directory<'a> {
    pub(super) file: File,
    original: &'a Path,
}

impl<'a> Directory<'a> {
    pub(super) fn open(path: &'a Path) -> io::Result<Self> {
        if !path.is_absolute() {
            return Err(io::Error::other("Choose an absolute folder"));
        }
        let root = Self { file: directory(Path::new("/"))?, original: path };
        let relative = path.strip_prefix("/").map_err(io::Error::other)?;
        root.walk(relative)
    }

    fn walk(&self, path: &Path) -> io::Result<Self> {
        let mut at = Self { file: self.file.try_clone()?, original: self.original };
        for component in path.components() {
            let Component::Normal(name) = component else {
                return Err(io::Error::other("Unsafe EPUB folder path"));
            };
            at = at.child(name, false)?;
        }
        Ok(at)
    }

    pub(super) fn fd_path(&self) -> PathBuf {
        Path::new("/proc/self/fd").join(self.file.as_raw_fd().to_string())
    }

    pub(super) fn child(&self, name: &OsStr, create: bool) -> io::Result<Self> {
        let path = self.fd_path().join(name);
        if create {
            match fs::create_dir(&path) {
                Ok(()) => self.file.sync_all()?,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Ok(Self { file: directory(&path)?, original: self.original })
    }

    pub(super) fn open_file(&self, name: &OsStr) -> io::Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.fd_path().join(name))?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("Choose a regular file"));
        }
        Ok(file)
    }

    pub(super) fn link(&self, file: &File, name: &str) -> io::Result<()> {
        let source = CString::new(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
        let target = CString::new(name.as_bytes())?;
        // Link the already verified, live inode into the held directory.
        if unsafe { libc::linkat(libc::AT_FDCWD, source.as_ptr(), self.file.as_raw_fd(), target.as_ptr(), libc::AT_SYMLINK_FOLLOW) } == -1 {
            return Err(io::Error::last_os_error());
        }
        self.file.sync_all()
    }

    pub(super) fn rename(&self, before: &str, target: &Self, after: &str) -> io::Result<()> {
        let before = CString::new(before.as_bytes())?;
        let after = CString::new(after.as_bytes())?;
        // No external entry can be replaced by this same-filesystem rename.
        if unsafe { libc::renameat2(self.file.as_raw_fd(), before.as_ptr(), target.file.as_raw_fd(), after.as_ptr(), libc::RENAME_NOREPLACE) } == -1 {
            return Err(io::Error::last_os_error());
        }
        target.file.sync_all()?;
        self.file.sync_all()
    }

    pub(super) fn verify(&self, name: &str, media: &Media) -> Result<File> {
        let mut file = self.open_file(OsStr::new(name))?;
        let before = file.metadata()?;
        if before.len() != media.size || before.len() > MAX_ARCHIVE_BYTES {
            return Err("The stored EPUB differs from its fingerprint".into());
        }
        let (hash, size) = hash_media(&mut (&mut file).take(MAX_ARCHIVE_BYTES + 1), io::sink())?;
        let after = file.metadata()?;
        if hash != media.sha256 || size != media.size
            || before.ctime() != after.ctime() || before.ctime_nsec() != after.ctime_nsec()
        {
            return Err("The stored EPUB differs from its fingerprint".into());
        }
        file.rewind()?;
        Ok(file)
    }
}

fn directory(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(path)
}
