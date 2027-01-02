//! Writing a file so that nothing — a crash, a sync client, another program —
//! ever sees half of it.
//!
//! The new bytes go into a hidden sibling first, are flushed to disk, and are
//! then renamed over the file in one step: whoever looks sees the old version
//! or the new one, never a torn mix. The sibling is named
//! `.~lock.<name>.<pid>.<n>.tmp`, a shape pCloud, Dropbox, Box, OneDrive and
//! iCloud all decline to upload (pCloud skips `.~lock.*`, Dropbox `.~*`, Box
//! dot-files and `.tmp`, OneDrive and iCloud `.tmp`), so the book's sync never
//! carries a half-saved scene to another device. Google Drive has no ignore
//! list; the rename is quick enough that it rarely sees one.
//!
//! A scene's save goes one step further: the two files trade places, so the
//! version that was there gets one more look before it's let go (see
//! [`crate::sync::save_guarded`]). Many USB sticks and network drives can't
//! trade. There the old file moves aside and is checked before the new file
//! takes its place.
//!
//! On Windows, replacing a file fails while another program has it open — a
//! sync client uploading it, the indexer, antivirus. That clears in moments,
//! so the rename is retried with a short backoff. If it still can't happen,
//! the temporary copy is removed and the error returned; the caller keeps the
//! words (in memory, and in recovery) and tries again later.
//!
//! A file is written where it stands in one case only: it's another account's
//! (a scene in a folder two people share), and a new file in its place would
//! shut them out of it. The hidden copy then stays until the last byte is
//! down, so even a power cut in the middle leaves the new words whole. On
//! Linux that isn't done for a scene saved from the page: what the save
//! replaces couldn't be kept, so it's refused ([`crate::sync::save_guarded`]).
//!
//! A new file is also written under its own name, on the few drives that have
//! neither a rename that stops at a taken name nor a second name for a file:
//! there a rename could replace what another program just saved.

#[cfg(test)]
use crate::atomic::drive::fs;
use anyhow::{Context, Result, anyhow};
#[cfg(not(test))]
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

/// Waits between tries at the rename, in milliseconds: about a second and a
/// half in all, long enough for a sync client's upload of a scene to finish.
const BACKOFF_MS: [u64; 6] = [25, 50, 100, 200, 400, 800];

/// How much of a file's own name its hidden sibling carries, in bytes. With
/// the rest of its shape that's 143 at the most, the least any disk takes (an
/// encrypted home on Linux). The scene's own name may use up all it can.
const NAME_KEPT: usize = 100;

/// The hidden sibling a write goes through: `.~lock.<name>.<pid>.<n>.tmp`. One
/// that steps aside itself stays the sibling of the same file.
pub fn temp_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".into());
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if let Some(rest) = name
        .strip_prefix(".~lock.")
        .and_then(|n| n.strip_suffix(".tmp"))
        && let Some((rest, count)) = rest.rsplit_once('.')
        && let Some((of, was)) = rest.rsplit_once('.')
        && let (count, tag) = count.split_at(count.find('~').unwrap_or(count.len()))
        && number(count)
        && number(was)
    {
        return path.with_file_name(format!(".~lock.{of}.{pid}.{n}{tag}.tmp"));
    }
    // In old names the cut could fall three bytes short, inside a letter.
    // Use a tag for that whole range and keep even the longest name at 143 bytes.
    if name.len() >= NAME_KEPT - 3 {
        let start = crate::names::cut(&name, NAME_KEPT - 18);
        let kind = if name.ends_with(".md") { 's' } else { 'f' };
        let hash = stage_name_hash(&name);
        path.with_file_name(format!(".~lock.{start}.{pid}.{n}~{kind}{hash:016x}.tmp"))
    } else {
        path.with_file_name(format!(".~lock.{name}.{pid}.{n}.tmp"))
    }
}

fn stage_name_hash(name: &str) -> u64 {
    crate::sync::Fingerprint::of_bytes(name.as_bytes()).hash
}

/// Is this one of Grimoire's temporary siblings (from this or an earlier
/// version)? Never shown in the tree, never taken for a scene.
pub fn is_temp(path: &Path) -> bool {
    is_staged_file(path) || is_pending_pour(path) || is_displacement(path)
}

fn is_staged_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    (name.starts_with(".~lock.") && name.ends_with(".tmp"))
        || (name.starts_with('.') && name.ends_with(".saving"))
}

/// The interrupted save's original scene, if identified, and the saving process.
/// An old shortened name is not proof of identity, even when one match survives.
pub(crate) fn staged_scene(path: &Path) -> Option<(Option<PathBuf>, u32)> {
    let name = path.file_name()?.to_str()?;
    let rest = name.strip_prefix(".~lock.")?.strip_suffix(".tmp")?;
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if let Some((before, hash)) = rest.rsplit_once("~s")
        && hash.len() == 16
        && let Ok(hash) = u64::from_str_radix(hash, 16)
    {
        let (before, count) = before.rsplit_once('.')?;
        let (start, pid) = before.rsplit_once('.')?;
        if !number(count) || !number(pid) {
            return None;
        }
        let mut scene = None;
        if let Ok(entries) = fs::read_dir(path.parent()?) {
            for entry in entries {
                let Ok(entry) = entry else {
                    scene = None;
                    break;
                };
                let name = entry.file_name();
                if name.to_str().is_some_and(|n| {
                    n.starts_with(start) && n.ends_with(".md") && stage_name_hash(n) == hash
                }) && scene.replace(entry.path()).is_some()
                {
                    scene = None;
                    break;
                }
            }
        }
        return Some((scene, pid.parse().ok()?));
    }
    // Up to three bytes short, where a letter didn't fit whole.
    let cut = NAME_KEPT - 3..=NAME_KEPT;
    if let Some(at) = rest.rfind(".md.") {
        let (scene, tail) = (&rest[..at + 3], &rest[at + 4..]);
        // The process, and a count after it. A name with more numbers, or as long as a cut one,
        // needs a closer look.
        let whole = match tail.split('.').count() {
            1 => true,
            2 => !cut.contains(&scene.len()),
            _ => false,
        };
        if whole && tail.split('.').all(number) {
            let pid = tail.split('.').next()?.parse().ok()?;
            return (scene != ".md").then(|| (Some(path.with_file_name(scene)), pid));
        }
    }
    let (rest, count) = rest.rsplit_once('.')?;
    let (start, pid) = rest.rsplit_once('.')?;
    if !number(count) || !number(pid) || !cut.contains(&start.len()) {
        return None;
    }
    Some((None, pid.parse().ok()?))
}

/// The file itself when `path` is a link to it. A writer who keeps a scene
/// somewhere else and links it into the book means that file; a rename onto
/// the link would leave them with two.
pub(crate) fn real(path: &Path) -> PathBuf {
    let linked = |p: &Path| {
        p.symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink())
    };
    if !linked(path) {
        return path.to_path_buf();
    }
    if let Ok(file) = fs::canonicalize(path) {
        return file;
    }
    // The link is there and its file isn't yet. Forty steps is where a system
    // gives up on links that go round in a circle.
    let mut at = path.to_path_buf();
    for _ in 0..40 {
        if !linked(&at) {
            break;
        }
        let Ok(to) = fs::read_link(&at) else { break };
        at = at.parent().unwrap_or(Path::new("")).join(to);
    }
    at
}

/// Open an ordinary file to read, and to write in as well when `write` is set. Another program can
/// put something else at the same path, and a pipe would wait for ever for someone to write to it.
pub(crate) fn open_ordinary(path: &Path, write: bool) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true).write(write);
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

/// What an ordinary file says ([`open_ordinary`]).
pub(crate) fn read_ordinary(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open_ordinary(path, false)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Who may read a file Grimoire makes.
#[derive(Clone, Copy)]
enum Rights<'a> {
    /// The same people as the file it takes the place of. A file that's new
    /// is as open as any other program would make it in that folder.
    Same,
    /// Nobody who can't read this one: it's a copy of its words.
    Copy(&'a Path),
    /// This account alone: there's a password in it.
    Private,
}

/// Replace `path` with `bytes`, all at once. See the module notes.
pub fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    write_with(path, bytes, &replace, &pause)
}

/// [`write`] for text.
pub fn write_text(path: &Path, text: &str) -> Result<()> {
    write(path, text.as_bytes())
}

/// [`write`] for callers that speak `io::Result` (settings files).
pub fn write_io(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write(path, bytes).map_err(|e| io::Error::other(format!("{e:#}")))
}

/// [`write`] for a second copy of a scene's words: whoever can't read the
/// scene `like` can't read its copy.
pub(crate) fn write_copy(path: &Path, bytes: &[u8], like: &Path) -> Result<()> {
    write_as(path, bytes, Rights::Copy(like), &replace, &pause)
}

/// [`write`] for a file with a password or a token in it: only this account
/// can read it, from its first byte on.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    write_as(path, bytes, Rights::Private, &replace, &pause)
}

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// [`write`] with the rename and the wait passed in, so tests can make the
/// rename fail the way Windows does without a second process holding the file.
pub(crate) fn write_with(
    path: &Path,
    bytes: &[u8],
    rename: &dyn Fn(&Path, &Path) -> io::Result<()>,
    wait: &dyn Fn(u64),
) -> Result<()> {
    write_as(path, bytes, Rights::Same, rename, wait)
}

fn write_as(
    path: &Path,
    bytes: &[u8],
    rights: Rights,
    rename: &dyn Fn(&Path, &Path) -> io::Result<()>,
    wait: &dyn Fn(u64),
) -> Result<()> {
    let path = &real(path);
    let (tmp, alike) = stage_as(path, bytes, rights)?;
    #[cfg(test)]
    if let Some(change) = crate::sync::BEFORE_PUBLISH.take() {
        change(path);
    }
    if !alike {
        return write_inside(path, bytes, &tmp, &|_| true).map(drop);
    }
    let mut last = None;
    for pause in std::iter::once(0).chain(BACKOFF_MS) {
        if pause > 0 {
            wait(pause);
        }
        match rename(&tmp, path) {
            Ok(()) => {
                sync_parent(path);
                return Ok(());
            }
            // The folder itself went away: waiting won't bring it back.
            Err(e) if e.kind() == io::ErrorKind::NotFound && !tmp.exists() => {
                last = Some(e);
                break;
            }
            Err(e) => last = Some(e),
        }
    }
    let e = last.unwrap_or_else(|| io::Error::other("the file couldn't be replaced"));
    if refused(&e) && path.exists() {
        return write_inside(path, bytes, &tmp, &|_| true).map(drop);
    }
    let _ = fs::remove_file(&tmp);
    Err(e).with_context(|| format!("replacing {}", path.display()))
}

/// Windows won't put a new file in the old one's place because it can't give
/// it the same rights (a shared folder that lets people change files, but not
/// who may use them).
fn refused(e: &io::Error) -> bool {
    cfg!(windows) && e.raw_os_error() == Some(5)
}

/// Write the bytes of a new file to a hidden sibling and close it, ready for
/// [`publish_new`].
pub(crate) fn stage(path: &Path, bytes: &[u8]) -> Result<PathBuf> {
    stage_as(path, bytes, Rights::Same).map(|(tmp, _)| tmp)
}

pub(crate) fn stage_private(path: &Path, bytes: &[u8]) -> Result<PathBuf> {
    stage_as(path, bytes, Rights::Private).map(|(tmp, _)| tmp)
}

/// [`stage`] for a second copy of a scene's words: whoever can't read the
/// scene `like` can't read its copy.
pub(crate) fn stage_like(path: &Path, bytes: &[u8], like: &Path) -> Result<PathBuf> {
    stage_as(path, bytes, Rights::Copy(like)).map(|(tmp, _)| tmp)
}

