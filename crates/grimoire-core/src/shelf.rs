//! Where books are kept, and a book as one file.
//!
//! A book is a folder of plain Markdown files, which is what lets it sync,
//! keep its history and be read without Grimoire. A folder is harder to
//! find, send and put somewhere safe than a file is, so:
//!
//! - new books go in one **books folder** (`~/Documents`)
//!   unless the writer says where;
//! - **a copy** is the whole book as one `.zip`, named for the book and the
//!   day, in `Copies` inside the books folder (or wherever it's asked for);
//! - Grimoire **opens a copy**: it's unpacked into the books folder as a
//!   book of its own, never over anything, and the copy is left as it was;
//! - a book kept somewhere else can be **moved** into the books folder.

use crate::project_files::{self, FileKind};
use anyhow::{Context, Result, bail};
use std::collections::HashSet;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

/// The folder new books go in when nobody says otherwise.
pub fn home() -> PathBuf {
    crate::paths::home().join("Documents")
}

/// Where copies of books are saved, inside the books folder.
pub fn copies_dir(home: &Path) -> PathBuf {
    home.join("Copies")
}

/// The books in the books folder, the one worked on most recently first.
/// (Brought over from another computer, they're found without being told.)
pub fn books_in(home: &Path) -> Vec<PathBuf> {
    crate::book_copy::recover_replacements(home);
    let touched = |root: &Path| {
        [
            root.join(".grimoire/resume.md"),
            project_files::path(root, FileKind::Settings),
            root.join("manuscript"),
        ]
        .iter()
        .filter_map(|p| fs::metadata(p).ok()?.modified().ok())
        .max()
    };
    let mut found: Vec<(Option<std::time::SystemTime>, PathBuf)> = fs::read_dir(home)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
        .filter(|p| is_book(p))
        .map(|p| (touched(&p), p))
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    found.into_iter().map(|(_, p)| p).collect()
}

/// Is this folder a book?
pub fn is_book(p: &Path) -> bool {
    crate::projects_shelf::is_book(p)
}

/// Does this look like a copy of a book: a `.zip` file?
pub fn is_copy(p: &Path) -> bool {
    p.is_file()
        && p.extension()
            .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case("zip"))
}

/// `dir/name`, or `dir/name 2`, `name 3`… when that's taken: something new
/// never lands on something that's there.
pub fn unique(dir: &Path, name: &str) -> PathBuf {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && e.eq_ignore_ascii_case("zip") => {
            (s.to_string(), format!(".{e}"))
        }
        _ => (name.to_string(), String::new()),
    };
    let mut path = dir.join(name);
    let mut n = 2;
    while path.symlink_metadata().is_ok() {
        path = dir.join(format!("{stem} {n}{ext}"));
        n += 1;
    }
    path
}

/// What a book is on disk, in numbers a person can check.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Facts {
    pub files: usize,
    pub bytes: u64,
}

/// Every file and directory of the book, in a steady order, as (path on disk,
/// path inside the book, whether it is a directory). Grimoire's own leftovers that a copy
/// has no use for are left out: temporary files mid-save, and the words
/// recovery is holding (they're in the scenes once they're saved).
fn default_read_dir(dir: &Path) -> io::Result<Vec<io::Result<fs::DirEntry>>> {
    Ok(fs::read_dir(dir)?.collect())
}

#[allow(dead_code)]
fn entries_of(root: &Path) -> Result<Vec<(PathBuf, String, bool)>> {
    entries_of_with(root, &default_read_dir)
}

fn entries_of_with<F>(root: &Path, read_dir: &F) -> Result<Vec<(PathBuf, String, bool)>>
where
    F: Fn(&Path) -> io::Result<Vec<io::Result<fs::DirEntry>>>,
{
    fn walk<F>(
        root: &Path,
        dir: &Path,
        read_dir: &F,
        out: &mut Vec<(PathBuf, String, bool)>,
    ) -> Result<()>
    where
        F: Fn(&Path) -> io::Result<Vec<io::Result<fs::DirEntry>>>,
    {
        let mut entries = Vec::new();
        for item in read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
            let entry = item.with_context(|| format!("reading an entry in {}", dir.display()))?;
            entries.push(entry);
        }
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let path = e.path();
            let rel = path.strip_prefix(root).unwrap_or(&path);
            let inside: Vec<String> = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .collect();
            let name = inside.last().cloned().unwrap_or_default();
            if name.ends_with(".tmp") || name == ".DS_Store" {
                continue;
            }
            if inside.first().map(String::as_str) == Some(".grimoire")
                && inside.get(1).map(String::as_str) == Some("recovery")
            {
                continue;
            }
            // Refuse linked files and folders so outside bytes are never packed
            // into a shared copy.
            let kind = e
                .file_type()
                .with_context(|| format!("checking {}", path.display()))?;
            if kind.is_symlink() {
                bail!(
                    "can't save a copy while {} is a link; replace it with a real file or remove it first",
                    inside.join("/")
                );
            } else if kind.is_dir() {
                out.push((path.clone(), inside.join("/"), true));
                walk(root, &path, read_dir, out)?;
            } else if kind.is_file() {
                // Verify regular-file metadata is readable instead of swallowing errors.
                fs::symlink_metadata(&path)
                    .with_context(|| format!("checking {}", path.display()))?;
                out.push((path, inside.join("/"), false));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(root, root, read_dir, &mut out)?;
    Ok(out)
}

/// How many files the book is and how much room they take.
///
/// Unlike [`entries_of`] (which refuses symlinks for ZIP creation), this
/// inventory skips symlinks so an in-project alias does not make a nonempty
/// project look empty in `grimoire where`.
pub fn facts(root: &Path) -> Facts {
    fn walk_facts(root: &Path, dir: &Path, f: &mut Facts) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let path = e.path();
            let Ok(rel) = path.strip_prefix(root) else {
                continue;
            };
            let inside: Vec<String> = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            if rel == Path::new(SOURCES) || inside.first().map(String::as_str) == Some(".git") {
                continue;
            }
            if inside.first().map(String::as_str) == Some(".grimoire")
                && inside.get(1).map(String::as_str) == Some("recovery")
            {
                continue;
            }
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_symlink() {
                continue;
            } else if kind.is_dir() {
                walk_facts(root, &path, f);
            } else if kind.is_file() {
                f.files += 1;
                f.bytes += fs::symlink_metadata(&path).map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    let mut f = Facts::default();
    walk_facts(root, root, &mut f);
    f
}

/// The room for the project's name in the name of a copy. A date, a number and
/// `.zip` come after it, and some disks take 143 bytes in all.
const NAME_MAX: usize = 110;

/// A name for the book that's safe in a file name anywhere, and still reads
/// as its title.
pub fn file_name_for(title: &str, root: &Path) -> String {
    let name = safe_name(title, root);
    let mut short = crate::names::cut(&name, NAME_MAX);
    if short.len() < name.len()
        && let Some(i) = short.rfind(' ').filter(|i| *i >= NAME_MAX / 2)
    {
        short.truncate(i);
    }
    short.trim_end_matches([' ', '.']).to_string()
}

fn safe_name(title: &str, root: &Path) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let cleaned = cleaned.trim_matches(['.', ' ']).to_string();
    if cleaned.is_empty() {
        root.file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "Project".into())
    } else {
        cleaned
    }
}

