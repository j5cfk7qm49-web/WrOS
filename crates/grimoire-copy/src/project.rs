//! A project: what goes into its copy, and a project's folder made of one.
//!
//! The book file has the words. Beside it go the files the book has no place
//! for: pictures, exports, the Trash, dated copies.

use crate::manifest::{Waiting, places};
use crate::shelf::{Mark, Result, Trouble};
use crate::source::{PackMember, Source, What, copy_root, stamp_files};
use grimoire_book::forget;
use grimoire_book::store::{BOOK, COPIES, DIR, Store, to_file};
use grimoire_book::working::{Reader, is_file_of_a_project, working};
use grimoire_book::{Newer, Working};
use grimoire_core::atomic;
use grimoire_core::book_copy::open_regular;
use grimoire_core::project::DEFAULT_GITIGNORE;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{ErrorKind, Read as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// The folder of WrOS's own files in a project.
const HIDDEN: &str = ".grimoire/";
const HISTORY: &str = ".grimoire/history/";
/// The biggest file that goes into a pack.
const SMALL: u64 = 1024 * 1024;

/// What there is to copy.
pub struct Project {
    pub files: Vec<Source>,
    /// What stays out, and why.
    pub left: Vec<Waiting>,
}

pub(crate) fn here(e: anyhow::Error) -> Trouble {
    if e.is::<Newer>() {
        return Trouble::Newer;
    }
    Trouble::Here(format!("{e:#}"))
}

/// Everything for a copy of the project. The book must have taken in the
/// folder just before. Its file is written to `dir`; `today` is a date like
/// 2026-12-25.
pub fn project(store: &Store, dir: &Path, today: &str) -> Result<Project> {
    let root = copy_root(store.root())?;
    let book = copy_root(dir)?.join(BOOK);
    let bytes = to_file(&store.book).map_err(here)?;
    atomic::write(&book, &bytes).map_err(here)?;
    let mut out = Project {
        files: vec![Source {
            name: BOOK.into(),
            what: What::File(book),
            own: Some(BOOK.into()),
            must: None,
        }],
        left: Vec::new(),
    };
    let mut all = Vec::new();
    walk(&root, "", &mut all, &mut Vec::new(), &mut out.left);
    // What the book takes in never goes along as a file: one that is newer
    // than the book comes with the next copy.
    let held: BTreeSet<String> = match Reader::default().read(&root) {
        Ok(now) => {
            let mut held: BTreeSet<_> = now.prose().into_keys().collect();
            held.extend(now.files.into_keys());
            held
        }
        Err(why) => {
            out.left.push(Waiting {
                name: "project files".into(),
                why: Some(format!("Some project files could not be checked: {why:#}")),
            });
            // Nor then. A new scene would be a word too many when the copy is
            // compared with its book.
            let of_the_book = |at: &&str| is_file_of_a_project(at);
            let held = all.iter().map(|(at, _)| at.as_str()).filter(of_the_book);
            let held: BTreeSet<String> = held.map(str::to_owned).collect();
            let known: BTreeSet<&str> = store.seen_files().collect();
            for at in held.iter().filter(|at| !known.contains(at.as_str())) {
                out.left.push(Waiting {
                    name: at.clone(),
                    why: Some("It comes with the next copy".into()),
                });
            }
            held
        }
    };

    let mut packs: BTreeMap<String, Vec<PackMember>> = BTreeMap::new();
    let mut loose = Vec::new();
    for (at, size) in all {
        let copy = at.starts_with(&format!("{COPIES}/"));
        if held.contains(&at) || copy && store.is_plain_copy(&at) {
            continue;
        }
        let path = root.join(&at);
        match pack_of(&at, today).filter(|_| size <= SMALL) {
            Some(pack) => packs.entry(pack).or_default().push(PackMember {
                relative: PathBuf::from(&at),
                name: at,
                root: root.clone(),
            }),
            None => loose.push((size, at, path)),
        }
    }
    // The newest dated copies first, and small files before big ones.
    out.files
        .extend(packs.into_iter().rev().map(|(name, members)| {
            let what = What::Pack {
                members,
                limit: Some(SMALL),
            };
            Source {
                name,
                what,
                own: None,
                must: None,
            }
        }));
    loose.sort();
    out.files
        .extend(loose.into_iter().map(|(_, at, path)| Source {
            name: format!("files/{at}"),
            what: What::File(path),
            own: None,
            must: None,
        }));
    Ok(out)
}

/// How the project's files are now. It stays the same for as long as they do,
/// and until its past is forgotten: a copy from before has to go.
pub fn stamp(root: &Path) -> String {
    let mut all = Vec::new();
    let mut chapters = Vec::new();
    let mut left = Vec::new();
    walk(root, "", &mut all, &mut chapters, &mut left);
    let files = stamp_files(all.into_iter().map(|(at, _)| (root.join(&at), at)));
    let contents = Mark::of_bytes(format!("{files} {chapters:?} {left:?}").as_bytes()).sha256;
    match forget::count(root) {
        0 => contents,
        n => format!("{contents} {n}"),
    }
}

/// Every file, with its size. Nothing that can't be read holds up the rest.
fn walk(
    root: &Path,
    dir: &str,
    out: &mut Vec<(String, u64)>,
    chapters: &mut Vec<String>,
    left: &mut Vec<Waiting>,
) {
    let mut leave = |at: &str, why: String| {
        left.push(Waiting {
            name: at.to_string(),
            why: Some(why),
        });
    };
    let list = match fs::read_dir(root.join(dir)) {
        Ok(list) => list,
        Err(e) if e.kind() == ErrorKind::NotFound => return,
        Err(e) => return leave(dir, e.to_string()),
    };
    let mut all = Vec::new();
    for entry in list {
        match entry {
            Ok(entry) => all.push(entry),
            // The rest of the folder can't be read, so the copy says that.
            Err(e) => leave(dir, e.to_string()),
        }
    }
    all.sort_by_key(|e| e.file_name());
    let mut folders = Vec::new();
    for entry in all {
        let Ok(name) = entry.file_name().into_string() else {
            let name = entry.file_name().to_string_lossy().into_owned();
            leave(&format!("{dir}{name}"), "its name isn't text".into());
            continue;
        };
        let at = format!("{dir}{name}");
        if is_passing(&at) || (at == ".gitignore" && default_gitignore(&entry.path())) {
            continue;
        }
        if name.starts_with('.') && !at.starts_with(HIDDEN) && at != ".grimoire" {
            leave(&at, "it's a hidden file outside WrOS's own data".into());
            continue;
        }
        match fs::symlink_metadata(entry.path()) {
            Ok(meta) if meta.is_dir() => {
                if at.starts_with("manuscript/") && !name.starts_with('.') {
                    chapters.push(at.clone());
                }
                folders.push(format!("{at}/"));
            }
            Ok(meta) if meta.is_file() => out.push((at, meta.len())),
            Ok(meta) if meta.is_symlink() => leave(&at, "a link to somewhere else".into()),
            Ok(_) => leave(&at, "it isn't a file".into()),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => leave(&at, e.to_string()),
        }
    }
    for folder in folders {
        walk(root, &folder, out, chapters, left);
    }
}

fn default_gitignore(path: &Path) -> bool {
    let expected = DEFAULT_GITIGNORE.as_bytes();
    let Ok(file) = open_regular(path) else {
        return false;
    };
    let mut bytes = Vec::new();
    file.take(expected.len() as u64 + 1)
        .read_to_end(&mut bytes)
        .is_ok()
        && bytes == expected
}

/// Is it only for now, or only for this computer? The link to the readable
/// folder on Drive is: another laptop that has it would write there too.
pub fn is_passing(at: &str) -> bool {
    let name = at.rsplit('/').next().unwrap_or(at);
    at == DIR
        || at.eq_ignore_ascii_case(".grimoire/sync.json")
        || name.starts_with(".grimoire-moving")
        || atomic::is_temp(Path::new(at))
        || at.starts_with(HIDDEN) && (name.ends_with(".lock") || name.ends_with(".tmp"))
}

/// The pack for one of WrOS's own small files. A dated copy goes with the
/// others of its day, or of its month once that is over: then the pack never
/// changes again.
fn pack_of(at: &str, today: &str) -> Option<String> {
    if !at.starts_with(HIDDEN) {
        return None;
    }
    let name = at.rsplit('/').next().unwrap_or(at);
    let date = name.get(..10).filter(|d| {
        let shape = |(n, b): (usize, u8)| match n {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        };
        at.starts_with(HISTORY) && d.bytes().enumerate().all(shape)
    });
    let Some(date) = date else {
        return Some("hidden.zip".into());
    };
    let now = today.get(..7) == date.get(..7);
    let part = if now { date } else { &date[..7] };
    Some(format!("history/{part}.zip"))
}

/// Make a project's folder of a copy that was fetched to `got`. `to` must be
/// new. At the end every word is compared with the book. Says what had no
/// place.
pub fn unfold(got: &Path, to: &Path) -> Result<Vec<String>> {
    let io = |e: std::io::Error| Trouble::Here(format!("{}: {e}", to.display()));
    let book = match fs::read(got.join(BOOK)) {
        Ok(book) => book,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Err(Trouble::Damaged("the book file isn't there".into()));
        }
        Err(e) => return Err(io(e)),
    };
    fs::create_dir(to).map_err(io)?;
    let home = to.join(DIR);
    fs::create_dir_all(&home).map_err(io)?;
    atomic::write(&home.join(BOOK), &book).map_err(here)?;
    let mut store = Store::open(to).map_err(here)?;
    if store.notice.is_some() {
        return Err(Trouble::Damaged("the book file is damaged".into()));
    }
    let write = |path: &Path, text: Option<&str>| {
        use grimoire_core::sync::{SaveOutcome, save_regular_guarded};
        let (_held, file) = grimoire_core::book_copy::pin_project_file(to, path, true)?;
        let Some(text) = text else {
            anyhow::bail!("Unexpected file in the new project.");
        };
        anyhow::ensure!(
            save_regular_guarded(&file, text, None)? == SaveOutcome::Written,
            "The new project changed during restore."
        );
        Ok(())
    };
    store.write_out(write).map_err(here)?;

    let mut left = Vec::new();
    let mut fetched = Vec::new();
    every_file(got, "", &mut fetched).map_err(io)?;
    fetched.sort();
    for at in fetched {
        if at.ends_with(".zip") && !at.starts_with("files/") {
            unpack(&got.join(&at), &mut left, SMALL, |at| {
                let fits = at.starts_with(HIDDEN) && may_come(at);
                fits.then(|| to.join(at))
            })?;
        }
    }
    let mut loose = Vec::new();
    let mut came = BTreeSet::new();
    let files = got.join("files");
    every_file(&files, "", &mut loose).map_err(io)?;
    for at in loose {
        let path = to.join(&at);
        let copy = at.starts_with(&format!("{COPIES}/"));
        // A plain copy that somebody changed waits for the writer again.
        if copy && path.is_file() {
            fs::remove_file(&path).map_err(io)?;
        }
        if !may_come(&at) || path.exists() {
            left.push(at);
            continue;
        }
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(io)?;
        }
        fs::copy(files.join(&at), &path).map_err(io)?;
        let file = File::options().write(true).open(&path).map_err(io)?;
        file.sync_all().map_err(io)?;
        came.insert(at);
    }
    grimoire_core::book_copy::flush_folders(to, &AtomicBool::new(false)).map_err(here)?;

    let want = working(&store.book.state());
    let now = Reader::default().read(to).map_err(here)?;
    // A note that somebody mended while the copy was sent came as a file. The
    // book takes it in when the project opens.
    if !says_the_same(&now, &want, &came) {
        let why = "the project's folder doesn't say what the book says";
        return Err(Trouble::Damaged(why.into()));
    }
    Ok(left)
}