/// [`stage`] for a file that takes the place of the one at `path`. The bool says whether it may:
/// false when this account can't open it to the same people ([`write_inside`] is for those).
#[cfg(target_os = "linux")]
pub(crate) fn stage_over(path: &Path, bytes: &[u8]) -> Result<(PathBuf, bool)> {
    stage_as(path, bytes, Rights::Same)
}

/// Write `bytes` to a hidden sibling of `path`, with its rights settled before
/// the first word is in it. The bool says whether it may take the place of
/// what's at `path`: it's open to the same people.
fn stage_as(path: &Path, bytes: &[u8], rights: Rights) -> Result<(PathBuf, bool)> {
    let there = match rights {
        Rights::Same => path.exists(),
        Rights::Copy(like) => like.exists(),
        Rights::Private => false,
    };
    #[cfg(test)]
    drive::STAGING
        .take()
        .into_iter()
        .for_each(|other| other(path));
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let new = matches!(rights, Rights::Same) && !there;
        options.mode(if new { 0o666 } else { 0o600 });
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    loop {
        let tmp = temp_path(path);
        #[cfg(all(test, unix))]
        if let Some(other) = drive::TRAP.take() {
            std::os::unix::fs::symlink(other, &tmp)?;
        }
        let mut file = match options.open(&tmp) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).context("creating the temporary file"),
        };
        let written = (|| -> io::Result<bool> {
            let alike = give_rights(&file, &tmp, path, rights, there);
            #[cfg(test)]
            if drive::cant().room {
                return Err(io::ErrorKind::StorageFull.into());
            }
            file.write_all(bytes)?;
            flush(&file)?;
            Ok(alike)
        })();
        drop(file);
        return match written {
            Ok(alike) => Ok((tmp, alike)),
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                Err(e).with_context(|| format!("writing {}", path.display()))
            }
        };
    }
}

/// Open a staged file to the people `rights` names, `there` being whether the
/// file it's measured by exists. False when this account can't make it the
/// same as the file it's meant to replace.
#[cfg(unix)]
fn give_rights(file: &fs::File, _tmp: &Path, path: &Path, rights: Rights, there: bool) -> bool {
    match rights {
        Rights::Same if there => {
            open_ordinary(path, false).is_ok_and(|old| preserve_access(&old, file).is_ok())
        }
        Rights::Copy(like) if there => {
            // When this fails the copy stays closed to everyone else.
            let _ = open_ordinary(like, false).and_then(|old| no_wider(&old, file));
            true
        }
        _ => true,
    }
}

#[cfg(windows)]
fn give_rights(_file: &fs::File, tmp: &Path, _path: &Path, rights: Rights, there: bool) -> bool {
    #[cfg(test)]
    if there && matches!(rights, Rights::Same) && drive::cant().own {
        return false;
    }
    // A scene keeps its own rights when it's replaced, so its staged words
    // can stay closed until then. A new file takes its folder's.
    let private = match rights {
        Rights::Same => there,
        Rights::Copy(like) => !there || has_own_rights(like),
        Rights::Private => true,
    };
    if private {
        // A drive without access lists has nobody to shut out.
        let _ = private_staging_acl(tmp);
    }
    true
}

#[cfg(not(any(unix, windows)))]
fn give_rights(_: &fs::File, _: &Path, _: &Path, _: Rights, _: bool) -> bool {
    true
}

/// Make the staged file open to exactly the people the old one is open to.
#[cfg(unix)]
fn preserve_access(source: &fs::File, staged: &fs::File) -> io::Result<()> {
    use std::os::{fd::AsRawFd, unix::fs::MetadataExt};
    #[cfg(test)]
    if drive::cant().own {
        return Err(io::Error::from_raw_os_error(libc::EPERM));
    }
    let old = source.metadata()?;
    let new = staged.metadata()?;
    if (old.uid(), old.gid()) != (new.uid(), new.gid()) {
        // A different owning group could give the same mode a different meaning.
        if unsafe { libc::fchown(staged.as_raw_fd(), old.uid(), old.gid()) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    copy_access_list(source, staged)?;
    // A drive that makes up one mode for every file won't be told another.
    if staged.metadata()?.mode() == old.mode() {
        return Ok(());
    }
    staged.set_permissions(old.permissions())
}

/// Open a copy to the people who can read the original, and to nobody else.
#[cfg(unix)]
fn no_wider(source: &fs::File, copy: &fs::File) -> io::Result<()> {
    use std::os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, PermissionsExt},
    };
    let old = source.metadata()?;
    #[cfg(test)]
    let refused_group = drive::cant().own;
    #[cfg(not(test))]
    let refused_group = false;
    let same_group = !refused_group
        && (old.gid() == copy.metadata()?.gid()
            || unsafe { libc::fchown(copy.as_raw_fd(), libc::uid_t::MAX, old.gid()) } == 0);
    if !same_group {
        #[cfg(test)]
        if refused_group {
            return Err(io::Error::from_raw_os_error(libc::EPERM));
        }
        return Err(io::Error::last_os_error());
    }
    copy_access_list(source, copy)?;
    // This writer has just read it, and the copy is theirs.
    copy.set_permissions(fs::Permissions::from_mode(old.mode() & 0o666 | 0o400))
}