/// Save the whole book at `root` as one file in `into`: `<Title> <date>.zip`
/// (a number after it if there's one from today already). Inside is the
/// book's own folder, so unpacking it by hand gives the book back too. The
/// file appears only once it's complete. Returns where it is.
pub fn save_copy(
    root: &Path,
    title: &str,
    into: &Path,
    today: chrono::NaiveDate,
) -> Result<PathBuf> {
    save_copy_with(root, title, into, today, MOST, &default_read_dir)
}

fn save_copy_with<F>(
    root: &Path,
    title: &str,
    into: &Path,
    today: chrono::NaiveDate,
    max_unpacked: u64,
    read_dir: &F,
) -> Result<PathBuf>
where
    F: Fn(&Path) -> io::Result<Vec<io::Result<fs::DirEntry>>>,
{
    use zip::CompressionMethod;
    use zip::write::SimpleFileOptions;

    if !is_book(root) {
        bail!("{} isn't a project", root.display());
    }
    let canon_root =
        fs::canonicalize(root).with_context(|| format!("checking {}", root.display()))?;
    let canon_into = canonical_or_ancestor(into)?;
    if canon_into == canon_root || canon_into.starts_with(&canon_root) {
        bail!(
            "can't save a copy into the project's own folder ({}); move this project outside Copies first",
            into.display()
        );
    }
    fs::create_dir_all(into).with_context(|| format!("creating {}", into.display()))?;
    let name = file_name_for(title, root);
    let name_with_date = format!("{name} {}.zip", today.format("%Y-%m-%d"));
    let folder = root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| name.clone());

    let mut entries = entries_of_with(root, read_dir)?;
    // A portable copy must not claim the original project's Drive folder.
    entries.retain(|(_, inside, _)| {
        !inside.eq_ignore_ascii_case(".grimoire/sync.json")
            && inside != crate::book_copy::MOVED
            && inside != SOURCES
    });
    if entries.len() > MOST_ENTRIES {
        bail!("this project has too many files to save as a single copy (over 100,000)");
    }
    let mut tmp = tempfile::Builder::new()
        .prefix(".copy-")
        .suffix(".tmp")
        .tempfile_in(into)
        .with_context(|| format!("creating a temporary copy in {}", into.display()))?;
    {
        let mut z = zip::ZipWriter::new(io::BufWriter::new(tmp.as_file_mut()));
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        z.set_comment(archive_origin(root)?)?;
        let mut written_total: u64 = 0;
        for (path, inside, directory) in &entries {
            let name = format!("{folder}/{inside}");
            if *directory {
                z.add_directory(name, opts)?;
            } else {
                if let Some(real) = crate::project::icloud_stub_for(path)
                    && !real.exists()
                {
                    bail!("download {} before saving a copy", real.display());
                }
                let file = open_regular_nofollow(path)?;
                let remaining = max_unpacked.saturating_sub(written_total);
                let mut limited = io::Read::take(file, remaining.saturating_add(1));
                z.start_file(name, opts)?;
                let copied = io::copy(&mut limited, &mut z)?;
                written_total = written_total
                    .checked_add(copied)
                    .filter(|&sum| sum <= max_unpacked)
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "this project is too big to save as a single copy (exceeds the {} byte unpacked limit)",
                            max_unpacked
                        )
                    })?;
            }
        }
        z.finish()?.flush()?;
    }
    crate::atomic::flush(tmp.as_file())?;
    // Checked before it's given its name: every entry is in it, and the actual
    // unpacked ZIP total stays within the same budget `open_copy` enforces.
    let mut archive = fs::File::open(tmp.path())
        .ok()
        .and_then(|f| zip::ZipArchive::new(f).ok())
        .ok_or_else(|| anyhow::anyhow!("the copy came out incomplete, so it wasn't kept"))?;
    if archive.len() != entries.len() {
        bail!("the copy came out incomplete, so it wasn't kept");
    }
    let mut unpacked_total: u64 = 0;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .with_context(|| "the copy came out incomplete, so it wasn't kept")?;
        unpacked_total = unpacked_total
            .checked_add(entry.size())
            .filter(|&sum| sum <= max_unpacked)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "this project is too big to save as a single copy (exceeds the {} byte unpacked limit)",
                    max_unpacked
                )
            })?;
    }
    // The temporary name is removed on drop, after the copy is published.
    publish_copy(
        tmp.path(),
        into,
        &name_with_date,
        unique(into, &name_with_date),
    )
}

fn canonical_or_ancestor(path: &Path) -> Result<PathBuf> {
    let mut cur =
        std::path::absolute(path).with_context(|| format!("checking {}", path.display()))?;
    let mut suffix = Vec::new();
    while !cur.exists() {
        let Some(name) = cur.file_name() else {
            break;
        };
        suffix.push(name.to_os_string());
        if !cur.pop() {
            break;
        }
    }
    let mut base = if cur.exists() {
        fs::canonicalize(&cur).with_context(|| format!("checking {}", cur.display()))?
    } else {
        cur
    };
    for part in suffix.into_iter().rev() {
        base.push(part);
    }
    Ok(base)
}

fn open_regular_nofollow(path: &Path) -> Result<fs::File> {
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
            .with_context(|| format!("reading {}", path.display()))?
    };
    #[cfg(not(unix))]
    let file = {
        let meta =
            fs::symlink_metadata(path).with_context(|| format!("checking {}", path.display()))?;
        if meta.file_type().is_symlink() {
            bail!("can't read {} because it is a link", path.display());
        }
        fs::File::open(path).with_context(|| format!("reading {}", path.display()))?
    };
    let meta = file
        .metadata()
        .with_context(|| format!("checking {}", path.display()))?;
    if !meta.is_file() {
        bail!(
            "can't pack {} because it isn't a regular file",
            path.display()
        );
    }
    Ok(file)
}

fn publish_copy(tmp: &Path, into: &Path, name: &str, mut dest: PathBuf) -> Result<PathBuf> {
    loop {
        match crate::atomic::publish_new(tmp, &dest) {
            Ok(()) => {
                crate::atomic::sync_parent(&dest);
                return Ok(dest);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => dest = unique(into, name),
            Err(e) => return Err(e).with_context(|| format!("naming {}", dest.display())),
        }
    }
}

// Identify the local source without putting the writer's home path in a shared ZIP.
fn archive_origin(root: &Path) -> Result<String> {
    let root = fs::canonicalize(root)?;
    let fp = crate::sync::Fingerprint::of_bytes(root.as_os_str().as_encoded_bytes());
    Ok(format!("Grimoire source 1 {:016x}", fp.hash))
}

const SOURCES: &str = ".grimoire/copy-sources";
const SOURCE_LIMIT: u64 = 65_536;

fn sources(root: &Path) -> Result<String> {
    let path = root.join(SOURCES);
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Ok(m) if m.is_file() && m.len() < SOURCE_LIMIT => {
            let lines = fs::read_to_string(path)?;
            if lines.lines().all(|s| {
                s.strip_prefix("Grimoire source 1 ").is_some_and(|hash| {
                    hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit())
                })
            }) {
                Ok(lines)
            } else {
                bail!("Unrecognized copy record")
            }
        }
        _ => bail!("Can't read the record of copies"),
    }
}