/// Every file in a folder, the hidden ones too.
fn every_file(root: &Path, dir: &str, out: &mut Vec<String>) -> std::io::Result<()> {
    let list = match fs::read_dir(root.join(dir)) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        list => list?,
    };
    for entry in list {
        let entry = entry?;
        let at = format!("{dir}{}", entry.file_name().to_string_lossy());
        if entry.file_type()?.is_dir() {
            every_file(root, &format!("{at}/"), out)?;
        } else {
            out.push(at);
        }
    }
    Ok(())
}

/// A copy never brings a second book file, or a link to a Drive folder.
fn may_come(at: &str) -> bool {
    !is_passing(at) && !at.starts_with(&format!("{DIR}/"))
}

/// Unpack small files, each to where `place` says. One with no place, one that
/// is there already and one bigger than `most` goes into `left`.
pub(crate) fn unpack(
    pack: &Path,
    left: &mut Vec<String>,
    most: u64,
    place: impl Fn(&str) -> Option<PathBuf>,
) -> Result<()> {
    let bad = |e: String| Trouble::Damaged(format!("a pack of small files can't be read: {e}"));
    let io = |e: std::io::Error| Trouble::Here(format!("{}: {e}", pack.display()));
    let file = File::open(pack).map_err(io)?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| bad(e.to_string()))?;
    for n in 0..zip.len() {
        let mut one = zip.by_index(n).map_err(|e| bad(e.to_string()))?;
        let at = one.name().map_err(|e| bad(e.to_string()))?.into_owned();
        if one.size() > most {
            left.push(at);
            continue;
        }
        let fits = places([at.as_str()].into_iter()).is_ok();
        let path = fits.then_some(&at).and_then(|at| place(at));
        let Some(path) = path.filter(|p| !p.exists()) else {
            left.push(at);
            continue;
        };
        let dir = path.parent().ok_or_else(|| bad(at.clone()))?;
        fs::create_dir_all(dir).map_err(io)?;
        let mut staged = tempfile::NamedTempFile::new_in(dir).map_err(io)?;
        // Keep the same reserve as the Drive helper. Check each destination
        // again so preceding entries and filesystem overhead count too.
        use grimoire_brain::graph::projection::rebuild::{OsSpaceChecker, SpaceChecker};
        let room = OsSpaceChecker
            .available_bytes(dir)
            .map_err(io)?
            .saturating_sub(256 * 1024 * 1024);
        #[cfg(all(test, target_os = "linux"))]
        let room = tests::ROOM.with(|limit| limit.get().unwrap_or(room));
        let full = || Trouble::Here("There is not enough space to unpack the copy.".into());
        if one.size() > room {
            return Err(full());
        }
        let mut input = one.by_ref().take(most.min(room).saturating_add(1));
        // Damaged bytes have no number of the system's. A full disk has one.
        let size = std::io::copy(&mut input, staged.as_file_mut()).map_err(|e| {
            match e.raw_os_error() {
                Some(_) => io(e),
                None => bad(e.to_string()),
            }
        })?;
        if size > room {
            return Err(full());
        }
        if size > most {
            left.push(at);
            continue;
        }
        atomic::flush(staged.as_file()).map_err(io)?;
        staged.persist_noclobber(&path).map_err(|e| io(e.error))?;
        atomic::sync_parent(&path);
    }
    Ok(())
}