#[cfg(unix)]
fn copy_access_list(source: &fs::File, staged: &fs::File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let (source, staged) = (source.as_raw_fd(), staged.as_raw_fd());
    #[cfg(any(target_os = "linux", target_os = "android"))]
    copy_access_acl(source, staged)?;
    #[cfg(target_vendor = "apple")]
    if unsafe { libc::fcopyfile(source, staged, std::ptr::null_mut(), libc::COPYFILE_ACL) } != 0 {
        let e = io::Error::last_os_error();
        // A drive without access lists has none to copy.
        if !matches!(e.raw_os_error(), Some(libc::ENOTSUP | libc::EOPNOTSUPP)) {
            return Err(e);
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
    let _ = (source, staged);
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn copy_access_acl(source: libc::c_int, staged: libc::c_int) -> io::Result<()> {
    let name = c"system.posix_acl_access".as_ptr();
    // Use the open file descriptors so a rename cannot change which ACL is copied.
    let len = unsafe { libc::fgetxattr(source, name, std::ptr::null_mut(), 0) };
    if len < 0 {
        let e = io::Error::last_os_error();
        if !matches!(e.raw_os_error(), Some(libc::ENODATA | libc::EOPNOTSUPP)) {
            return Err(e);
        }
        // The directory may have supplied a default ACL even when the old file had none.
        let gone = if unsafe { libc::fremovexattr(staged, name) } < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        };
        #[cfg(test)]
        let gone = if drive::cant().lists {
            Err(io::Error::from_raw_os_error(libc::EOPNOTSUPP))
        } else {
            gone
        };
        // None there, or (sshfs) a drive that has none to take off and says so
        // only now. Either way the file has no list.
        return match gone {
            Err(e)
                if !matches!(
                    e.raw_os_error(),
                    Some(libc::ENODATA | libc::EOPNOTSUPP | libc::ENOSYS)
                ) =>
            {
                Err(e)
            }
            _ => Ok(()),
        };
    }
    let mut acl = vec![0u8; len as usize];
    let n = unsafe { libc::fgetxattr(source, name, acl.as_mut_ptr().cast(), acl.len()) };
    if n < 0 || unsafe { libc::fsetxattr(staged, name, acl.as_ptr().cast(), n as usize, 0) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Does this file keep rights of its own, instead of taking its folder's? When
/// Windows won't say, yes: closed is the safe answer.
#[cfg(windows)]
fn has_own_rights(path: &Path) -> bool {
    use windows_sys::Win32::Security::{
        DACL_SECURITY_INFORMATION, GetFileSecurityW, GetSecurityDescriptorControl,
        SE_DACL_PROTECTED,
    };
    let Ok(path) = wide(path) else { return true };
    let mut need = 0u32;
    unsafe {
        GetFileSecurityW(
            path.as_ptr(),
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            0,
            &mut need,
        );
    }
    // A u64 at a time, so that Windows finds its structure aligned.
    let mut about = vec![0u64; (need as usize).div_ceil(8).max(1)];
    let (mut control, mut revision) = (0u16, 0u32);
    let told = unsafe {
        GetFileSecurityW(
            path.as_ptr(),
            DACL_SECURITY_INFORMATION,
            about.as_mut_ptr().cast(),
            (about.len() * 8) as u32,
            &mut need,
        ) != 0
            && GetSecurityDescriptorControl(about.as_mut_ptr().cast(), &mut control, &mut revision)
                != 0
    };
    !told || control & SE_DACL_PROTECTED != 0
}

#[cfg(windows)]
fn private_staging_acl(path: &Path) -> io::Result<()> {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{
            Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW,
            DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, SetFileSecurityW,
        },
    };
    let path = wide(path)?;
    // An owner-only DACL protects the staging file. ReplaceFileW keeps the
    // existing destination's ACL when publishing the final scene.
    let sddl: Vec<u16> = "D:P(A;;FA;;;OW)".encode_utf16().chain(Some(0)).collect();
    let mut acl = std::ptr::null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut acl,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let ok = unsafe {
        SetFileSecurityW(
            path.as_ptr(),
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            acl,
        )
    };
    let result = if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    };
    unsafe {
        LocalFree(acl);
    }
    result
}

/// Put the words into the file that's there. Only for a file this account may
/// write in but can't replace with one that's open to the same people. `same`
/// looks at what's in it first; false means it said no, and nothing changed.
/// `tmp` holds all the new words until they're down.
pub(crate) fn write_inside(
    path: &Path,
    bytes: &[u8],
    tmp: &Path,
    same: &dyn Fn(&[u8]) -> bool,
) -> Result<bool> {
    let mut old = Vec::new();
    let opened = open_ordinary(path, true).and_then(|mut file| {
        file.read_to_end(&mut old)?;
        Ok(file)
    });
    let mut file = match opened {
        Ok(file) => file,
        Err(e) => {
            let _ = fs::remove_file(tmp);
            if e.kind() == io::ErrorKind::PermissionDenied {
                return Err(anyhow!(
                    "it belongs to another account, and only they can change it"
                ));
            }
            return Err(e).with_context(|| format!("opening {}", path.display()));
        }
    };
    if !same(&old) {
        let _ = fs::remove_file(tmp);
        return Ok(false);
    }
    let mut put = |bytes: &[u8]| -> io::Result<()> {
        file.seek(SeekFrom::Start(0))?;
        file.write_all(bytes)?;
        file.set_len(bytes.len() as u64)?;
        flush(&file)
    };
    // If power goes during the in-place write the complete staged
    // sibling must already be reachable by name.
    if let Some(parent) = tmp.parent()
        && let Err(e) = crate::recovery::make_sure(parent, parent)
    {
        let _ = fs::remove_file(tmp);
        return Err(e.into());
    }
    let done = put(bytes);
    // When it stopped half-way, the old words go back. If they won't, the
    // hidden copy stays: it has every new word.
    let restored = done.is_err() && put(&old).is_ok();
    #[cfg(unix)]
    if !same_entry(&file, path) {
        anyhow::bail!(
            "The file changed during the save. The new words are in {}.",
            tmp.display()
        );
    }
    if done.is_ok() || restored {
        let _ = fs::remove_file(tmp);
    }
    done.map(|()| true)
        .with_context(|| format!("writing {}", path.display()))
}

#[cfg(unix)]
fn same_entry(file: &fs::File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    matches!(
        (file.metadata(), path.symlink_metadata()),
        (Ok(open), Ok(named)) if (open.dev(), open.ino()) == (named.dev(), named.ino())
    )
}

/// Get the bytes onto the disk itself, not only into the system's memory. A
/// drive that doesn't know the order (some network drives do not) has done
/// what it can, and that alone doesn't make a save fail.
pub fn flush(file: &fs::File) -> io::Result<()> {
    let done = file.sync_all();
    #[cfg(test)]
    let done = if drive::cant().flush {
        Err(drive::no())
    } else if drive::FLUSH_FAILS.get() {
        Err(io::Error::other("the disk said no"))
    } else {
        done
    };
    // On a Mac that asks for more than every drive can give. This is the most
    // the others have.
    #[cfg(target_vendor = "apple")]
    let done = done.or_else(|_| {
        use std::os::fd::AsRawFd;
        if unsafe { libc::fsync(file.as_raw_fd()) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    });
    match done {
        Err(e) if cannot(&e) => Ok(()),
        done => done,
    }
}

/// The drive doesn't know this kind of order at all, as opposed to having
/// tried it and failed.
pub(crate) fn cannot(e: &io::Error) -> bool {
    #[cfg(unix)]
    let codes = [libc::EINVAL, libc::ENOSYS, libc::EOPNOTSUPP, libc::ENOTSUP];
    // Invalid function, not supported, invalid parameter, not implemented.
    #[cfg(windows)]
    let codes = [1, 50, 87, 120];
    #[cfg(not(any(unix, windows)))]
    let codes: [i32; 0] = [];
    e.kind() == io::ErrorKind::Unsupported || e.raw_os_error().is_some_and(|c| codes.contains(&c))
}

/// When this came to be here under this name, or the latest it can have been:
/// its words may be far older. For telling what's under way from what's left
/// over.
pub(crate) fn here_since(path: &Path) -> Option<SystemTime> {
    let meta = path.symlink_metadata().ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let secs = Duration::from_secs(meta.ctime().try_into().ok()?);
        SystemTime::UNIX_EPOCH.checked_add(secs)
    }
    // A folder's own time is the last coming or going in it.
    #[cfg(not(unix))]
    {
        let folder = path.parent()?.metadata().ok()?.modified().ok()?;
        Some(meta.modified().ok()?.max(folder))
    }
}

/// Give a file a second name.
fn link(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(test)]
    if drive::cant().link {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    fs::hard_link(from, to)
}

#[cfg(not(windows))]
fn replace(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

#[cfg(windows)]
fn replace(from: &Path, to: &Path) -> io::Result<()> {
    if !to.exists() {
        return publish_new(from, to);
    }
    let keep = temp_path(to);
    match windows_swap(from, to, &keep) {
        Ok(()) => {
            let _ = fs::remove_file(keep);
            Ok(())
        }
        Err(e) if cannot(&e) => fs::rename(from, to),
        Err(e) => Err(e),
    }
}

/// A path the way Windows' own calls take it. Past 260 characters they want
/// the long form, which Rust's file functions use without being asked.
#[cfg(windows)]
fn wide(path: &Path) -> io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    let units = |p: &Path| p.as_os_str().encode_wide().collect::<Vec<u16>>();
    let of = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let mut name = units(path);
    if name.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let full = units(&std::path::absolute(path)?);
    if full.len() >= 240 && !full.starts_with(&of(r"\\?\")) {
        name = match full.strip_prefix(&of(r"\\")[..]) {
            Some(share) => [&of(r"\\?\UNC\"), share].concat(),
            None => [of(r"\\?\"), full].concat(),
        };
    }
    name.push(0);
    Ok(name)
}

/// Put `from` in the place of `to`, and leave the version that was there under
/// the name `keep`. If Windows stops half-way, with the old name empty, that's
/// put right before this returns.
#[cfg(windows)]
fn windows_swap(from: &Path, to: &Path, keep: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;
    #[cfg(test)]
    if drive::cant().swap {
        return Err(drive::no());
    }
    let (a, b, c) = (wide(from)?, wide(to)?, wide(keep)?);
    // Each wide string is terminated and lives through the call.
    let ok = unsafe {
        ReplaceFileW(
            b.as_ptr(),
            a.as_ptr(),
            c.as_ptr(),
            0,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if ok != 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    for ms in [0, 25, 100, 400] {
        if to.exists() || !keep.exists() {
            break;
        }
        pause(ms);
        if fs::rename(from, to).is_ok() {
            return Ok(());
        }
        if fs::rename(keep, to).is_ok() {
            break;
        }
    }
    Err(e)
}

/// Give `from` the name `to` only if that name is free: never over another
/// file, whatever the drive. For files and folders.
pub fn publish_new(from: &Path, to: &Path) -> io::Result<()> {
    match claim(from, to) {
        Err(e) if cannot(&e) => claim_by_hand(from, to),
        done => done,
    }
}

/// [`publish_new`] for a chapter or a part as well, on a drive that can't check
/// and rename in one step. There a look comes right before the rename. What
/// takes the name in between stays: no folder is renamed onto a file, or onto
/// a folder with something in it. Only an empty folder would go.
pub(crate) fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    match claim(from, to) {
        Err(e) if cannot(&e) => {
            if !from.symlink_metadata()?.is_dir() {
                return claim_by_hand(from, to);
            }
            match to.symlink_metadata() {
                Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            #[cfg(test)]
            drive::claimed(to);
            rename_checked(from, to).map_err(|e| match to.symlink_metadata() {
                Ok(_) => io::ErrorKind::AlreadyExists.into(),
                Err(_) => e,
            })
        }
        done => done,
    }
}

/// Make a new file, which has its name only once all its bytes are there.
/// Never over another one.
pub(crate) fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = stage(path, bytes)?;
    if let Err(e) = publish_new(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("making {}", path.display()));
    }
    sync_parent(path);
    Ok(())
}

/// Publish a staged file only when it can appear with all its bytes at once.
/// If there is no safe operation available, the staged file stays in place.
pub(crate) fn publish_complete(from: &Path, to: &Path) -> io::Result<()> {
    match claim(from, to) {
        Err(e) if cannot(&e) => {
            link(from, to)?;
            finish_link(from, to)
        }
        done => done,
    }
}

/// [`publish_new`] in one step, on a drive that can.
fn claim(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    {
        rename_flagged(from, to, false)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::MoveFileW;
        #[cfg(test)]
        if drive::cant().claim {
            return Err(drive::no());
        }
        let (from, to) = (wide(from)?, wide(to)?);
        if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_vendor = "apple",
        windows
    )))]
    {
        let _ = (from, to);
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// [`publish_new`] on a drive that can't check and rename in one step.
/// Give up the public source name first, so cleanup can't remove a save
/// that takes that name later.
fn claim_by_hand(from: &Path, to: &Path) -> io::Result<()> {
    if from.symlink_metadata()?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "This drive cannot move a folder safely.",
        ));
    }
    // What had a name gets it back if this stops, and isn't taken for an
    // interrupted save. That one never had a name.
    let waiting = temp_path(from);
    let record = if is_staged_file(from) {
        None
    } else {
        record_displacement_to(from, &waiting, Some(to))?
    };
    if let Err(error) = displace_to(from, &waiting) {
        if !move_stopped(&error) {
            finish_displacement(record);
        }
        return Err(error);
    }
    let done = publish_waiting(&waiting, to);
    if done.is_err() {
        give_back(&waiting, from)
            .map_err(|e| io::Error::other(MoveStopped { waiting, error: e }))?;
    }
    finish_displacement(record);
    done
}

#[derive(Debug)]
struct MoveStopped {
    waiting: PathBuf,
    error: io::Error,
}

impl std::fmt::Display for MoveStopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Check {} for the original. {}",
            self.waiting.display(),
            self.error
        )
    }
}

impl std::error::Error for MoveStopped {}

pub(crate) fn move_stopped(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|error| error.is::<MoveStopped>())
}

/// A server may complete a rename and lose its reply. Only count it as
/// done if the original entry is now at the destination and gone from here.
fn rename_checked(from: &Path, to: &Path) -> io::Result<()> {
    let before = crate::recovery::which(from);
    fs::rename(from, to).or_else(|error| {
        if before.is_some()
            && from
                .symlink_metadata()
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
            && crate::recovery::which(to) == before
        {
            Ok(())
        } else {
            Err(error)
        }
    })
}

/// An unconfirmed rename may have displaced the only copy. Retire only
/// our empty reservation. Keep the receipt if we cannot account for it.
pub(crate) fn rename_reserved(from: &Path, to: &Path, reservation: fs::File) -> io::Result<()> {
    #[cfg(unix)]
    let held =
        |file: &fs::File| same_entry(file, to) && file.metadata().is_ok_and(|m| m.len() == 0);
    // Another program can save under that name first.
    #[cfg(unix)]
    if !held(&reservation) {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    rename_checked(from, to).map_err(|error| {
        #[cfg(unix)]
        if held(&reservation) {
            let _ = fs::remove_file(to);
            return error;
        }
        drop(reservation);
        io::Error::other(MoveStopped {
            waiting: to.to_owned(),
            error,
        })
    })
}

/// Move the exact file at this name into a reserved sibling.
fn displace_to(path: &Path, keep: &Path) -> io::Result<()> {
    let reservation = fs::File::create_new(keep)?;
    rename_reserved(path, keep, reservation)?;
    sync_parent(keep);
    Ok(())
}

/// Give what stepped aside its name back, if that's still free. Where no copy
/// of it can be made, such as a file of another account, the file itself goes.
/// It never steps aside again on the way: the receipt knows only this name.
fn give_back(waiting: &Path, name: &Path) -> io::Result<()> {
    claim(waiting, name)
        .or_else(|_| publish_waiting(waiting, name))
        .or_else(|e| displace_to(waiting, name).map_err(|_| e))
}

/// Publish from a private name. On error the source stays there.
fn publish_waiting(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(unix)]
    if from.symlink_metadata()?.is_symlink() {
        let target = fs::read_link(from)?;
        std::os::unix::fs::symlink(&target, to)?;
        #[cfg(test)]
        drive::claimed(to);
        if fs::read_link(to).ok().as_ref() != Some(&target) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        sync_parent(to);
        return fs::remove_file(from);
    }
    match link(from, to) {
        Ok(()) => return finish_link(from, to),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(e),
        // A file has one name here, or this one is on another drive.
        Err(_) => {}
    }
    #[cfg(unix)]
    {
        pour(from, to)
    }
    #[cfg(not(unix))]
    {
        Err(io::ErrorKind::Unsupported.into())
    }
}

fn finish_link(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(test)]
    drive::claimed(to);
    if !to.symlink_metadata().is_ok_and(|meta| meta.is_file()) || !crate::names::same_file(from, to)
    {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    // A power cut must not find the old name gone and the new one not there yet.
    sync_parent(to);
    fs::remove_file(from)
}