/// The newest copy of this book in `dir`, if there is one: its file and
/// when it was made.
pub fn newest_copy(
    dir: &Path,
    title: &str,
    root: &Path,
) -> Option<(PathBuf, std::time::SystemTime)> {
    let origin = archive_origin(root).ok()?;
    let earlier = sources(root).unwrap_or_default();
    // Copies from before the name was kept short have all of it.
    let leads = [file_name_for(title, root), safe_name(title, root)];
    // `Ash 2026-10-01.zip`, `Ash 2026-10-01 2.ZIP`
    let is_copy = |name: &str, lead: &str| {
        let dated = name
            .strip_prefix(lead)
            .and_then(|n| n.strip_prefix(' '))
            .and_then(|n| n.rsplit_once('.'))
            .filter(|(_, ext)| ext.eq_ignore_ascii_case("zip"));
        dated.is_some_and(|(dated, _)| {
            let (date, number) = dated.split_once(' ').unwrap_or((dated, "1"));
            chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok()
                && number.parse::<u64>().is_ok()
        })
    };
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            leads.iter().any(|lead| is_copy(n.as_str(), lead.as_str()))
        })
        .filter_map(|e| {
            let zip = zip::ZipArchive::new(fs::File::open(e.path()).ok()?).ok()?;
            // One from before WrOS wrote where a copy is from has nothing there.
            (zip.comment().is_empty()
                || zip.comment() == origin.as_bytes()
                || earlier.lines().any(|s| s.as_bytes() == zip.comment()))
            .then_some((e.path(), e.metadata().ok()?.modified().ok()?))
        })
        .max_by_key(|(_, when)| *when)
}

/// The most a copy may unpack to. A book of a million words is a few
/// megabytes; this is only here so a file that isn't a project can't fill a disk.
const MOST: u64 = 4 * 1024 * 1024 * 1024;

/// The most files and folders a copy may hold, the same as a backup or Drive sync.
const MOST_ENTRIES: usize = 100_000;

/// Whether these are more than `most` files and folders below `top`, with the folders that are only
/// implied. It stops there: a few long paths can imply far more folders than fit in memory.
fn too_many<'a>(paths: impl Iterator<Item = &'a Path>, top: &Path, most: usize) -> bool {
    // Each is known by its own name and the number of the folder it is in. Its whole path would be
    // read again at every level, which takes minutes for a deep enough one.
    let mut all = std::collections::HashMap::new();
    for path in paths.filter_map(|path| path.strip_prefix(top).ok()) {
        let mut folder = 0;
        for name in path {
            let next = all.len() + 1;
            folder = *all.entry((folder, name)).or_insert(next);
            if all.len() > most {
                return true;
            }
        }
    }
    false
}

/// Open a copy: unpack the book in `copy` into `home` as a book of its own,
/// under its own folder name (numbered if that's taken). Nothing already
/// there is touched, and the copy stays as it was. Returns the new book.
pub fn open_copy(copy: &Path, home: &Path) -> Result<PathBuf> {
    let not_ours = || {
        format!(
            "{} isn't a copy of a Grimoire project",
            copy.file_name().unwrap_or_default().to_string_lossy()
        )
    };
    let file = fs::File::open(copy).with_context(|| format!("opening {}", copy.display()))?;
    let mut z = zip::ZipArchive::new(&file).with_context(not_ours)?;
    reject_duplicate_names(&file, z.central_directory_start())?;
    // The project's own folder can have an entry too. What is in it is counted below.
    if z.len() > MOST_ENTRIES + 1 {
        bail!("{}: it holds far too many files", not_ours());
    }

    // Every entry, by a path that can't climb out of where it's put.
    let mut entries = Vec::new();
    let mut total: u64 = 0;
    for i in 0..z.len() {
        let e = z.by_index(i)?;
        let Some(path) = e.enclosed_name() else {
            bail!(
                "{}: it holds an entry that would land outside the project",
                not_ours()
            );
        };
        if path.as_os_str().is_empty()
            || path
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
        {
            bail!(
                "{}: it holds an entry that would land outside the project",
                not_ours()
            );
        }
        total = total.saturating_add(e.size());
        if total > MOST {
            bail!("{}: it's far too big to be a project", not_ours());
        }
        entries.push((path, e.is_dir(), e.name()?.into_owned()));
    }
    let top = copy_root(&entries).with_context(not_ours)?;
    // A copy made elsewhere can leave out the folders its files are in. They count all the same, or
    // the project could be opened and never saved as a copy again.
    let manuscript = top.join("manuscript"); // made below if it isn't there
    let paths = entries.iter().map(|(path, ..)| path).chain([&manuscript]);
    if too_many(paths.map(PathBuf::as_path), &top, MOST_ENTRIES) {
        bail!("{}: it holds far too many files", not_ours());
    }
    let name = match top.file_name() {
        Some(n) => n.to_string_lossy().to_string(),
        None => copy
            .file_stem()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "Project".into()),
    };
    fs::create_dir_all(home).with_context(|| format!("creating {}", home.display()))?;
    // Unpack beside the destination so a failed extraction leaves no half-project.
    let staging = tempfile::Builder::new()
        .prefix(".opening-")
        .tempdir_in(home)?;
    for (i, (path, directory, name)) in entries.iter().enumerate() {
        let Ok(rel) = path.strip_prefix(&top) else {
            continue;
        };
        if rel
            .parent()
            .is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(".grimoire"))
            && rel
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("sync.json"))
        {
            continue;
        }
        let to = staging.path().join(rel);
        if *directory {
            fs::create_dir_all(&to)?;
            continue;
        }
        if let Some(dir) = to.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&to)
            .with_context(|| {
                if let Some((_, _, first)) = entries[..i].iter().find(|(path, directory, _)| {
                    !directory
                        && path
                            .strip_prefix(&top)
                            .is_ok_and(|rel| same_location(&staging.path().join(rel), &to))
                }) {
                    return format!(
                        "copy entries {first:?} and {name:?} would write the same file"
                    );
                }
                format!("writing {}", to.display())
            })?;
        // The sizes added up above are only what the file says. Hold it to them.
        let entry = z.by_index(i)?;
        let size = entry.size();
        match io::copy(
            &mut io::Read::take(entry, size.saturating_add(1)),
            &mut file,
        ) {
            Ok(read) if read > size => bail!("{}: {name:?} is larger than it says", not_ours()),
            // The zip library looks too, and says this for a damaged entry as well.
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                bail!("{}: {name:?} is damaged or larger than it says", not_ours())
            }
            read => read?,
        };
        crate::atomic::flush(&file)?;
    }
    // A hand-made archive can identify an empty project by its settings alone.
    fs::create_dir_all(staging.path().join("manuscript"))?;
    if !is_book(staging.path()) {
        bail!(not_ours());
    }
    publish_project(staging.path(), home, &name)
}

/// ZipArchive indexes entries by raw name, so check the central directory
/// before extraction for repeated names that the index would hide.
fn reject_duplicate_names(mut file: &fs::File, start: u64) -> Result<()> {
    file.seek(SeekFrom::Start(start))?;
    let mut names = HashSet::new();
    let mut header = [0; 46]; // Fixed part of a ZIP central directory file header.
    loop {
        file.read_exact(&mut header[..4])?;
        if &header[..4] != b"PK\x01\x02" {
            return Ok(());
        }
        file.read_exact(&mut header[4..])?;
        let length = |i| u16::from_le_bytes([header[i], header[i + 1]]);
        let mut name = vec![0; usize::from(length(28))];
        file.read_exact(&mut name)?;
        if names.contains(&name) {
            let name = String::from_utf8_lossy(&name);
            bail!("copy entries {name:?} and {name:?} would write the same file");
        }
        names.insert(name);
        file.seek(SeekFrom::Current(
            i64::from(length(30)) + i64::from(length(32)),
        ))?;
    }
}