/// Whether the folder says what the book says. What came as a `loose` file may
/// be in the folder only.
fn says_the_same(folder: &Working, book: &Working, loose: &BTreeSet<String>) -> bool {
    let chapters = |w: &Working| -> BTreeSet<String> {
        let all = w.folders.iter().filter(|f| f.place != "manuscript");
        all.map(|f| f.place.clone()).collect()
    };
    let raw = |w: &Working| -> BTreeMap<String, String> {
        let prose = w.prose().into_iter();
        prose.map(|(at, page)| (at, page.raw())).collect()
    };
    let words = raw(book);
    let mut there = raw(folder);
    there.retain(|at, _| words.contains_key(at) || !loose.contains(at));
    there == words && folder.files == book.files && chapters(folder) == chapters(book)
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn only_the_default_gitignore_is_left_out_of_the_copy_status() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let stage = dir.path().join("stage");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&stage).unwrap();
        fs::write(root.join("project.toml"), "title = \"The Lamp\"\n").unwrap();
        let store = Store::create(&root).unwrap();
        let ignore = root.join(".gitignore");
        let includes_ignore = |copy: &Project| {
            copy.files
                .iter()
                .any(|file| file.name.ends_with(".gitignore"))
        };
        fs::write(&ignore, ".grimoire/\n").unwrap();
        let made = project(&store, &stage, "2026-12-25").unwrap();
        assert!(made.left.is_empty(), "{:?}", made.left);
        assert!(!includes_ignore(&made));

        fs::write(&ignore, "own-drafts/\n").unwrap();
        let made = project(&store, &stage, "2026-12-25").unwrap();
        assert_eq!(made.left.len(), 1);
        assert_eq!(made.left[0].name, ".gitignore");
        assert!(!includes_ignore(&made));
    }

    #[test]
    fn newly_omitted_project_files_change_the_stamp() {
        let root = tempfile::tempdir().unwrap();
        let before = stamp(root.path());
        let hidden = root.path().join(".journal");
        fs::write(&hidden, "My words.").unwrap();
        assert_ne!(stamp(root.path()), before);
        fs::remove_file(hidden).unwrap();
        assert_eq!(stamp(root.path()), before);
    }

    #[test]
    fn r6_project_pack_names_changed_members_without_reading_links() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let stage = dir.path().join("stage");
        let outside = dir.path().join("outside");
        for path in [&root, &stage, &outside] {
            fs::create_dir(path).unwrap();
        }
        fs::write(root.join("project.toml"), "title = \"The Lamp\"\n").unwrap();
        let store = Store::create(&root).unwrap();
        let hidden = root.join(".grimoire");
        fs::create_dir_all(hidden.join("nested")).unwrap();
        for at in [
            "grow.txt",
            "gone.txt",
            "link.txt",
            "nested/end.txt",
            "keep.txt",
        ] {
            fs::write(hidden.join(at), "Words.").unwrap();
        }
        let listed = project(&store, &stage, "2026-12-25").unwrap();
        let pack = listed
            .files
            .iter()
            .find(|f| f.name == "hidden.zip")
            .unwrap();
        File::options()
            .write(true)
            .open(hidden.join("grow.txt"))
            .unwrap()
            .set_len(SMALL + 1)
            .unwrap();
        fs::remove_file(hidden.join("gone.txt")).unwrap();
        fs::remove_file(hidden.join("link.txt")).unwrap();
        fs::remove_dir_all(hidden.join("nested")).unwrap();
        fs::write(outside.join("end.txt"), "Private words.").unwrap();
        symlink(outside.join("end.txt"), hidden.join("link.txt")).unwrap();
        symlink(&outside, hidden.join("nested")).unwrap();

        let made = pack.ready(&stage).unwrap();
        let mut lost: Vec<_> = made.lost.iter().map(|f| f.name.as_str()).collect();
        lost.sort_unstable();
        assert_eq!(
            lost,
            [
                ".grimoire/gone.txt",
                ".grimoire/grow.txt",
                ".grimoire/link.txt",
                ".grimoire/nested/end.txt",
            ]
        );
        let zip = zip::ZipArchive::new(File::open(made.path).unwrap()).unwrap();
        let names: Vec<_> = zip.file_names().map(|name| name.unwrap()).collect();
        assert!(names.iter().any(|name| name == ".grimoire/keep.txt"));
        assert!(!names.iter().any(|name| lost.contains(&name.as_ref())));
    }

    #[test]
    fn a_folder_that_cant_be_read_to_its_end_is_named() {
        // The kernel opens this folder of a program that ended, and then can't
        // list it.
        let mut ended = std::process::Command::new("true").spawn().unwrap();
        let root = PathBuf::from(format!("/proc/{}", ended.id()));
        let over = || {
            let stat = fs::read_to_string(root.join("stat")).unwrap();
            stat.rsplit(") ").next().unwrap().starts_with('Z')
        };
        while !over() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let (mut out, mut left) = (Vec::new(), Vec::new());
        walk(&root, "net/", &mut out, &mut Vec::new(), &mut left);
        ended.wait().unwrap();
        let names: Vec<_> = left.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["net/"]);
        assert!(left[0].why.is_some());
    }

    #[test]
    fn r4_notes_that_exceed_free_space_are_refused() {
        use std::io::Write as _;
        let dir = tempfile::tempdir().unwrap();
        let pack = dir.path().join("notes.zip");
        let mut zip = zip::ZipWriter::new(File::create(&pack).unwrap());
        let options = zip::write::SimpleFileOptions::default().large_file(true);
        zip.start_file("records", options).unwrap();
        zip.write_all(b"words").unwrap();
        drop(zip.finish().unwrap());
        let to = dir.path().join("records");
        ROOM.with(|room| room.set(Some(4)));
        let result = unpack(&pack, &mut Vec::new(), u64::MAX, |_| Some(to.clone()));
        assert!(result.is_err());
        assert!(!to.exists());
    }

    thread_local! {
        pub(super) static ROOM: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    }

    #[test]
    fn r5_an_oversized_entry_does_not_stop_the_restore() {
        use std::io::Write as _;
        let dir = tempfile::tempdir().unwrap();
        let pack = dir.path().join("notes.zip");
        let mut zip = zip::ZipWriter::new(File::create(&pack).unwrap());
        for (name, bytes) in [("large", "too many words"), ("small", "ink")] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes.as_bytes()).unwrap();
        }
        drop(zip.finish().unwrap());
        ROOM.with(|room| room.set(Some(4)));
        let mut left = Vec::new();
        unpack(&pack, &mut left, 8, |at| Some(dir.path().join(at))).unwrap();
        assert_eq!(left, ["large"]);
        assert!(!dir.path().join("large").exists());
        assert_eq!(fs::read_to_string(dir.path().join("small")).unwrap(), "ink");
    }

    /// The disk fills up, or the drive gives out. That says nothing about the copy.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_disk_that_cant_be_written_isnt_a_damaged_copy() {
        use std::io::Write as _;
        const CHILD: &str = "WROS_UNPACK_TO_A_FULL_DISK";
        if std::env::var_os(CHILD).is_none() {
            // No file of this process can be longer than a few KB.
            let name = "project::tests::a_disk_that_cant_be_written_isnt_a_damaged_copy";
            let done = std::process::Command::new("sh")
                .args(["-c", "trap '' XFSZ; ulimit -f 8; exec \"$@\"", "sh"])
                .arg(std::env::current_exe().unwrap())
                .args(["--exact", name, "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            // Through a pipe: a log can be longer than that already.
            let said = [done.stdout, done.stderr].concat();
            let said = String::from_utf8_lossy(&said);
            assert!(done.status.success(), "{said}");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let pack = dir.path().join("notes.zip");
        let mut zip = zip::ZipWriter::new(File::create(&pack).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("records", options).unwrap();
        zip.write_all(&[b'a'; 64 * 1024]).unwrap();
        drop(zip.finish().unwrap());
        let to = dir.path().join("records");
        let unpacked = unpack(&pack, &mut Vec::new(), u64::MAX, |_| Some(to.clone()));
        assert!(matches!(unpacked, Err(Trouble::Here(_))), "{unpacked:?}");
        assert!(!to.exists());

        // Words in it that changed do.
        let mut bytes = fs::read(&pack).unwrap();
        bytes[40] ^= 0x55;
        fs::write(&pack, bytes).unwrap();
        let unpacked = unpack(&pack, &mut Vec::new(), u64::MAX, |_| Some(to.clone()));
        assert!(matches!(unpacked, Err(Trouble::Damaged(_))), "{unpacked:?}");
    }

    #[test]
    fn r3_large_notes_are_unpacked_in_pieces() {
        // Measure just this extraction, in a process of its own.
        if std::env::var_os("WROS_UNPACK_CHILD").is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "project::tests::r3_large_notes_are_unpacked_in_pieces",
                ])
                .env("WROS_UNPACK_CHILD", "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let pack = dir.path().join("notes.zip");
        let mut zip = zip::ZipWriter::new(File::create(&pack).unwrap());
        zip.start_file("records", zip::write::SimpleFileOptions::default())
            .unwrap();
        let size = 32 * 1024 * 1024;
        std::io::copy(&mut std::io::repeat(0).take(size), &mut zip).unwrap();
        drop(zip.finish().unwrap());
        let peak = || {
            let status = fs::read_to_string("/proc/self/status").unwrap();
            let line = status.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
            line.split_whitespace()
                .nth(1)
                .unwrap()
                .parse::<u64>()
                .unwrap()
        };
        let before = peak();
        unpack(&pack, &mut Vec::new(), u64::MAX, |at| {
            Some(dir.path().join(at))
        })
        .unwrap();
        assert_eq!(
            fs::metadata(dir.path().join("records")).unwrap().len(),
            size
        );
        assert!(peak() < before + 16 * 1024);
    }
}