/// Give the words of the staged file `from` the name `to` by writing them into
/// a new file there, which never replaces another one. They're only ever added
/// to it, so whatever another program writes into it meanwhile is kept too.
/// Until they're known to be there, `from` stays.
///
/// The name is held by an empty file for a while. A receipt says so before
/// that file is made, so that a power cut never leaves an empty scene nobody
/// can explain. A copy that fails gives the name up again.
#[cfg(unix)]
fn pour(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut source = open_ordinary(from, false)?;
    let mut bytes = Vec::new();
    source.read_to_end(&mut bytes)?;
    #[cfg(target_os = "linux")]
    let mut receipt = Receipt(Some(record_pour(from, to, &source, None)?));
    // Closed to everyone else until it has the rights of the staged file. If
    // it can't be given those, it stays closed.
    let mut file = fs::OpenOptions::new()
        .append(true)
        .create_new(true)
        .mode(0o600)
        .open(to)?;
    #[cfg(test)]
    drive::claimed(to);
    #[cfg(test)]
    drive::after_check(to);
    if file.metadata()?.len() != 0 {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let put = (|| -> io::Result<()> {
        // From here on the file can hold some of the words, so it's known by
        // more than its name.
        #[cfg(target_os = "linux")]
        {
            receipt = Receipt(Some(record_pour(from, to, &source, Some(&file))?));
        }
        preserve_access(&source, &file)?;
        #[cfg(test)]
        if drive::FILL_AT.with(|at| at.borrow().as_deref() == Some(to)) {
            drive::FILL_AT.take();
            file.write_all(&bytes[..bytes.len() / 2])?;
            return Err(io::Error::from_raw_os_error(libc::ENOSPC));
        }
        file.write_all(&bytes)?;
        if let Ok(when) = source.metadata()?.modified() {
            let _ = file.set_modified(when);
        }
        flush(&file)?;
        source.seek(SeekFrom::Start(0))?;
        let mut still = Vec::new();
        source.read_to_end(&mut still)?;
        if still != bytes {
            return Err(io::Error::other("The original changed during the move."));
        }
        Ok(())
    })();
    match (read_ordinary(to), put) {
        (Ok(now), Ok(())) if now == bytes && same_entry(&file, to) => {
            sync_parent(to);
            fs::remove_file(from)
        }
        (_, Err(e)) => {
            let left = if give_up(&file, to, &bytes) {
                ""
            } else {
                // The receipt can still finish it after a restart.
                #[cfg(target_os = "linux")]
                receipt.0.take();
                " It may contain part of the file."
            };
            Err(io::Error::new(
                e.kind(),
                format!("Could not finish writing {}.{left} {e}", to.display()),
            ))
        }
        (Ok(now), Ok(())) if bytes.starts_with(&now) => {
            give_up(&file, to, &bytes);
            Err(io::Error::other("the drive didn't keep what was written"))
        }
        // Another program's words, on their own or before or after these.
        (Ok(_), _) => Err(io::ErrorKind::AlreadyExists.into()),
        (Err(e), Ok(())) => Err(e),
    }
}

/// Take a half-written copy out of the way. It's moved aside before the last
/// look, so that a file another program puts there meanwhile is never the one
/// that goes. `false`: something is still at that name.
#[cfg(unix)]
fn give_up(file: &fs::File, to: &Path, bytes: &[u8]) -> bool {
    if !same_entry(file, to) {
        return false;
    }
    let aside = temp_path(to);
    if displace_to(to, &aside).is_err() {
        return false;
    }
    if same_entry(file, &aside)
        && read_ordinary(&aside).is_ok_and(|now| bytes.starts_with(&now))
        && fs::remove_file(&aside).is_ok()
    {
        sync_parent(to);
        return true;
    }
    let _ = give_back(&aside, to);
    false
}

/// A receipt that goes when the work it stands for is over, however it ends.
#[cfg(target_os = "linux")]
struct Receipt(Option<PathBuf>);

#[cfg(target_os = "linux")]
impl Drop for Receipt {
    fn drop(&mut self) {
        finish_displacement(self.0.take());
    }
}

#[cfg(target_os = "linux")]
const POUR: &str = ".wros-pouring-";

#[cfg(target_os = "linux")]
#[derive(serde::Deserialize, serde::Serialize)]
struct PendingPour {
    from: Vec<u8>,
    to: Vec<u8>,
    source: (u64, u64),
    /// `None` until the new file has been made.
    target: Option<(u64, u64)>,
}

#[cfg(target_os = "linux")]
fn file_identity(file: &fs::File) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let stat = file.metadata()?;
    Ok((stat.dev(), stat.ino()))
}

#[cfg(target_os = "linux")]
fn record_pour(
    from: &Path,
    to: &Path,
    source: &fs::File,
    target: Option<&fs::File>,
) -> io::Result<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let from = from.canonicalize()?;
    let folder = to.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let name = to.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let saved = PendingPour {
        from: from.as_os_str().as_bytes().to_vec(),
        to: name.as_bytes().to_vec(),
        source: file_identity(source)?,
        target: target.map(file_identity).transpose()?,
    };
    write_receipt(folder, POUR, &saved)
}

pub(crate) fn is_pending_pour(path: &Path) -> bool {
    #[cfg(target_os = "linux")]
    return receipt_pid(path, POUR).is_some();
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        false
    }
}

#[cfg(target_os = "linux")]
fn same_prefix(source: &mut fs::File, target: &mut fs::File, mut left: u64) -> io::Result<bool> {
    source.rewind()?;
    target.rewind()?;
    let mut a = [0; 8192];
    let mut b = [0; 8192];
    while left > 0 {
        let n = left.min(a.len() as u64) as usize;
        source.read_exact(&mut a[..n])?;
        target.read_exact(&mut b[..n])?;
        if a[..n] != b[..n] {
            return Ok(false);
        }
        left -= n as u64;
    }
    Ok(true)
}

/// Finish an interrupted copy, but only in the exact file it made, or in an
/// empty one that stands where it was about to make it. The private original
/// goes once every word is in the new place.
pub(crate) fn resume_pour(log: &Path, root: &Path) -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::{ffi::OsStrExt, fs::OpenOptionsExt};
        let saved: PendingPour = read_receipt(log, POUR)?;
        let was = Path::new(std::ffi::OsStr::from_bytes(&saved.from));
        let root = &root.canonicalize().ok()?;
        let from = &in_project(was, root);
        let to = receipt_sibling(log, &saved.to)?;
        // The copy never began, or it was over and only the receipt was left.
        if is_absent(from) || is_absent(&to) {
            finish_displacement(Some(log.to_owned()));
            return None;
        }
        if !from.starts_with(root) || from.canonicalize().ok()? != *from {
            return None;
        }
        let open = |path: &Path, append| {
            let file = fs::OpenOptions::new()
                .read(true)
                .append(append)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(path)
                .ok()?;
            file.metadata().ok()?.is_file().then_some(file)
        };
        let mut source = open(from, false)?;
        let mut target = open(&to, true)?;
        // Some drives number their files anew each time they're plugged in. The
        // words themselves say then which file is which: one that only has a
        // beginning of them can get the rest.
        let numbered = file_identity(&source).ok()? == saved.source;
        let size = source.metadata().ok()?.len();
        let written = target.metadata().ok()?.len();
        match saved.target {
            Some(id) if numbered && file_identity(&target).ok()? != id => return None,
            // No word was written before the file was known by more than its name.
            None if written != 0 => {
                finish_displacement(Some(log.to_owned()));
                return None;
            }
            _ => {}
        }
        if written > size
            || !same_prefix(&mut source, &mut target, written).ok()?
            || target.metadata().ok()?.len() != written
            || !same_entry(&target, &to)
        {
            return None;
        }
        preserve_access(&source, &target).ok()?;
        if io::copy(&mut (&mut source).take(size - written), &mut target).ok()? != size - written {
            return None;
        }
        flush(&target).ok()?;
        if !same_prefix(&mut source, &mut target, size).ok()?
            || source.metadata().ok()?.len() != size
            || target.metadata().ok()?.len() != size
            || !same_entry(&target, &to)
            || !same_entry(&source, from)
        {
            return None;
        }
        sync_parent(&to);
        fs::remove_file(from).ok()?;
        finish_displacement(Some(log.to_owned()));
        Some(to)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (log, root);
        None
    }
}

/// Where something in a project is now, when the project was somewhere else as
/// its whole path was written down.
#[cfg(target_os = "linux")]
fn in_project(was: &Path, root: &Path) -> PathBuf {
    let mut rest = was.components();
    if !was.starts_with(root) {
        while rest.next().is_some() {
            let now = root.join(rest.as_path());
            if !rest.as_path().as_os_str().is_empty() && !is_absent(&now) {
                return now;
            }
        }
    }
    was.to_owned()
}

/// Nothing has this name, as opposed to it can't be told.
#[cfg(target_os = "linux")]
fn is_absent(path: &Path) -> bool {
    path.symlink_metadata()
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
fn rename_flagged(from: &Path, to: &Path, exchange: bool) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    #[cfg(test)]
    if (exchange && drive::cant().swap) || (!exchange && drive::cant().claim) {
        return Err(drive::no());
    }
    // Before Android 11 an app that makes this call is ended on the spot. A
    // phone whose C library has it by name is one that allows it.
    #[cfg(target_os = "android")]
    {
        static HAS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let has = HAS.get_or_init(|| unsafe {
            !libc::dlsym(libc::RTLD_DEFAULT, c"renameat2".as_ptr()).is_null()
        });
        if !has {
            return Err(io::Error::from_raw_os_error(libc::ENOSYS));
        }
    }
    let (a, b) = (
        CString::new(from.as_os_str().as_bytes())?,
        CString::new(to.as_os_str().as_bytes())?,
    );
    // Both names are terminated. The kernel resolves them in one filesystem operation.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let rc = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            if exchange {
                libc::RENAME_EXCHANGE
            } else {
                libc::RENAME_NOREPLACE
            },
        )
    };
    #[cfg(target_vendor = "apple")]
    let rc = unsafe {
        libc::renameatx_np(
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            if exchange {
                libc::RENAME_SWAP
            } else {
                libc::RENAME_EXCL
            },
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Swap two files in one step, so that neither is ever missing or lost.
#[cfg(target_os = "linux")]
pub(crate) fn exchange(a: &Path, b: &Path) -> io::Result<()> {
    rename_flagged(a, b, true)
}

/// What became of a scene's save.
pub(crate) enum Replaced {
    /// The new words are in. The version they took the place of is in this
    /// hidden file, for one more look.
    Kept(PathBuf),
    /// The new words are in, right after a look at what was there.
    #[cfg(not(target_os = "linux"))]
    Done,
    /// The file had other words in it by then. Nothing was written.
    Changed,
}

/// Replace a file only while `same` says yes to what's in it, and keep the
/// displaced version within reach where the drive allows it.
#[cfg(not(target_os = "linux"))]
pub(crate) fn replace_keep(
    path: &Path,
    bytes: &[u8],
    same: &dyn Fn(&[u8]) -> bool,
) -> Result<Replaced> {
    let inside = |tmp: &Path| {
        write_inside(path, bytes, tmp, same).map(|wrote| {
            if wrote {
                Replaced::Done
            } else {
                Replaced::Changed
            }
        })
    };
    let (tmp, alike) = stage_as(path, bytes, Rights::Same)?;
    if !alike {
        return inside(&tmp);
    }
    let done = swap(&tmp, path, same);
    match &done {
        Ok(Replaced::Kept(_) | Replaced::Done) => {}
        Err(e) if refused(e) => return inside(&tmp),
        _ => {
            let _ = fs::remove_file(&tmp);
        }
    }
    done.with_context(|| format!("replacing {}", path.display()))
}

/// Trade places with the file at `path`, in one step where the drive can.
#[cfg(not(target_os = "linux"))]
fn swap(tmp: &Path, path: &Path, same: &dyn Fn(&[u8]) -> bool) -> io::Result<Replaced> {
    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    match rename_flagged(tmp, path, true) {
        Ok(()) => return Ok(Replaced::Kept(tmp.to_path_buf())),
        Err(e) if cannot(&e) => {}
        Err(e) => return Err(e),
    }
    #[cfg(windows)]
    {
        let keep = temp_path(path);
        match windows_swap(tmp, path, &keep) {
            Ok(()) => return Ok(Replaced::Kept(keep)),
            Err(e) if cannot(&e) => {}
            Err(e) => return Err(e),
        }
    }
    swap_by_hand(tmp, path, same)
}

/// Replace on a drive without an atomic exchange.
pub(crate) fn swap_by_hand(
    tmp: &Path,
    path: &Path,
    same: &dyn Fn(&[u8]) -> bool,
) -> io::Result<Replaced> {
    // Keep exactly what vacated the name. A link made before the
    // last check can refer to an older file by the time we replace it.
    if !same(&read_ordinary(path)?) {
        return Ok(Replaced::Changed);
    }
    let keep = temp_path(path);
    let record = record_displacement(path, &keep)?;
    if let Err(error) = displace_to(path, &keep) {
        if !move_stopped(&error) {
            finish_displacement(record);
        }
        return Err(error);
    }
    let result = read_ordinary(&keep).and_then(|old| {
        if !same(&old) {
            return Ok(Replaced::Changed);
        }
        publish_new(tmp, path)?;
        Ok(Replaced::Kept(keep.clone()))
    });
    if !matches!(result, Ok(Replaced::Kept(_))) {
        give_back(&keep, path).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("The previous version is in {}. {e}", keep.display()),
            )
        })?;
    }
    finish_displacement(record);
    result
}