/// Prefer a project at the archive's top, then a folder with its own manuscript.
/// A wrapper named "manuscript" can itself have a child "manuscript".
fn copy_root(entries: &[(PathBuf, bool, String)]) -> Option<PathBuf> {
    let settings = |name: &std::ffi::OsStr| {
        name == FileKind::Settings.name() || name == FileKind::Settings.legacy()
    };
    let mut top_settings = false;
    let mut top_manuscript = false;
    let mut only_manuscript = true;
    let mut nested_settings = None;
    let mut nested_manuscript = None;
    for (path, dir, _) in entries {
        let mut parts = path.iter();
        let Some(first) = parts.next() else {
            continue;
        };
        let second = parts.next();
        let third = parts.next();
        top_settings |= !dir && second.is_none() && settings(first);
        only_manuscript &= first == "manuscript";
        top_manuscript |= first == "manuscript" && (*dir || second.is_some());
        if let Some(second) = second {
            if !dir && third.is_none() && settings(second) {
                nested_settings.get_or_insert(first);
            }
            if second == "manuscript" && (*dir || third.is_some()) {
                nested_manuscript.get_or_insert(first);
            }
        }
    }
    let wrapped = nested_manuscript.or(nested_settings);
    let wrapper_named_manuscript = only_manuscript && wrapped.is_some_and(|p| p == "manuscript");
    if top_settings || (top_manuscript && !wrapper_named_manuscript) {
        Some(PathBuf::new())
    } else {
        wrapped.map(PathBuf::from)
    }
}