/// Before displacing a file or project folder, remember its exact name and
/// identity. On a restart the previous version can take a vacant name back.
pub(crate) fn record_displacement(path: &Path, aside: &Path) -> io::Result<Option<PathBuf>> {
    record_displacement_to(path, aside, None)
}

pub(crate) fn record_displacement_to(
    path: &Path,
    aside: &Path,
    destination: Option<&Path>,
) -> io::Result<Option<PathBuf>> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::MetadataExt;
        let folder = path
            .parent()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let (Some(previous), Some(kept)) = (path.file_name(), aside.file_name()) else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        if aside.parent() != Some(folder) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let info = path.symlink_metadata()?;
        let saved = Displacement {
            destination: destination.and_then(|p| {
                Some(
                    p.parent()?
                        .canonicalize()
                        .ok()?
                        .join(p.file_name()?)
                        .as_os_str()
                        .as_bytes()
                        .to_vec(),
                )
            }),
            previous: previous.as_bytes().to_vec(),
            kept: kept.as_bytes().to_vec(),
            device: info.dev(),
            inode: info.ino(),
            own: None,
        };
        write_receipt_with(folder, DISP, |own| Displacement { own, ..saved }).map(Some)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (path, aside, destination);
        Ok(None)
    }
}

#[cfg(target_os = "linux")]
fn write_receipt(folder: &Path, prefix: &str, info: &impl serde::Serialize) -> io::Result<PathBuf> {
    write_receipt_with(folder, prefix, |_| info)
}

/// The same for what has to know which file the receipt itself is.
#[cfg(target_os = "linux")]
fn write_receipt_with<T: serde::Serialize>(
    folder: &Path,
    prefix: &str,
    info: impl FnOnce(Option<(u64, u64)>) -> T,
) -> io::Result<PathBuf> {
    let mut file = tempfile::Builder::new()
        .prefix(&format!("{prefix}{}-", std::process::id()))
        .tempfile_in(if folder.as_os_str().is_empty() {
            Path::new(".")
        } else {
            folder
        })?;
    let info = info(file_identity(file.as_file()).ok());
    let bytes = serde_json::to_vec(&info).map_err(io::Error::other)?;
    file.write_all(&bytes)?;
    flush(file.as_file())?;
    let (_, log) = file.keep()?;
    sync_parent(&log);
    Ok(log)
}

#[cfg(target_os = "linux")]
fn read_receipt<T: serde::de::DeserializeOwned>(log: &Path, prefix: &str) -> Option<T> {
    use std::os::unix::fs::OpenOptionsExt;
    // A byte array of a full Linux path can need up to four bytes per byte in JSON.
    const LIMIT: u64 = 20 * 1024;
    let pid = receipt_pid(log, prefix)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(log)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file()
        || meta.len() > LIMIT
        || crate::recovery::still_saving(pid, meta.modified().ok()?)
    {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= LIMIT)
        .then(|| serde_json::from_slice(&bytes).ok())
        .flatten()
}

#[cfg(target_os = "linux")]
fn receipt_sibling(log: &Path, name: &[u8]) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::OsStr::from_bytes(name);
    (Path::new(name).file_name() == Some(name)).then(|| log.with_file_name(name))
}

pub(crate) fn finish_displacement(record: Option<PathBuf>) {
    if let Some(log) = record
        && fs::remove_file(&log).is_ok()
    {
        sync_parent(&log);
    }
}

#[cfg(target_os = "linux")]
#[derive(serde::Deserialize, serde::Serialize)]
struct Displacement {
    /// Where a move was going.
    #[serde(default)]
    destination: Option<Vec<u8>>,
    previous: Vec<u8>,
    kept: Vec<u8>,
    device: u64,
    inode: u64,
    /// The same of this receipt. It has another one now if the drive numbers
    /// its files anew each time it's plugged in.
    #[serde(default)]
    own: Option<(u64, u64)>,
}

#[cfg(target_os = "linux")]
const DISP: &str = ".wros-displaced-";

#[cfg(target_os = "linux")]
fn receipt_pid(path: &Path, prefix: &str) -> Option<u32> {
    let (pid, nonce) = path
        .file_name()?
        .to_str()?
        .strip_prefix(prefix)?
        .split_once('-')?;
    (!nonce.is_empty()).then_some(())?;
    pid.parse().ok()
}

pub(crate) fn is_displacement(path: &Path) -> bool {
    #[cfg(target_os = "linux")]
    return receipt_pid(path, DISP).is_some();
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        false
    }
}

/// `root` is the project that a scene is in. None: what stepped aside is a
/// whole project.
pub(crate) fn restore_displacement(log: &Path, root: Option<&Path>) -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        let saved: Displacement = read_receipt(log, DISP)?;
        let (to, kept) = (
            receipt_sibling(log, &saved.previous)?,
            receipt_sibling(log, &saved.kept)?,
        );
        if is_absent(&kept) {
            finish_displacement(Some(log.to_owned()));
            return None;
        }
        let info = kept.symlink_metadata().ok()?;
        let now = fs::File::open(log).and_then(|f| file_identity(&f)).ok()?;
        let numbered = saved.own.is_none_or(|own| own == now);
        if numbered && (info.dev(), info.ino()) != (saved.device, saved.inode)
            || !(if root.is_none() {
                info.is_dir() && crate::projects_shelf::is_book(&kept)
            } else {
                (info.is_file() || info.is_symlink()) && is_staged_file(&kept)
            })
        {
            return None;
        }
        // A move that stopped at its last step: the scene has its new name, and
        // this is a second name of the same file.
        if let (Some(root), Some(destination)) = (root, saved.destination) {
            use std::os::unix::ffi::OsStrExt;
            let was = Path::new(std::ffi::OsStr::from_bytes(&destination));
            let target = in_project(was, &root.canonicalize().ok()?);
            // A link gets its new name by being made again.
            let same_link = || fs::read_link(&target).ok() == fs::read_link(&kept).ok();
            if target.symlink_metadata().is_ok_and(|m| {
                (m.dev(), m.ino()) == (info.dev(), info.ino()) || info.is_symlink() && same_link()
            }) {
                fs::remove_file(&kept).ok()?;
                finish_displacement(Some(log.to_owned()));
                return None;
            }
        }
        if !is_absent(&to) {
            return None;
        }
        if root.is_none() {
            publish_complete(&kept, &to).ok()?;
        } else {
            give_back(&kept, &to).ok()?;
        }
        sync_parent(&to);
        finish_displacement(Some(log.to_owned()));
        Some(to)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (log, root);
        None
    }
}

/// Make the rename itself durable, where the platform allows: a crash just
/// after saving then can't bring the old version back.
pub fn sync_parent(path: &Path) {
    #[cfg(test)]
    drive::FLUSHED.with_borrow_mut(|all| all.extend(path.parent().map(Path::to_path_buf)));
    #[cfg(test)]
    drive::AT_FLUSH.with_borrow_mut(|look| {
        if let (Some(look), Some(dir)) = (look, path.parent()) {
            look(dir);
        }
    });
    #[cfg(unix)]
    if let Some(dir) = path.parent()
        && let Ok(d) = fs::File::open(if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        })
    {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// What the drive under a test can't do, so that one machine can stand in for
/// a USB stick, a network drive and another account's folder. Per thread, and
/// back to normal when it's dropped.
#[cfg(test)]
pub(crate) mod drive {
    pub(crate) mod fs {
        pub(crate) use std::fs::*;
        use std::path::Path;

        thread_local! {
            pub(crate) static LOSE_REPLY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        }

        pub(crate) fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> std::io::Result<()> {
            std::fs::rename(from, to)?;
            if LOSE_REPLY.take() {
                return Err(std::io::Error::other("lost rename reply"));
            }
            Ok(())
        }
    }

    use std::cell::Cell;
    use std::io;
    use std::path::Path;

    /// A folder for one test, gone with everything in it when that's over.
    pub(crate) struct Scratch(tempfile::TempDir);

    pub(crate) fn scratch(tag: &str) -> Scratch {
        let name = format!("grimoire-{tag}-");
        let made = tempfile::Builder::new().prefix(&name).tempdir();
        Scratch(made.unwrap())
    }

    impl std::ops::Deref for Scratch {
        type Target = Path;

        fn deref(&self) -> &Path {
            self.0.path()
        }
    }

    impl AsRef<Path> for Scratch {
        fn as_ref(&self) -> &Path {
            self.0.path()
        }
    }

    #[derive(Clone, Copy, Default)]
    pub(crate) struct Cant {
        /// Trade two files' places in one step (exFAT, SMB, NFS, sshfs).
        pub swap: bool,
        /// Rename only when the new name is free (NFS, sshfs, 9p).
        pub claim: bool,
        /// Give one file two names (exFAT, FAT, many cloud drives).
        pub link: bool,
        /// Hand a file to another owner (every account but root).
        pub own: bool,
        /// Take an access list off a file (sshfs). Only Linux has to.
        #[cfg_attr(not(any(target_os = "linux", target_os = "android")), allow(dead_code))]
        pub lists: bool,
        /// Get a file onto the disk on demand (network drives, from a Mac).
        pub flush: bool,
        /// Lock a file for one program at a time (some network drives).
        pub lock: bool,
        /// Hold one more word (a full disk).
        pub room: bool,
    }

    thread_local! {
        #[cfg(unix)]
        pub(super) static TRAP: Cell<Option<std::path::PathBuf>> = const { Cell::new(None) };
        static CANT: Cell<Cant> = const {
            Cell::new(Cant { swap: false, claim: false, link: false, own: false, lists: false, flush: false, lock: false, room: false })
        };
    }

    pub(crate) fn cant() -> Cant {
        CANT.get()
    }

    pub(crate) struct Back;

    impl Drop for Back {
        fn drop(&mut self) {
            CANT.set(Cant::default());
        }
    }

    #[must_use]
    pub(crate) fn that_cant(what: Cant) -> Back {
        CANT.set(what);
        Back
    }

    thread_local! {
        static CLAIMED: Cell<Option<fn(&Path)>> = const { Cell::new(None) };
        pub(crate) static STAGING: Cell<Option<fn(&Path)>> = const { Cell::new(None) };
        /// The drive knows how to get a file onto the disk, and fails at it.
        pub(crate) static FLUSH_FAILS: Cell<bool> = const { Cell::new(false) };
        /// Look around right before a folder is told to reach the disk.
        pub(crate) static AT_FLUSH: std::cell::RefCell<Option<Look>> =
            const { std::cell::RefCell::new(None) };
        /// The folders that were told to reach the disk.
        pub(crate) static FLUSHED: std::cell::RefCell<Vec<std::path::PathBuf>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    /// Be another program, once, in the instant when a new name is held by an
    /// empty file.
    pub(crate) fn after_check(to: &Path) {
        if LATE.take() {
            std::fs::write(to, b"theirs").unwrap();
        }
    }

    type Look = Box<dyn FnMut(&Path)>;

    thread_local! { pub(crate) static LATE: Cell<bool> = const { Cell::new(false) }; }

    #[cfg(unix)]
    thread_local! {
        pub(crate) static FILL_AT: std::cell::RefCell<Option<std::path::PathBuf>> =
            const { std::cell::RefCell::new(None) };
    }

    pub(crate) fn when_claimed(other: fn(&Path)) {
        CLAIMED.set(Some(other));
    }

    pub(crate) fn claimed(to: &Path) {
        if let Some(other) = CLAIMED.take() {
            other(to);
        }
    }

    /// What this system says when a drive can't do something.
    pub(crate) fn no() -> io::Error {
        #[cfg(unix)]
        return io::Error::from_raw_os_error(libc::EINVAL);
        #[cfg(not(unix))]
        return io::Error::from_raw_os_error(50);
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn r7_a_copy_with_a_group_it_cannot_keep_stays_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = drive::scratch("group-rights");
    let source = dir.join("scene.md");
    fs::write(&source, "Lamplight.").unwrap();
    fs::set_permissions(&source, fs::Permissions::from_mode(0o606)).unwrap();
    let _cant = drive::that_cant(drive::Cant {
        own: true,
        ..Default::default()
    });
    let copy = stage_like(&dir.join("history.md"), b"Lamplight.", &source).unwrap();
    assert_eq!(fs::read_to_string(&copy).unwrap(), "Lamplight.");
    assert_eq!(copy.metadata().unwrap().permissions().mode() & 0o777, 0o600);
}

#[cfg(test)]
mod tests {
    use super::drive::scratch;
    use super::*;
    use std::cell::Cell;

    #[test]
    fn r3_no_guarded_overwrite() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("Wave.md");
        fs::write(&path, "old").unwrap();
        let seen = crate::sync::Fingerprint::read(&path);
        let _back = drive::that_cant(drive::Cant {
            own: true,
            ..Default::default()
        });
        assert!(crate::sync::save_guarded(&path, "new", seen).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"old");
    }

    /// Somebody else's scene that only the group can read: the copy is this
    /// writer's, and has to be read too.
    #[cfg(unix)]
    #[test]
    fn whoever_makes_a_copy_can_read_it() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("Wave.md");
        fs::write(&path, "words").unwrap();
        let scene = fs::File::open(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o060)).unwrap();
        let copy = tempfile::NamedTempFile::new_in(d.path()).unwrap();
        no_wider(&scene, copy.as_file()).unwrap();
        let mode = copy.as_file().metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o460);
    }

    /// A name can be held by an empty file until the real one takes its place.
    /// Another program can save there first.
    #[cfg(unix)]
    #[test]
    fn a_held_name_that_somebody_saved_under_is_theirs() {
        let d = scratch("held-name");
        let (from, to) = (d.join("waiting"), d.join("scene.md"));
        for replaced in [true, false] {
            fs::write(&from, "ours").unwrap();
            let _ = fs::remove_file(&to);
            let held = fs::File::create_new(&to).unwrap();
            if replaced {
                fs::write(d.join("new"), "theirs").unwrap();
                fs::rename(d.join("new"), &to).unwrap();
            } else {
                fs::write(&to, "theirs").unwrap();
            }
            let error = rename_reserved(&from, &to, held).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
            assert_eq!(fs::read(&from).unwrap(), b"ours");
            assert_eq!(fs::read(&to).unwrap(), b"theirs");
        }
    }

    /// Another account's file comes in right after the first look. No copy of
    /// it can be made here, so the file itself has to get its name back.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_scene_of_another_account_gets_its_name_back_after_a_save() {
        let d = scratch("theirs-back");
        let (tmp, path) = (d.join("new"), d.join("scene.md"));
        fs::write(&tmp, "ours").unwrap();
        fs::write(&path, "theirs").unwrap();
        let _back = drive::that_cant(drive::Cant {
            swap: true,
            claim: true,
            link: true,
            own: true,
            ..Default::default()
        });
        let first = Cell::new(true);
        let done = swap_by_hand(&tmp, &path, &|_| first.replace(false));
        assert!(matches!(done, Ok(Replaced::Changed)));
        assert_eq!(fs::read(&path).unwrap(), b"theirs");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 2, "nothing is left over");
    }

    #[test]
    fn r3_keep_competitor() {
        let d = tempfile::tempdir().unwrap();
        let from = d.path().join("before");
        let to = d.path().join("after");
        fs::write(&from, "first").unwrap();
        drive::when_claimed(|to| {
            fs::remove_file(to).unwrap();
            fs::write(to, "second").unwrap();
        });
        let _back = drive::that_cant(drive::Cant {
            claim: true,
            ..Default::default()
        });
        assert!(publish_new(&from, &to).is_err());
        assert_eq!(fs::read(&from).unwrap(), b"first");
        assert_eq!(fs::read(&to).unwrap(), b"second");
    }

    #[cfg(unix)]
    #[test]
    fn r4_fallback_keeps_a_new_source_name() {
        for (link, symlink) in [(false, false), (true, false), (true, true)] {
            let d = scratch("source-name");
            let from = d.join("before.md");
            let to = d.join("after.md");
            let original = d.join("words");
            fs::write(&original, "original").unwrap();
            if symlink {
                std::os::unix::fs::symlink(&original, &from).unwrap();
            } else {
                fs::write(&from, "original").unwrap();
            }
            let _back = drive::that_cant(drive::Cant {
                claim: true,
                link,
                ..Default::default()
            });
            drive::when_claimed(|to| {
                let later = to.with_extension("incoming");
                fs::write(&later, "new words").unwrap();
                fs::rename(later, to.with_file_name("before.md")).unwrap();
            });
            publish_new(&from, &to).unwrap();
            assert_eq!(fs::read(&to).unwrap(), b"original");
            assert_eq!(fs::read(&from).unwrap(), b"new words");
        }
    }

    /// A folder can open all that is made in it to one more account. A copy of
    /// a file from a drive without such lists gets none.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_copy_of_a_file_without_lists_has_none_of_its_folders() {
        use std::os::fd::AsRawFd;
        let source = fs::File::open("/proc/self/status").unwrap();
        let name = c"system.posix_acl_access".as_ptr();
        let long =
            |f: &fs::File| unsafe { libc::fgetxattr(f.as_raw_fd(), name, std::ptr::null_mut(), 0) };
        assert_eq!(long(&source), -1);
        assert_eq!(
            io::Error::last_os_error().raw_os_error(),
            Some(libc::EOPNOTSUPP)
        );
        let d = scratch("lists");
        let copy = fs::File::create(d.join("copy")).unwrap();
        // Version 2: the owner, one more account, the group, the mask, the rest.
        let mut acl = 2u32.to_le_bytes().to_vec();
        for (tag, rights, who) in [
            (1u16, 6u16, u32::MAX),
            (2, 4, 12345),
            (4, 4, u32::MAX),
            (16, 4, u32::MAX),
            (32, 0, u32::MAX),
        ] {
            acl.extend(tag.to_le_bytes());
            acl.extend(rights.to_le_bytes());
            acl.extend(who.to_le_bytes());
        }
        let set =
            unsafe { libc::fsetxattr(copy.as_raw_fd(), name, acl.as_ptr().cast(), acl.len(), 0) };
        if set != 0 {
            return; // This drive has none either.
        }
        assert!(long(&copy) > 0);
        copy_access_acl(source.as_raw_fd(), copy.as_raw_fd()).unwrap();
        assert_eq!(long(&copy), -1);
    }

    #[cfg(unix)]
    #[test]
    fn r4_in_place_save_checks_the_written_file_is_still_there() {
        let d = scratch("displaced");
        let path = d.join("before.md");
        fs::write(&path, "original").unwrap();
        let stage = stage(&path, b"new words").unwrap();
        let later = d.join("incoming");
        fs::write(&later, "other words").unwrap();
        let result = write_inside(&path, b"new words", &stage, &|old| {
            assert_eq!(old, b"original");
            fs::rename(&later, &path).unwrap();
            true
        });
        let error = result.unwrap_err();
        assert!(error.to_string().contains(&stage.display().to_string()));
        assert_eq!(fs::read(&path).unwrap(), b"other words");
        assert_eq!(fs::read(&stage).unwrap(), b"new words");
    }

    #[cfg(unix)]
    #[test]
    fn r4_folder_movement_requires_exclusive_rename() {
        let d = scratch("folder-claim");
        let from = d.join("original");
        let to = d.join("destination");
        fs::create_dir(&from).unwrap();
        fs::write(from.join("words"), "original").unwrap();
        let _back = drive::that_cant(drive::Cant {
            claim: true,
            ..Default::default()
        });
        assert_eq!(
            publish_new(&from, &to).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(fs::read(from.join("words")).unwrap(), b"original");
        assert!(!to.exists());
    }

    /// A power cut must find the words under one name or the other.
    #[cfg(unix)]
    #[test]
    fn the_new_name_is_on_disk_before_the_old_one_goes() {
        for (link, symlink) in [(false, false), (true, false), (true, true)] {
            let d = scratch("new-name-first");
            let (a, b) = (d.join("a"), d.join("b"));
            fs::create_dir(&a).unwrap();
            fs::create_dir(&b).unwrap();
            let from = a.join("scene.md");
            if symlink {
                fs::write(a.join("text"), "words").unwrap();
                std::os::unix::fs::symlink("text", &from).unwrap();
            } else {
                fs::write(&from, "words").unwrap();
            }
            let _back = drive::that_cant(drive::Cant {
                claim: true,
                link,
                ..Default::default()
            });
            drive::FLUSHED.take();
            publish_new(&from, &b.join("scene.md")).unwrap();
            let flushed = drive::FLUSHED.take();
            let new = flushed.iter().position(|dir| *dir == b);
            let old = flushed.iter().rposition(|dir| *dir == a);
            assert!(new.is_some() && new < old, "{link} {symlink}: {flushed:?}");
        }
    }

    /// A scene of another account on a drive that can't claim a name or give a
    /// file two of them. A copy couldn't be theirs, so it can't move. It has its
    /// name all the same, also when the power goes in the middle.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_scene_of_another_account_that_cant_move_keeps_its_name() {
        let d = scratch("theirs-stays");
        let from = d.join("scene.md");
        fs::write(&from, "words").unwrap();
        let _back = drive::that_cant(drive::Cant {
            claim: true,
            link: true,
            own: true,
            ..Default::default()
        });
        let to = d.join("other.md");
        assert!(publish_new(&from, &to).is_err());
        assert_eq!(fs::read(&from).unwrap(), b"words");
        assert!(!to.exists());

        let waiting = temp_path(&from);
        let log = record_displacement_to(&from, &waiting, Some(&to)).unwrap();
        displace_to(&from, &waiting).unwrap();
        // The program that wrote this is gone.
        let dead = d.join(format!("{DISP}{}-1", u32::MAX));
        fs::rename(log.unwrap(), &dead).unwrap();
        assert_eq!(restore_displacement(&dead, Some(&d)), Some(from.clone()));
        assert_eq!(fs::read(&from).unwrap(), b"words");
        assert!(!dead.exists() && !waiting.exists());
    }

    #[cfg(unix)]
    #[test]
    fn r3_move_link() {
        let d = tempfile::tempdir().unwrap();
        let from = d.path().join("before.md");
        let to = d.path().join("after.md");
        fs::write(d.path().join("text"), "first").unwrap();
        std::os::unix::fs::symlink("text", &from).unwrap();
        let _back = drive::that_cant(drive::Cant {
            claim: true,
            link: true,
            ..Default::default()
        });
        fs::write(&to, "second").unwrap();
        assert!(publish_new(&from, &to).is_err());
        assert_eq!(fs::read(&to).unwrap(), b"second");
        fs::remove_file(&to).unwrap();
        publish_new(&from, &to).unwrap();
        assert_eq!(fs::read_link(&to).unwrap(), Path::new("text"));
        assert!(!from.is_symlink());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn review_replacement_preserves_the_scene_acl() {
        use std::process::Command;
        let dir = scratch("acl");
        let path = dir.join("scene.md");
        fs::write(&path, "private").unwrap();
        // Make the folder grant access to one user. The scene grants it to a different user.
        let acl = |path: &Path, spec: &str| {
            Command::new("setfacl")
                .args(["-m", spec])
                .arg(path)
                .status()
        };
        let Ok(status) = acl(&dir, "d:u:65534:r--") else {
            return;
        };
        if !status.success() {
            return;
        }
        assert!(acl(&path, "u:65533:r--").unwrap().success());
        let read = || {
            Command::new("getfacl")
                .args(["-cn"])
                .arg(&path)
                .output()
                .unwrap()
                .stdout
        };
        let before = read();
        write_text(&path, "new draft").unwrap();
        assert_eq!(read(), before);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn review_private_scene_keeps_its_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let d = scratch("mode");
        let path = d.join("scene.md");
        // One that others may read, or write in, stays that way too.
        for mode in [0o600, 0o640, 0o664] {
            fs::write(&path, "before").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            write_text(&path, "after").unwrap();
            let now = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(now & 0o777, mode, "{now:o}");
        }
    }

    #[test]
    fn the_temporary_copy_is_one_every_sync_client_ignores() {
        let t = temp_path(Path::new("/book/01-Scene-One.md"));
        let name = t.file_name().unwrap().to_string_lossy().to_string();
        assert!(name.starts_with(".~lock.01-Scene-One.md."), "{name}");
        assert!(name.ends_with(".tmp"), "{name}");
        assert!(is_temp(&t));
        assert!(
            is_temp(Path::new("/book/.01-Scene-One.md.saving")),
            "the old shape too"
        );
        assert!(!is_temp(Path::new("/book/01-Scene-One.md")));
    }

    #[test]
    fn a_write_replaces_the_file_and_leaves_nothing_behind() {
        let d = scratch("replace");
        let f = d.join("scene.md");
        fs::write(&f, "old").unwrap();
        write_text(&f, "new").unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "new");
        assert_eq!(
            fs::read_dir(&d).unwrap().count(),
            1,
            "no temporary copy left"
        );
    }

    #[test]
    fn a_rename_refused_for_a_moment_is_retried() {
        let d = scratch("busy");
        let f = d.join("scene.md");
        fs::write(&f, "old").unwrap();
        let tries = Cell::new(0);
        write_with(
            &f,
            b"new",
            &|a, b| {
                tries.set(tries.get() + 1);
                if tries.get() < 3 {
                    Err(io::Error::from(io::ErrorKind::PermissionDenied))
                } else {
                    fs::rename(a, b)
                }
            },
            &|_| {},
        )
        .unwrap();
        assert_eq!(tries.get(), 3);
        assert_eq!(fs::read_to_string(&f).unwrap(), "new");
    }

    /// The names in a folder, sorted.
    fn names(dir: &Path) -> Vec<String> {
        let mut out: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        out.sort();
        out
    }

    /// Every kind of drive a book lives on: a plain disk, one that can't trade
    /// two files (exFAT, SMB), one that can't check a name is free either
    /// (NFS, sshfs, an older ZFS), and one with no second names for a file.
    fn drives() -> Vec<(&'static str, drive::Cant)> {
        let cant = drive::Cant::default();
        vec![
            ("a disk", cant),
            ("no swap", drive::Cant { swap: true, ..cant }),
            (
                "no claim",
                drive::Cant {
                    swap: true,
                    claim: true,
                    ..cant
                },
            ),
            (
                "no links",
                drive::Cant {
                    swap: true,
                    claim: true,
                    link: true,
                    ..cant
                },
            ),
        ]
    }

    #[test]
    fn a_new_name_is_taken_only_when_its_free_on_every_kind_of_drive() {
        for (what, cant) in drives() {
            let d = scratch("claim");
            let _back = drive::that_cant(cant);
            fs::write(d.join("mine"), "my words").unwrap();
            publish_new(&d.join("mine"), &d.join("free.md"))
                .unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(names(&d), ["free.md"], "{what}");
            assert_eq!(fs::read_to_string(d.join("free.md")).unwrap(), "my words");

            fs::write(d.join("mine"), "other words").unwrap();
            let e = publish_new(&d.join("mine"), &d.join("free.md")).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{what}: {e}");
            assert_eq!(fs::read_to_string(d.join("free.md")).unwrap(), "my words");
            assert_eq!(fs::read_to_string(d.join("mine")).unwrap(), "other words");
        }
    }

    /// A drive that can't check and rename in one step has the name held by an
    /// empty file first. What another program saves there meanwhile stays.
    #[test]
    fn r2_an_ordinary_move_cannot_replace_a_late_save() {
        let d = tempfile::tempdir().unwrap();
        let old = d.path().join("old.md");
        let new = d.path().join("new.md");
        fs::write(&old, b"mine").unwrap();
        let _back = drive::that_cant(drive::Cant {
            claim: true,
            link: true,
            ..Default::default()
        });
        drive::LATE.set(true);
        let result = publish_new(&old, &new);
        drive::LATE.set(false);
        assert!(result.is_err());
        assert_eq!(fs::read(old).unwrap(), b"mine");
        assert_eq!(fs::read(new).unwrap(), b"theirs");
    }

    #[test]
    fn a_save_that_lands_on_a_name_being_taken_is_kept() {
        fn in_place(to: &Path) {
            fs::write(to, "their words").unwrap();
        }
        fn replaced(to: &Path) {
            let new = to.with_extension("new");
            fs::write(&new, "their words").unwrap();
            fs::rename(new, to).unwrap();
        }
        let _back = drive::that_cant(drive::Cant {
            swap: true,
            claim: true,
            link: true,
            ..drive::Cant::default()
        });
        for (how, other) in [
            ("in place", in_place as fn(&Path)),
            ("replaced", replaced as fn(&Path)),
        ] {
            for staged in [true, false] {
                let d = tempfile::tempdir().unwrap();
                let to = d.path().join("scene.md");
                let from = if staged {
                    stage(&to, b"my words").unwrap()
                } else {
                    let from = d.path().join("mine.md");
                    fs::write(&from, "my words").unwrap();
                    from
                };
                drive::when_claimed(other);
                let done = publish_new(&from, &to);
                let what = format!("{how}, staged: {staged}, {done:?}");
                assert_eq!(fs::read_to_string(&to).unwrap(), "their words", "{what}");
                assert_eq!(fs::read_to_string(&from).unwrap(), "my words", "{what}");
                let e = done.unwrap_err();
                assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{what}");
            }
        }
    }

    #[test]
    fn a_folder_takes_a_new_name_only_on_a_drive_with_exclusive_rename() {
        for (what, cant) in drives() {
            let d = scratch("claim-folder");
            let _back = drive::that_cant(cant);
            fs::create_dir_all(d.join("mine/01-One")).unwrap();
            fs::write(d.join("mine/01-One/01-A.md"), "words").unwrap();
            if cant.claim {
                let e = publish_new(&d.join("mine"), &d.join("Book")).unwrap_err();
                assert_eq!(e.kind(), io::ErrorKind::Unsupported, "{what}: {e}");
                assert_eq!(names(&d), ["mine"], "{what}");
                assert_eq!(fs::read(d.join("mine/01-One/01-A.md")).unwrap(), b"words");
                continue;
            }
            publish_new(&d.join("mine"), &d.join("Book")).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(names(&d), ["Book"], "{what}");
            assert!(d.join("Book/01-One/01-A.md").exists(), "{what}");

            fs::create_dir_all(d.join("mine")).unwrap();
            let e = publish_new(&d.join("mine"), &d.join("Book")).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{what}: {e}");
            assert_eq!(names(&d), ["Book", "mine"], "{what}");
        }
    }

    #[test]
    fn a_drive_without_access_lists_still_saves() {
        let d = scratch("nolists");
        let f = d.join("scene.md");
        fs::write(&f, "old").unwrap();
        let _back = drive::that_cant(drive::Cant {
            lists: true,
            ..drive::Cant::default()
        });
        write_text(&f, "new").unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "new");
        assert_eq!(names(&d), ["scene.md"]);
    }

    /// Some network drives can't say whether the words have landed. The words
    /// are written all the same.
    #[test]
    fn a_drive_that_cant_say_its_done_still_saves() {
        let d = scratch("noflush");
        let f = d.join("scene.md");
        fs::write(&f, "old").unwrap();
        let _back = drive::that_cant(drive::Cant {
            flush: true,
            ..drive::Cant::default()
        });
        write_text(&f, "new").unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "new");
        assert_eq!(names(&d), ["scene.md"]);
    }

    /// Another program can give a scene any name the disk takes: 255 bytes on
    /// most. The hidden copy a save goes through has to fit as well.
    #[test]
    fn a_name_as_long_as_the_disk_allows_can_be_saved() {
        let d = scratch("long");
        for name in [
            format!("{}.md", "a long title ".repeat(30).get(..252).unwrap()),
            format!("{}.md", "\u{66f8}".repeat(84)),
        ] {
            assert_eq!(name.len(), 255);
            let f = d.join(&name);
            write_text(&f, "first").unwrap();
            write_text(&f, "second").unwrap();
            assert_eq!(fs::read_to_string(&f).unwrap(), "second");
            assert_eq!(names(&d), [name]);
            fs::remove_file(&f).unwrap();
        }
    }

    /// A file kept as a link (settings in a dotfiles folder, a scene shared by
    /// two books): the words belong in the real file, not in place of the link.
    #[cfg(unix)]
    #[test]
    fn a_linked_file_is_written_where_it_really_is() {
        let d = scratch("linked");
        fs::create_dir_all(d.join("real")).unwrap();
        fs::create_dir_all(d.join("book")).unwrap();
        fs::write(d.join("real/scene.md"), "old").unwrap();
        let link = d.join("book/scene.md");
        std::os::unix::fs::symlink("../real/scene.md", &link).unwrap();
        write_text(&link, "new").unwrap();
        assert!(link.symlink_metadata().unwrap().is_symlink());
        assert_eq!(fs::read_to_string(d.join("real/scene.md")).unwrap(), "new");
        assert_eq!(names(&d.join("real")), ["scene.md"]);
        assert_eq!(names(&d.join("book")), ["scene.md"]);

        // One whose file isn't there yet makes it, as any other program would.
        let later = d.join("book/later.md");
        std::os::unix::fs::symlink("../real/later.md", &later).unwrap();
        write_text(&later, "made").unwrap();
        assert!(later.symlink_metadata().unwrap().is_symlink());
        assert_eq!(fs::read_to_string(d.join("real/later.md")).unwrap(), "made");
    }

    /// A scene in a folder two accounts share belongs to the other one. This
    /// account can write in it but can't give a new file away, so the words go
    /// into the file that's there.
    #[cfg(unix)]
    #[test]
    fn a_file_of_another_account_is_saved_and_stays_theirs() {
        use std::os::unix::fs::MetadataExt;
        let d = scratch("theirs");
        let f = d.join("scene.md");
        fs::write(&f, "a longer old version").unwrap();
        let before = fs::metadata(&f).unwrap().ino();
        let _back = drive::that_cant(drive::Cant {
            own: true,
            ..drive::Cant::default()
        });
        write_text(&f, "new").unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "new");
        assert_eq!(fs::metadata(&f).unwrap().ino(), before, "still their file");
        assert_eq!(names(&d), ["scene.md"]);
    }

    /// A new scene is as open as a file any other program makes there, so the
    /// other account of a shared folder can read it.
    #[cfg(unix)]
    #[test]
    fn a_new_file_has_the_rights_any_program_would_give_it() {
        use std::os::unix::fs::PermissionsExt;
        let d = scratch("rights");
        fs::write(d.join("other.md"), "another program").unwrap();
        write_text(&d.join("scene.md"), "Grimoire").unwrap();
        let mode = |n: &str| fs::metadata(d.join(n)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode("scene.md"), mode("other.md"));
    }

    /// Windows holding the file for good: the save fails, and the file is
    /// left exactly as it was — never half-written in place.
    #[test]
    fn a_rename_that_never_succeeds_leaves_the_file_untouched() {
        let d = scratch("stuck");
        let f = d.join("scene.md");
        fs::write(&f, "the version on disk").unwrap();
        let tries = Cell::new(0);
        let r = write_with(
            &f,
            b"the new words",
            &|_, _| {
                tries.set(tries.get() + 1);
                Err(io::Error::from(io::ErrorKind::PermissionDenied))
            },
            &|_| {},
        );
        assert!(r.is_err());
        assert_eq!(tries.get(), 1 + BACKOFF_MS.len(), "tried, then tried again");
        assert_eq!(fs::read_to_string(&f).unwrap(), "the version on disk");
        assert_eq!(
            fs::read_dir(&d).unwrap().count(),
            1,
            "the temporary copy is gone"
        );
    }

    #[test]
    fn overlapping_saves_keep_separate_temporary_files() {
        let d = scratch("overlap");
        let path = d.join("scene.md");
        write_with(
            &path,
            b"outer save",
            &|from, to| {
                write_text(to, "inner save").unwrap();
                assert_eq!(fs::read(from).unwrap(), b"outer save");
                fs::rename(from, to)
            },
            &|_| {},
        )
        .unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "outer save");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn an_existing_temporary_symlink_cannot_overwrite_another_file() {
        let d = scratch("temp-link");
        let path = d.join("scene.md");
        let other = d.join("other.md");
        fs::write(&other, "other writing").unwrap();
        drive::TRAP.set(Some(other.clone()));
        write_text(&path, "saved writing").unwrap();
        assert_eq!(fs::read_to_string(&other).unwrap(), "other writing");
        assert!(
            fs::read_dir(&d)
                .unwrap()
                .flatten()
                .any(|e| e.path().is_symlink())
        );
        assert!(!path.is_symlink());
        assert_eq!(fs::read_to_string(path).unwrap(), "saved writing");
    }

    #[test]
    fn a_save_cut_short_is_known_by_its_scene_however_long_the_name() {
        let d = scratch("staged");
        let scene = d.join("01-Low-Tide.md");
        assert_eq!(
            staged_scene(&temp_path(&scene)),
            Some((Some(scene), std::process::id()))
        );
        // As earlier versions named it.
        assert_eq!(
            staged_scene(&d.join(".~lock.01-Low-Tide.md.42.tmp")),
            Some((Some(d.join("01-Low-Tide.md")), 42))
        );
        assert_eq!(staged_scene(&d.join(".~lock.project.toml.42.0.tmp")), None);
        let long = d.join(format!("02-{}-One.md", "é".repeat(60)));
        let tmp = temp_path(&long);
        assert_eq!(staged_scene(&tmp), Some((None, std::process::id())));
        fs::write(&long, "words").unwrap();
        assert_eq!(
            staged_scene(&tmp),
            Some((Some(long.clone()), std::process::id()))
        );
        fs::write(d.join(format!("02-{}-Two.md", "é".repeat(60))), "words").unwrap();
        assert_eq!(staged_scene(&tmp).unwrap().0, Some(long));
    }

    /// A long name is cut in its hidden copy's, and what's left can look like
    /// the whole name of another scene.
    #[test]
    fn a_long_name_with_an_ending_in_the_middle_is_not_taken_for_a_short_one() {
        let pid = std::process::id();
        for letters in [90, 97] {
            let d = tempfile::tempdir().unwrap();
            let start = format!("{}.md", "a".repeat(letters));
            let long = d.path().join(format!("{start}.{}.md", "1".repeat(20)));
            fs::write(&long, "words").unwrap();
            let tmp = temp_path(&long);
            assert_eq!(staged_scene(&tmp), Some((Some(long), pid)), "{letters}");
        }
        // A tagged one of a hundred bytes only belongs to a matching scene.
        let d = tempfile::tempdir().unwrap();
        let scene = d.path().join(format!("{}.md", "a".repeat(97)));
        let tmp = temp_path(&scene);
        assert_eq!(staged_scene(&tmp), Some((None, pid)));
        fs::write(&scene, "words").unwrap();
        assert_eq!(staged_scene(&tmp), Some((Some(scene), pid)));
    }
}