fn same_location(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (a.metadata(), b.metadata()) {
            (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        match (a.canonicalize(), b.canonicalize()) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
    }
}

fn publish_project(from: &Path, home: &Path, name: &str) -> Result<PathBuf> {
    publish_project_with(from, home, name, &mut |_, _| Ok(()))
}

fn publish_project_with(
    from: &Path,
    home: &Path,
    name: &str,
    prepare: &mut dyn FnMut(&Path, &Path) -> Result<()>,
) -> Result<PathBuf> {
    loop {
        let dest = unique(home, name);
        crate::projects_shelf::check_project_destination(&dest)?;
        prepare(from, &dest)?;
        match crate::book_copy::rename_new(from, &dest) {
            Ok(()) => return Ok(dest),
            // Another open (or move) claimed this name after unique().
            Err(_) if dest.symlink_metadata().is_ok() => {}
            Err(e) => return Err(e),
        }
    }
}

/// Move the book at `root` into `home`, under the same folder name
/// (numbered if that's taken). One rename: the book is in one place or the
/// other, never half in both. A book on another disk can't be moved that
/// way and is left where it is; a copy opened in the books folder does it
/// instead. Returns where the book is now.
pub fn move_to(root: &Path, home: &Path) -> Result<PathBuf> {
    move_to_with(root, home, |_, _| Ok(()))
}

/// Record the intended move before the rename. A concurrent claimant may
/// force another destination, in which case the new one is recorded first.
pub fn move_to_with(
    root: &Path,
    home: &Path,
    mut prepare: impl FnMut(&Path, &Path) -> Result<()>,
) -> Result<PathBuf> {
    if !is_book(root) {
        bail!("{} isn't a project", root.display());
    }
    let here = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    fs::create_dir_all(home).with_context(|| format!("creating {}", home.display()))?;
    let home_real = fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    if here.parent() == Some(home_real.as_path()) {
        bail!("it's already in your projects folder");
    }
    if home_real.starts_with(&here) {
        bail!("the projects folder is inside this project, so it can't move there");
    }
    let name = here
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .context("this project's folder has no name")?;
    let dir = here.join(".grimoire");
    if !dir.try_exists()? {
        fs::create_dir(&dir)?;
    }
    if !dir.symlink_metadata()?.is_dir() {
        bail!("The project settings folder is a link or a file.");
    }
    let mut earlier = sources(&here)?;
    let origin = archive_origin(&here)?;
    if !earlier.lines().any(|line| line == origin) {
        if !earlier.is_empty() && !earlier.ends_with('\n') {
            earlier.push('\n');
        }
        earlier.push_str(&format!("{origin}\n"));
        anyhow::ensure!(
            (earlier.len() as u64) < SOURCE_LIMIT,
            "The record of copies is full."
        );
        crate::atomic::write_private(&here.join(SOURCES), earlier.as_bytes())?;
    }
    publish_project_with(&here, &home_real, &name, &mut prepare).map_err(|e| {
        anyhow::anyhow!(
            "it couldn't be moved in one step ({e}), so it's left where it is. \
             Save a copy and open the copy instead: that puts it in your projects folder"
        )
    })
}

#[cfg(test)]
#[test]
fn r6_a_move_leaves_the_source_record_intact_at_its_limit() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    fs::create_dir_all(root.join("manuscript")).unwrap();
    fs::write(root.join("manuscript/01.md"), "A map.").unwrap();
    fs::create_dir(root.join(".grimoire")).unwrap();
    let text: String = (0..1872)
        .map(|n| format!("Grimoire source 1 {n:016x}\n"))
        .collect();
    let home = dir.path().join("shelf");
    fs::write(root.join(SOURCES), &text).unwrap();
    assert!(move_to(&root, &home).is_err());
    assert_eq!(sources(&root).unwrap(), text);
    assert_eq!(fs::read_dir(home).unwrap().count(), 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder that goes when the test ends, however it ends.
    struct Tmp(tempfile::TempDir);

    impl std::ops::Deref for Tmp {
        type Target = Path;

        fn deref(&self) -> &Path {
            self.0.path()
        }
    }

    fn tmp(tag: &str) -> Tmp {
        let name = format!("grimoire-shelf-{tag}-");
        Tmp(tempfile::Builder::new().prefix(&name).tempdir().unwrap())
    }

    fn book(dir: &Path, name: &str) -> PathBuf {
        let root = dir.join(name);
        let ch = root.join("manuscript/01-Act-One/01-Chapter-One");
        fs::create_dir_all(&ch).unwrap();
        fs::write(root.join("novel.toml"), "title = \"Ash & Ember: A Tale\"\n").unwrap();
        fs::write(
            ch.join("01-Gravel.md"),
            "---\ntitle: Gravel\n---\n\nThe rain came sideways.\n",
        )
        .unwrap();
        fs::create_dir_all(root.join("characters")).unwrap();
        fs::write(
            root.join("characters/01-Wren.md"),
            "Wren keeps the ledgers.\n",
        )
        .unwrap();
        fs::create_dir_all(root.join(".grimoire/recovery")).unwrap();
        fs::write(root.join(".grimoire/recovery/held.md"), "unsaved").unwrap();
        fs::write(root.join(".grimoire/book-id"), "abc123\n").unwrap();
        root
    }

    fn day() -> chrono::NaiveDate {
        chrono::NaiveDate::from_ymd_opt(2026, 11, 16).unwrap()
    }

    #[test]
    fn r3_origin_newline() {
        let d = tempfile::tempdir().unwrap();
        let root = book(d.path(), "Waves");
        let moved = move_to(&root, &d.path().join("first")).unwrap();
        let at = moved.join(SOURCES);
        fs::write(&at, sources(&moved).unwrap().trim_end()).unwrap();
        let again = move_to(&moved, &d.path().join("second")).unwrap();
        assert_eq!(sources(&again).unwrap().lines().count(), 2);
    }

    #[test]
    fn folders_a_copy_only_implies_count_too() {
        let paths = [
            "Book/project.toml",
            "Book/manuscript/ch-1/scene.md",
            "Book/manuscript/ch-1/other.md",
            "Book/manuscript/ch-2/scene.md",
            "Elsewhere/file",
        ];
        let paths = || paths.iter().map(Path::new);
        for (top, count) in [("Book", 7), ("", 10)] {
            assert!(!too_many(paths(), Path::new(top), count));
            assert!(too_many(paths(), Path::new(top), count - 1));
        }
        // It doesn't count on once there are too many.
        let deep = PathBuf::from("a/".repeat(30_000));
        let mut seen = 0;
        let hostile = std::iter::repeat_with(|| {
            seen += 1;
            deep.as_path()
        });
        assert!(too_many(hostile, Path::new(""), 100));
        assert_eq!(seen, 1);
        // Nor does one deep path take long.
        let start = std::time::Instant::now();
        assert!(!too_many(
            [deep.as_path()].into_iter(),
            Path::new(""),
            30_000
        ));
        assert!(start.elapsed() < std::time::Duration::from_secs(3));
    }

    #[test]
    fn shelf_home_is_wros_projects_folder() {
        assert_eq!(home(), crate::paths::home().join("Documents"));
    }

    #[test]
    fn zip_copy_of_project_toml_project_opens_as_project() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("Documents");
        let root = book(&home, "Ash and Ember");
        let settings = root.join("project.toml");
        fs::rename(root.join("novel.toml"), &settings).unwrap();
        assert!(is_book(&root));
        assert_eq!(books_in(&home), vec![root.clone()]);
        assert_eq!(facts(&root).files, 4);
        let sync = ".grimoire/sync.json";
        fs::write(root.join(sync), "original Drive identity").unwrap();

        let copy = save_copy(&root, "Ash", &copies_dir(&home), day()).unwrap();
        let opened = open_copy(&copy, &home).unwrap();
        assert!(is_book(&opened));
        assert_eq!(
            fs::read_to_string(project_files::path(&opened, FileKind::Settings)).unwrap(),
            fs::read_to_string(settings).unwrap(),
        );
        assert!(!opened.join("novel.toml").exists());
        assert!(!opened.join(sync).exists());
        assert!(root.join(sync).exists());
    }

    /// An old project stays where it was when it moves to the new format, with
    /// a note that says so. A copy of it hasn't moved anywhere.
    #[test]
    fn a_copy_of_a_project_that_moved_is_an_ordinary_project() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("Documents");
        let root = book(&home, "Ash");
        let note = ".grimoire/moved-to-new-format.json";
        fs::write(root.join(note), "{}").unwrap();
        let copy = save_copy(&root, "Ash", &copies_dir(&home), day()).unwrap();
        let opened = open_copy(&copy, &home).unwrap();
        assert!(is_book(&opened));
        assert!(!opened.join(note).exists());
        let brought = home.join("Brought");
        let stop = std::sync::atomic::AtomicBool::new(false);
        crate::book_copy::copy_book_without_sync_identity(&root, &brought, &stop, &mut |_| {})
            .unwrap();
        assert!(is_book(&brought));
        assert!(!brought.join(note).exists());
        assert!(root.join(note).exists());
    }

    #[test]
    fn two_copies_same_day_are_two_files() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("Documents");
        let root = book(&home, "Grimoire");
        book(&home, "Another Project");
        let copies = copies_dir(&home);
        let first = save_copy(&root, "Ash", &copies, day()).unwrap();
        let second = save_copy(&root, "Ash", &copies, day()).unwrap();
        assert_eq!(first, copies.join("Ash 2026-11-16.zip"));
        assert_eq!(second, copies.join("Ash 2026-11-16 2.zip"));
        assert!(first.is_file() && second.is_file());
        assert_eq!(fs::read_dir(&copies).unwrap().count(), 2);
        let archive = zip::ZipArchive::new(fs::File::open(second).unwrap()).unwrap();
        assert!(!archive.is_empty());
        assert!(
            archive
                .file_names()
                .all(|name| name.unwrap().starts_with("Grimoire/"))
        );
    }

    #[test]
    fn open_copy_never_replaces_existing_folder() {
        let d = tempfile::tempdir().unwrap();
        let root = book(d.path(), "Ash and Ember");
        let home = d.path().join("Documents");
        let copy = save_copy(&root, "Ash", &copies_dir(&home), day()).unwrap();
        let existing = home.join("Ash and Ember");
        fs::create_dir(&existing).unwrap();
        assert_eq!(
            open_copy(&copy, &home).unwrap(),
            home.join("Ash and Ember 2")
        );
        assert_eq!(fs::read_dir(&existing).unwrap().count(), 0);
        assert!(copy.is_file());
    }

    #[test]
    fn open_copy_holds_an_entry_to_the_size_it_claims() {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("copy.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&copy).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("project.toml", opts).unwrap();
        zip.start_file("manuscript/one.md", opts).unwrap();
        let written = 3 * 1024 * 1024u32;
        io::copy(
            &mut io::Read::take(io::repeat(b'a'), written.into()),
            &mut zip,
        )
        .unwrap();
        zip.finish().unwrap();
        let home = dir.path().join("home");
        assert!(open_copy(&copy, &home).is_ok());

        // Say one byte wherever the real size is written.
        let mut bytes = fs::read(&copy).unwrap();
        let at: Vec<_> = (0..bytes.len() - 4)
            .filter(|&i| bytes[i..i + 4] == written.to_le_bytes())
            .collect();
        assert!(!at.is_empty());
        for i in at {
            bytes[i..i + 4].copy_from_slice(&1u32.to_le_bytes());
        }
        fs::write(&copy, bytes).unwrap();
        let home = dir.path().join("second");
        let err = format!("{:#}", open_copy(&copy, &home).unwrap_err());
        assert!(err.contains("larger than it says"), "{err}");
        assert_eq!(fs::read_dir(&home).unwrap().count(), 0);
    }

    #[test]
    fn open_copy_refuses_two_entries_for_one_file() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("Documents");
        let copy = d.path().join("Ash.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&copy).unwrap());
        // ZIP 8.6 requires distinct raw names. These both name the same file
        // after path normalization, even on a case-sensitive filesystem.
        let first = "manuscript/01-Dawn.md";
        let second = "manuscript//01-Dawn.md";
        for (name, body) in [(first, b"Dawn"), (second, b"dawn")] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(body).unwrap();
        }
        zip.finish().unwrap();

        let error = open_copy(&copy, &home).unwrap_err().to_string();
        assert!(error.contains(first) && error.contains(second), "{error}");
        assert_eq!(fs::read_dir(&home).unwrap().count(), 0);

        // Write distinct spellings, then give the second entry the exact same
        // name in both ZIP headers. ZipWriter rejects raw duplicates itself.
        let second = "manuscript/01-dawn.md";
        let mut zip = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        for name in [first, second] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"draft").unwrap();
        }
        let mut bytes = zip.finish().unwrap().into_inner();
        let offsets: Vec<_> = bytes
            .windows(second.len())
            .enumerate()
            .filter_map(|(i, name)| (name == second.as_bytes()).then_some(i))
            .collect();
        assert_eq!(offsets.len(), 2);
        for i in offsets {
            bytes[i..i + first.len()].copy_from_slice(first.as_bytes());
        }
        fs::write(&copy, bytes).unwrap();
        let error = open_copy(&copy, &home).unwrap_err().to_string();
        assert_eq!(error.matches(first).count(), 2, "{error}");
        assert_eq!(fs::read_dir(home).unwrap().count(), 0);
    }

    #[test]
    fn copy_publish_never_replaces_an_existing_copy() {
        let d = tempfile::tempdir().unwrap();
        let copies = copies_dir(&d.path().join("Documents"));
        fs::create_dir_all(&copies).unwrap();
        let name = "Ash 2026-11-16.zip";
        let dest = unique(&copies, name);
        let tmp = copies.join(".copy.tmp");
        fs::write(&tmp, "new copy").unwrap();
        // A second writer claims the name once the first has chosen it.
        fs::write(&dest, "existing copy").unwrap();
        let published = publish_copy(&tmp, &copies, name, dest.clone()).unwrap();
        assert_eq!(published, copies.join("Ash 2026-11-16 2.zip"));
        assert_eq!(fs::read_to_string(dest).unwrap(), "existing copy");
        assert_eq!(fs::read_to_string(published).unwrap(), "new copy");
    }

    #[test]
    fn copy_round_trip_with_empty_manuscript_and_a_folder_named_manuscript() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("manuscript");
        let home = d.path().join("Documents");
        fs::create_dir_all(root.join("manuscript")).unwrap();
        fs::write(root.join("project.toml"), "title = \"Ash\"\n").unwrap();
        let copy = save_copy(&root, "Ash", &copies_dir(&home), day()).unwrap();
        let opened = open_copy(&copy, &home).unwrap();
        assert_eq!(opened, home.join("manuscript"));
        assert_eq!(fs::read_dir(opened.join("manuscript")).unwrap().count(), 0);
        assert!(opened.join("project.toml").is_file());
        assert!(!opened.join("manuscript/project.toml").exists());

        let hand = d.path().join("settings-only.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&hand).unwrap());
        zip.start_file("project.toml", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"title = \"Blank\"\n").unwrap();
        zip.finish().unwrap();
        let opened = open_copy(&hand, &home).unwrap();
        assert_eq!(opened, home.join("settings-only"));
        assert!(is_book(&opened));
    }

    #[test]
    fn a_copy_refuses_a_scene_that_is_still_online() {
        let d = tmp("online-stub");
        let root = book(&d, "book");
        fs::write(root.join("manuscript/.Scene.md.icloud"), "stub").unwrap();
        let error = save_copy(&root, "Book", &d.join("backups"), day()).unwrap_err();
        assert!(error.to_string().contains("Scene.md"), "{error}");
    }

    /// A copy has a whole project in it, so only its writer may read it.
    #[cfg(unix)]
    #[test]
    fn a_copy_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("private");
        let copy = save_copy(&book(&d, "Ash"), "Ash", &d.join("copies"), day()).unwrap();
        let mode = fs::metadata(copy).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn review_backup_size_policy_is_symmetric() {
        let d = tmp("size-policy");
        let root = book(&d, "Novel");
        let dest = d.join("Copies");
        assert!(save_copy_with(&root, "Novel", &dest, day(), 8, &default_read_dir).is_err());
        assert_eq!(fs::read_dir(dest).unwrap().count(), 0);
    }

    #[test]
    fn review_empty_book_archive_round_trips() {
        let d = tmp("empty-book");
        let root = d.join("Novel");
        fs::create_dir_all(root.join("manuscript/01-Act-One/01-Chapter-One")).unwrap();
        let copy = save_copy(&root, "Novel", &d.join("backups"), day()).unwrap();
        let restored = open_copy(&copy, &d.join("open")).unwrap();
        assert!(
            restored
                .join("manuscript/01-Act-One/01-Chapter-One")
                .is_dir()
        );
    }

    #[test]
    fn review_parallel_copies_never_replace_an_archive() {
        let d = tmp("parallel-archives");
        let root = book(&d, "Novel");
        let out = d.join("Copies");
        let barrier = std::sync::Barrier::new(6);
        std::thread::scope(|scope| {
            let jobs: Vec<_> = (0..6)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        save_copy(&root, "Novel", &out, day()).unwrap()
                    })
                })
                .collect();
            let names: std::collections::HashSet<_> =
                jobs.into_iter().map(|j| j.join().unwrap()).collect();
            assert_eq!(names.len(), 6);
        });
    }

    #[test]
    fn review_latest_copy_belongs_to_this_book() {
        let d = tmp("archive-identity");
        let root = book(&d, "Novel");
        let other = book(&d, "Other");
        let out = d.join("Copies");
        save_copy(&other, "Novel Part Two", &out, day()).unwrap();
        assert!(newest_copy(&out, "Novel", &root).is_none());
        save_copy(&other, "Novel", &out, day()).unwrap();
        assert!(newest_copy(&out, "Novel", &root).is_none());
        let own = save_copy(&root, "Novel", &out, day()).unwrap();
        assert_eq!(newest_copy(&out, "Novel", &root).unwrap().0, own);
        // One that an older WrOS made doesn't say where it's from.
        let older = tmp("archive-of-old");
        let old = older.join("Novel 2026-10-01.zip");
        zip::ZipWriter::new(fs::File::create(&old).unwrap())
            .finish()
            .unwrap();
        let found = newest_copy(old.parent().unwrap(), "Novel", &root);
        assert_eq!(found.unwrap().0, old);
    }

    /// An empty archive called `name`, as an older WrOS or another program can leave one.
    fn older_copy(dir: &Path, name: &str) -> PathBuf {
        let copy = dir.join(name);
        zip::ZipWriter::new(fs::File::create(&copy).unwrap())
            .finish()
            .unwrap();
        copy
    }

    #[test]
    fn r2_a_copy_follows_a_move() {
        let d = tempfile::tempdir().unwrap();
        let root = book(d.path(), "Tide");
        let copies = d.path().join("copies");
        fs::create_dir(&copies).unwrap();
        let zip = save_copy(
            &root,
            "Tide",
            &copies,
            chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
        )
        .unwrap();
        let moved = move_to(&root, &d.path().join("shelf")).unwrap();
        assert_eq!(newest_copy(&copies, "Tide", &moved).map(|c| c.0), Some(zip));
    }

    #[test]
    fn the_newest_copy_can_end_in_capitals() {
        let d = tempfile::tempdir().unwrap();
        let root = book(d.path(), "Novel");
        let copy = older_copy(d.path(), "Ash 2026-10-01.ZIP");
        let found = newest_copy(d.path(), "Ash", &root).map(|(p, _)| p);
        assert_eq!(found, Some(copy));
    }

    #[test]
    fn the_newest_copy_is_found_by_the_whole_of_a_long_title() {
        let d = tempfile::tempdir().unwrap();
        let root = book(d.path(), "Novel");
        let title = format!("{} {}", "A".repeat(60), "B".repeat(59));
        assert_eq!(file_name_for(&title, &root), "A".repeat(60));
        let copy = older_copy(d.path(), &format!("{title} 2026-10-01.zip"));
        let found = newest_copy(d.path(), &title, &root).map(|(p, _)| p);
        assert_eq!(found, Some(copy));
    }

    #[test]
    fn review_backup_rejects_descendants() {
        let d = tmp("nested-backup");
        let root = book(&d, "Novel");
        assert!(save_copy(&root, "Novel", &root.join("Copies"), day()).is_err());
    }

    #[test]
    fn a_book_with_a_very_long_title_can_be_copied() {
        let d = tmp("long-title");
        let root = book(&d, "Long");
        for title in ["The Long Way Home ".repeat(30), "長い道".repeat(120)] {
            let copy = save_copy(&root, &title, &d.join("copies"), day()).unwrap();
            let newest = newest_copy(&d.join("copies"), &title, &root).map(|(p, _)| p);
            assert_eq!(newest, Some(copy));
        }
    }

    /// A book's folder can have the same name as the folder in it that holds
    /// the scenes. The copy still opens as the book it was.
    #[test]
    fn a_book_in_a_folder_called_manuscript_opens_as_it_was() {
        let d = tmp("called-manuscript");
        let root = book(&d, "manuscript");
        let copy = save_copy(&root, "Ash", &d.join("copies"), day()).unwrap();
        let home = d.join("Documents");
        let opened = open_copy(&copy, &home).unwrap();
        assert_eq!(
            entries_of(&opened).unwrap().len(),
            entries_of(&root).unwrap().len()
        );
        assert_eq!(opened, home.join("manuscript"));
        for (was, inside, _) in entries_of(&root).unwrap() {
            let now = opened.join(&inside);
            assert_eq!(now.is_dir(), was.is_dir(), "{inside}");
            assert_eq!(fs::read(&now).ok(), fs::read(&was).ok(), "{inside}");
        }
    }

    /// The inside of a book zipped by hand can have an act called
    /// `manuscript`. That one isn't the book.
    #[test]
    fn an_act_called_manuscript_is_not_taken_for_the_book() {
        let d = tmp("act-manuscript");
        let hand = d.join("My Novel.zip");
        let mut z = zip::ZipWriter::new(fs::File::create(&hand).unwrap());
        for (name, text) in [
            ("manuscript/manuscript/01-Scene.md", "Once."),
            ("novel.toml", "title = \"My Novel\"\n"),
        ] {
            z.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(text.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        let opened = open_copy(&hand, &d.join("home")).unwrap();
        assert!(opened.join("manuscript/manuscript/01-Scene.md").is_file());
        assert!(opened.join("novel.toml").is_file());
    }

    #[test]
    fn a_copy_is_one_file_and_opens_as_the_same_book() {
        let d = tmp("round");
        let root = book(&d, "Ash and Ember");
        let home = d.join("Documents");
        let copy = save_copy(&root, "Ash & Ember: A Tale", &copies_dir(&home), day()).unwrap();
        // Named for the book and the day, with nothing a file name can't hold.
        assert_eq!(
            copy.file_name().unwrap().to_string_lossy(),
            "Ash & Ember A Tale 2026-11-16.zip"
        );
        assert!(is_copy(&copy));
        // No temporary file is left beside it.
        assert_eq!(fs::read_dir(copies_dir(&home)).unwrap().count(), 1);

        let opened = open_copy(&copy, &home).unwrap();
        assert_eq!(opened, home.join("Ash and Ember"));
        assert!(is_book(&opened));
        let scene = "manuscript/01-Act-One/01-Chapter-One/01-Gravel.md";
        assert_eq!(
            fs::read_to_string(opened.join(scene)).unwrap(),
            fs::read_to_string(root.join(scene)).unwrap()
        );
        assert!(opened.join("characters/01-Wren.md").is_file());
        assert!(
            opened.join(".grimoire/book-id").is_file(),
            "its history id comes too"
        );
        assert!(
            !opened.join(".grimoire/recovery").exists(),
            "words held for recovery aren't part of a copy"
        );
        // The copy is still there, and the original is untouched.
        assert!(copy.is_file() && root.join(scene).is_file());
    }

    #[test]
    fn nothing_is_ever_written_over() {
        let d = tmp("unique");
        let root = book(&d, "Ash and Ember");
        let home = d.join("Documents");
        let first = save_copy(&root, "Ash", &copies_dir(&home), day()).unwrap();
        let second = save_copy(&root, "Ash", &copies_dir(&home), day()).unwrap();
        assert_ne!(first, second);
        assert_eq!(
            second.file_name().unwrap().to_string_lossy(),
            "Ash 2026-11-16 2.zip"
        );
        // Opened twice: two books, the second numbered.
        let a = open_copy(&first, &home).unwrap();
        fs::write(a.join("novel.toml"), "title = \"changed\"\n").unwrap();
        let b = open_copy(&first, &home).unwrap();
        assert_eq!(b, home.join("Ash and Ember 2"));
        assert_eq!(
            fs::read_to_string(a.join("novel.toml")).unwrap(),
            "title = \"changed\"\n"
        );
        // The newest copy is found by the book's name.
        assert_eq!(
            newest_copy(&copies_dir(&home), "Ash", &root).map(|c| c.0.is_file()),
            Some(true)
        );
        assert!(newest_copy(&copies_dir(&home), "Another Book", &root).is_none());
    }

    #[test]
    fn a_zip_that_is_not_a_book_is_refused_and_leaves_nothing() {
        let d = tmp("refuse");
        let home = d.join("Documents");
        // Not a zip at all.
        let junk = d.join("notes.zip");
        fs::write(&junk, "not a zip").unwrap();
        assert!(open_copy(&junk, &home).is_err());
        // A zip with no manuscript in it.
        let other = d.join("photos.zip");
        {
            let mut z = zip::ZipWriter::new(fs::File::create(&other).unwrap());
            z.start_file(
                "holiday/readme.txt",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            z.write_all(b"hello").unwrap();
            z.finish().unwrap();
        }
        let err = open_copy(&other, &home).unwrap_err().to_string();
        assert!(err.contains("isn't a copy of a Grimoire project"), "{err}");
        let left: Vec<_> = fs::read_dir(&home)
            .map(|r| r.flatten().collect())
            .unwrap_or_default();
        assert!(left.is_empty(), "nothing half-made is left: {left:?}");
    }

    #[test]
    fn the_inside_of_a_book_zipped_by_hand_opens_too() {
        let d = tmp("inside");
        let home = d.join("Documents");
        let hand = d.join("My Novel.zip");
        {
            let mut z = zip::ZipWriter::new(fs::File::create(&hand).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("manuscript/01-One/01-Scene.md", o).unwrap();
            z.write_all(b"Once.").unwrap();
            z.start_file("novel.toml", o).unwrap();
            z.write_all(b"title = \"My Novel\"\n").unwrap();
            z.finish().unwrap();
        }
        let opened = open_copy(&hand, &home).unwrap();
        assert_eq!(opened, home.join("My Novel"));
        assert!(opened.join("manuscript/01-One/01-Scene.md").is_file());
    }

    #[test]
    fn the_books_folder_lists_its_books_and_nothing_else() {
        let d = tmp("list");
        let home = d.join("Documents");
        assert!(books_in(&home).is_empty(), "no folder yet is no books");
        book(&home, "Ash and Ember");
        book(&home, "The Long Night");
        let copies = copies_dir(&home);
        fs::create_dir_all(&copies).unwrap();
        fs::write(copies.join("Ash 2026-11-16.zip"), "a copy").unwrap();
        fs::write(home.join("notes.txt"), "not a book").unwrap();
        let mut names: Vec<String> = books_in(&home)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        names.sort();
        assert_eq!(names, ["Ash and Ember", "The Long Night"]);
    }

    #[test]
    fn a_book_moves_into_the_books_folder_whole() {
        let d = tmp("move");
        let root = book(&d.join("code/project"), "Ash and Ember");
        let home = d.join("Documents");
        let before = facts(&root);
        assert_eq!(before.files, 4, "recovery's held words aren't counted");
        let now = move_to(&root, &home).unwrap();
        assert_eq!(now.file_name().unwrap(), "Ash and Ember");
        assert!(now.starts_with(fs::canonicalize(&home).unwrap()));
        assert!(!root.exists(), "it's in one place, not two");
        assert_eq!(facts(&now), before);
        // Already there: said, and nothing moves.
        let err = move_to(&now, &home).unwrap_err().to_string();
        assert!(err.contains("already in your projects folder"), "{err}");
        // A second book of the same name lands beside it, numbered.
        let twin = book(&d.join("elsewhere"), "Ash and Ember");
        let moved = move_to(&twin, &home).unwrap();
        assert_eq!(moved.file_name().unwrap(), "Ash and Ember 2");
    }

    #[test]
    fn rc36_maj_c_001() {
        let d = tmp("maj-c-001");
        let root = book(&d, "Ash and Ember");
        let into = d.join("Copies");
        let chapter = root.join("manuscript/01-Act-One/01-Chapter-One");
        fs::write(chapter.join("02-Second.md"), "Second scene.\n").unwrap();
        // Intentional skips remain skipped when no error occurs.
        fs::write(chapter.join("scratch.tmp"), "temp").unwrap();
        fs::write(chapter.join(".DS_Store"), "finder").unwrap();

        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 16).unwrap();
        let chapter_err = chapter.clone();
        let err = save_copy_with(&root, "Ash and Ember", &into, today, MOST, &|dir| {
            let mut items: Vec<io::Result<fs::DirEntry>> = fs::read_dir(dir)?.collect();
            if dir == chapter_err {
                let mid = items.len() / 2;
                items.insert(mid, Err(io::Error::other("injected EIO")));
            }
            Ok(items)
        });
        assert!(
            err.is_err(),
            "middle read_dir error must fail save_copy instead of publishing a shortened ZIP"
        );
        let zips: Vec<_> = fs::read_dir(&into)
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.path().extension().is_some_and(|x| x == "zip"))
                    .collect()
            })
            .unwrap_or_default();
        assert!(
            zips.is_empty(),
            "no named ZIP may be published on error: {zips:?}"
        );
    }

    #[test]
    fn rc36_risk_c_001() {
        let d = tmp("risk-c-001");
        let root = book(&d, "Budget Book");
        let into = d.join("Copies");
        let home = d.join("Opened");
        let ch = root.join("manuscript/01-Act-One/01-Chapter-One");
        fs::write(ch.join("02-Extra.md"), "1234567890").unwrap();

        let exact_bytes = facts(&root).bytes;
        let today = day();

        // Exact budget: accepted and reopens cleanly.
        let ok_zip = save_copy_with(
            &root,
            "Budget Book",
            &into,
            today,
            exact_bytes,
            &default_read_dir,
        )
        .expect("copy at exact budget must succeed");
        let reopened = open_copy(&ok_zip, &home).expect("accepted copy must reopen");
        assert!(
            reopened
                .join("manuscript/01-Act-One/01-Chapter-One/02-Extra.md")
                .is_file()
        );

        // One byte over budget (across the two files): refused and nothing new published.
        let into_over = d.join("CopiesOver");
        let err = save_copy_with(
            &root,
            "Budget Book",
            &into_over,
            today,
            exact_bytes - 1,
            &default_read_dir,
        );
        assert!(
            err.is_err(),
            "copy exceeding unpacked budget by one byte must be refused"
        );
        let zips: Vec<_> = fs::read_dir(&into_over)
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.path().extension().is_some_and(|x| x == "zip"))
                    .collect()
            })
            .unwrap_or_default();
        assert!(
            zips.is_empty(),
            "oversized copy must not be published: {zips:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn rc36_maj_c_004() {
        use std::os::unix::fs::symlink;

        let d = tmp("maj-c-004");
        let root = book(&d, "Linked Book");
        let into = d.join("Copies");
        let secret = d.join("private-sentinel.txt");
        fs::write(&secret, "TOP-SECRET-SENTINEL").unwrap();

        let notes = root.join("notes");
        fs::create_dir_all(&notes).unwrap();
        let link = notes.join("link.md");
        symlink(&secret, &link).unwrap();

        let err = save_copy(&root, "Linked Book", &into, day());
        assert!(
            err.is_err(),
            "save_copy must refuse a linked file instead of packing outside bytes"
        );
        let zips: Vec<_> = fs::read_dir(&into)
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.path().extension().is_some_and(|x| x == "zip"))
                    .collect()
            })
            .unwrap_or_default();
        assert!(
            zips.is_empty(),
            "no final archive may be published when a link is present: {zips:?}"
        );
        assert_eq!(
            fs::read_to_string(&secret).unwrap(),
            "TOP-SECRET-SENTINEL",
            "outside target must remain unchanged"
        );
    }

    #[test]
    fn copy_refuses_its_own_output_folder() {
        let d = tmp("maj-c-021");
        let root = book(&d, "Copies");
        let private_zip = root.join("Other Private Book 2026-11-16.zip");
        fs::write(&private_zip, b"PRIVATE-ZIP-BYTES").unwrap();

        // 1. Equal destination (saving into the project folder itself).
        let err = save_copy(&root, "Copies", &root, day())
            .expect_err("destination equal to project folder must be refused")
            .to_string();
        assert!(
            err.contains("outside Copies"),
            "error should explain moving outside Copies: {err}"
        );
        assert_eq!(fs::read(&private_zip).unwrap(), b"PRIVATE-ZIP-BYTES");

        // 2. Nested destination inside the project (not yet created).
        let nested = root.join("sub/output");
        assert!(
            save_copy(&root, "Copies", &nested, day()).is_err(),
            "nested destination inside project must be refused"
        );
        assert!(
            !nested.exists(),
            "refused nested destination must not be created"
        );
        assert_eq!(fs::read(&private_zip).unwrap(), b"PRIVATE-ZIP-BYTES");

        // 3. Aliased destination (symlink pointing to the project folder).
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let alias = d.join("copies-alias");
            symlink(&root, &alias).unwrap();
            assert!(
                save_copy(&root, "Copies", &alias, day()).is_err(),
                "aliased destination to project folder must be refused"
            );
            assert!(
                save_copy(&root, "Copies", &alias.join("nested"), day()).is_err(),
                "nested destination under project alias must be refused"
            );
            assert_eq!(fs::read(&private_zip).unwrap(), b"PRIVATE-ZIP-BYTES");
        }

        // 4. Separate directory round-trips cleanly and keeps unrelated ZIP attachments intact.
        let outside = d.join("SafeCopies");
        let saved = save_copy(&root, "Copies", &outside, day())
            .expect("saving to a separate folder must succeed");
        let home = d.join("Opened");
        let reopened = open_copy(&saved, &home).expect("copy must reopen cleanly");
        assert_eq!(
            fs::read(reopened.join("Other Private Book 2026-11-16.zip")).unwrap(),
            b"PRIVATE-ZIP-BYTES"
        );
    }

    #[test]
    fn cr264_4974106402_canonical_or_ancestor_absolutizes_relative_nonexistent_path() {
        let rel = Path::new("nonexistent-copies-dir-cr264");
        let resolved = canonical_or_ancestor(rel).unwrap();
        assert!(
            resolved.is_absolute(),
            "expected absolute path, got {resolved:?}"
        );
        assert!(resolved.ends_with(rel));
    }
}