#[cfg(test)]
mod r2_tests {
    use super::*;

    #[test]
    fn r2_before_an_in_place_change_the_spare_must_be_durable() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("Tide.md");
        fs::write(&path, b"old").unwrap();
        let tmp = stage(&path, b"new").unwrap();
        crate::recovery::FAIL_DIRECTORY_SYNC.set(true);
        let result = write_inside(&path, b"new", &tmp, &|_| true);
        crate::recovery::FAIL_DIRECTORY_SYNC.set(false);
        assert!(result.is_err());
        assert_eq!(fs::read(path).unwrap(), b"old");
        // Each try would leave one more.
        assert!(!tmp.exists());
    }

    /// Wherever the power goes, the scene has its name, or a receipt says which
    /// file it's in.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_scene_that_gets_its_name_back_is_never_out_of_reach() {
        use std::{cell::Cell, rc::Rc};
        let within_reach = |path: &Path| {
            let there = |p: &Path| fs::read(p).is_ok_and(|t| t == b"old");
            let all = fs::read_dir(path.parent().unwrap()).unwrap().flatten();
            there(path)
                || all
                    .filter_map(|e| {
                        // As it's read once this program is gone.
                        is_displacement(&e.path()).then_some(())?;
                        let saved = fs::read(e.path()).ok()?;
                        let saved: Displacement = serde_json::from_slice(&saved).ok()?;
                        receipt_sibling(&e.path(), &saved.kept)
                    })
                    .any(|kept| there(&kept))
        };
        for link in [false, true] {
            for restart in [false, true] {
                let d = tempfile::tempdir().unwrap();
                let path = d.path().join("Tide.md");
                fs::write(&path, "old").unwrap();
                let tmp = stage(&path, b"new").unwrap();
                let _drive = drive::that_cant(drive::Cant {
                    swap: true,
                    claim: true,
                    link,
                    ..Default::default()
                });
                let looks = Rc::new(Cell::new(0));
                let look = |looks: &Rc<Cell<usize>>| {
                    let (looks, path) = (looks.clone(), path.clone());
                    move |_: &Path| {
                        assert!(within_reach(&path), "link {link}, restart {restart}");
                        looks.set(looks.get() + 1);
                    }
                };
                if restart {
                    let keep = temp_path(&path);
                    let log = record_displacement(&path, &keep).unwrap().unwrap();
                    displace_to(&path, &keep).unwrap();
                    // The program that wrote this is gone.
                    let dead = d.path().join(format!("{DISP}{}-1", u32::MAX));
                    fs::rename(log, &dead).unwrap();
                    drive::AT_FLUSH.set(Some(Box::new(look(&looks))));
                    assert_eq!(
                        restore_displacement(&dead, Some(d.path())),
                        Some(path.clone())
                    );
                } else {
                    drive::AT_FLUSH.set(Some(Box::new(look(&looks))));
                    let seen = Cell::new(0);
                    let changed = swap_by_hand(&tmp, &path, &|_| seen.replace(1) == 0);
                    assert!(matches!(changed, Ok(Replaced::Changed)));
                }
                drive::AT_FLUSH.set(None);
                assert!(looks.get() > 0);
                assert_eq!(fs::read(&path).unwrap(), b"old");
                assert!(
                    !fs::read_dir(d.path())
                        .unwrap()
                        .flatten()
                        .any(|e| { e.path() != path && e.path() != tmp })
                );
            }
        }
    }

    /// Another program still writes into the scene while its words are copied
    /// to the new name.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_move_that_the_original_outruns_leaves_one_scene() {
        let d = tempfile::tempdir().unwrap();
        let (from, to) = (d.path().join("Tide.md"), d.path().join("Wind.md"));
        fs::write(&from, "old").unwrap();
        let _drive = copies_only();
        drive::when_claimed(|to| {
            for e in fs::read_dir(to.parent().unwrap()).unwrap().flatten() {
                if fs::read(e.path()).is_ok_and(|t| t == b"old") {
                    fs::write(e.path(), "old and more").unwrap();
                }
            }
        });
        assert!(publish_new(&from, &to).is_err());
        assert_eq!(fs::read(&from).unwrap(), b"old and more");
        assert!(!to.exists());
        publish_new(&from, &to).unwrap();
        assert_eq!(fs::read(&to).unwrap(), b"old and more");
    }

    #[cfg(target_os = "linux")]
    fn copies_only() -> drive::Back {
        drive::that_cant(drive::Cant {
            swap: true,
            claim: true,
            link: true,
            ..Default::default()
        })
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn r12_a_lost_rename_reply_keeps_the_scene() {
        let d = tempfile::tempdir().unwrap();
        let _drive = copies_only();
        let path = d.path().join("Tide.md");
        let dest = d.path().join("Wind.md");
        fs::write(&path, "old").unwrap();
        drive::fs::LOSE_REPLY.set(true);
        let moved = move_new(&path, &dest);
        assert_eq!(fs::read_to_string(&dest).unwrap(), "old");
        moved.unwrap();
        let tmp = stage(&dest, b"new").unwrap();
        drive::fs::LOSE_REPLY.set(true);
        let Replaced::Kept(old) = swap_by_hand(&tmp, &dest, &|_| true).unwrap() else {
            panic!("no previous version");
        };
        assert_eq!(fs::read(old).unwrap(), b"old");
        assert_eq!(fs::read(dest).unwrap(), b"new");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn r12_a_lost_rename_reply_moves_the_folder_once() {
        let d = tempfile::tempdir().unwrap();
        let _drive = copies_only();
        let from = d.path().join("First");
        let to = d.path().join("Last");
        fs::create_dir(&from).unwrap();
        fs::write(from.join("Wind.md"), "words").unwrap();
        drive::fs::LOSE_REPLY.set(true);
        move_new(&from, &to).unwrap();
        assert_eq!(fs::read(to.join("Wind.md")).unwrap(), b"words");
    }

    /// The drive has room again, but the copy of the new words failed.
    #[cfg(target_os = "linux")]
    #[test]
    fn r7_a_save_that_fails_halfway_puts_the_old_words_back() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("Tide.md");
        fs::write(&path, "The old words.").unwrap();
        let tmp = stage(&path, b"The new words, and more.").unwrap();
        let _drive = copies_only();
        drive::FILL_AT.set(Some(path.clone()));
        assert!(swap_by_hand(&tmp, &path, &|_| true).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "The old words.");
        assert_eq!(
            fs::read_to_string(&tmp).unwrap(),
            "The new words, and more."
        );
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 2, "nothing else");
    }

    /// Somebody else's words that came into the half-written file stay.
    #[cfg(target_os = "linux")]
    #[test]
    fn r7_a_copy_that_fails_never_takes_other_words_away() {
        let d = tempfile::tempdir().unwrap();
        let (from, to) = (d.path().join("from.md"), d.path().join("to.md"));
        fs::write(&from, "Mine, all of it.").unwrap();
        let _drive = copies_only();
        drive::FILL_AT.set(Some(to.clone()));
        drive::when_claimed(|to| {
            let new = to.with_extension("new");
            fs::write(&new, "").unwrap();
            fs::rename(new, to).unwrap();
        });
        assert!(publish_new(&from, &to).is_err());
        assert_eq!(fs::read_to_string(&from).unwrap(), "Mine, all of it.");
        assert_eq!(fs::read_to_string(&to).unwrap(), "", "their file");
    }

    #[test]
    fn r2_fallback_keeps_the_actual_other_save() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("Tide.md");
        fs::write(&path, b"old").unwrap();
        let tmp = stage(&path, b"mine").unwrap();
        let _ = swap_by_hand(&tmp, &path, &|seen| {
            let other = d.path().join("other");
            fs::write(&other, b"theirs").unwrap();
            fs::rename(other, &path).unwrap();
            seen == b"old"
        });
        assert!(
            fs::read_dir(d.path())
                .unwrap()
                .flatten()
                .any(|e| fs::read(e.path()).unwrap() == b"theirs")
        );
    }
}
