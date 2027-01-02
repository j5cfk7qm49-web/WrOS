//! Brain: what goes into its copy, and a library made of one.
//!
//! The notes go as Brain's own export, which has everything but the books. A
//! book, PDF or recording is kept under its checksum in the library, and goes
//! along as it is.

use crate::manifest::{Waiting, is_sum};
use crate::project::unpack;
use crate::shelf::{Result, Trouble};
use crate::source::{PackMember, Source, What, copy_root, stamp_files};
use grimoire_brain::bounded_store::bundle::{
    BundleError, ExportOptions, RestoreOptions, export_store_dir, restore_bundle_isolated,
};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const NOTES: &str = "notes.zip";
const PLACES: &str = "reading.zip";
/// The biggest file with a place in a book.
const SMALL: u64 = 1024 * 1024;

/// What there is to copy.
pub struct Brain {
    /// The library's own ID.
    pub id: String,
    pub files: Vec<Source>,
    /// What stays out, and why.
    pub left: Vec<Waiting>,
}

fn trouble(e: BundleError) -> Trouble {
    match e {
        BundleError::Io(e) => Trouble::Here(e.to_string()),
        BundleError::UnsupportedFormatVersion(_)
        | BundleError::UnsupportedRecordStreamVersion(_)
        | BundleError::UnsupportedEnvelopeVersion(_)
        | BundleError::UnsupportedRecordVersion { .. } => Trouble::Newer,
        e => Trouble::Damaged(e.to_string()),
    }
}

/// Every file below a folder. One that isn't there has none.
fn below(root: &Path) -> std::io::Result<Vec<(String, PathBuf)>> {
    fn walk(dir: &Path, at: &str, out: &mut Vec<(String, PathBuf)>) -> std::io::Result<()> {
        let list = match fs::read_dir(dir) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            list => list?,
        };
        for entry in list {
            let entry = entry?;
            let kind = entry.file_type()?;
            let at = format!("{at}{}", entry.file_name().to_string_lossy());
            if kind.is_dir() {
                walk(&entry.path(), &format!("{at}/"), out)?;
            } else if kind.is_file() {
                out.push((at, entry.path()));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(root, "", &mut out)?;
    out.sort();
    Ok(out)
}

/// How the files in these folders are now. It stays the same for as long as
/// they do.
pub fn stamp_of(folders: &[PathBuf]) -> String {
    let all = folders.iter().enumerate().flat_map(|(n, folder)| {
        // One that can't be read differs from an empty one.
        let all = below(folder).unwrap_or_else(|e| vec![(e.to_string(), folder.clone())]);
        all.into_iter()
            .map(move |(at, path)| (path, format!("{n}/{at}")))
    });
    stamp_files(all)
}

/// Everything for a copy of the library. It may be open. `places` are the
/// folders with the places in books, each with a name. The export is written
/// to `dir`. An empty library has nothing to copy.
pub fn brain(library: &Path, places: &[(&str, PathBuf)], dir: &Path) -> Result<Option<Brain>> {
    let io = |e: std::io::Error| Trouble::Here(e.to_string());
    let library = copy_root(library)?;
    let notes = copy_root(dir)?.join("notes");
    // Without a folder for them, every book is reported as missing: that's the
    // list of them. They aren't read here.
    let options = ExportOptions::default();
    let report = export_store_dir(&library.join("store"), &notes, &options).map_err(trouble)?;
    let Some(id) = report.manifest.library_id else {
        return Ok(None);
    };
    let mut files = vec![Source {
        name: NOTES.into(),
        what: What::Pack {
            members: below(&notes)
                .map_err(io)?
                .into_iter()
                .map(|(name, _)| PackMember {
                    relative: PathBuf::from(&name),
                    name,
                    root: notes.clone(),
                })
                .collect(),
            limit: None,
        },
        own: Some(NOTES.into()),
        must: None,
    }];
    let mut left = Vec::new();
    let mut all = Vec::new();
    for (name, folder) in places {
        match below(folder) {
            Ok(found) => all.extend(found.into_iter().map(|(at, _)| PackMember {
                name: format!("{name}/{at}"),
                relative: PathBuf::from(at),
                root: folder.clone(),
            })),
            Err(e) => left.push(Waiting {
                name: name.to_string(),
                why: Some(e.to_string()),
            }),
        }
    }
    all.retain(|member| {
        if !member.name.ends_with(".json") {
            return false;
        }
        let why = match fs::symlink_metadata(member.root.join(&member.relative)) {
            Ok(m) if m.len() <= SMALL => return true,
            Ok(_) => "too big to copy".into(),
            Err(e) => e.to_string(),
        };
        left.push(Waiting {
            name: member.name.clone(),
            why: Some(why),
        });
        false
    });
    if !all.is_empty() {
        files.push(Source {
            name: PLACES.into(),
            what: What::Pack {
                members: all,
                limit: Some(SMALL),
            },
            own: None,
            must: None,
        });
    }
    let mut media = report.missing_blobs;
    media.sort_by_key(|m| (m.expected_size, m.sha256.clone()));
    files.extend(media.into_iter().map(|m| Source {
        name: format!("files/{}", m.sha256),
        what: What::File(library.join("files").join(&m.sha256)),
        own: None,
        must: Some((m.sha256, m.expected_size)),
    }));
    Ok(Some(Brain {
        id: format!("{:016x}", id.0),
        files,
        left,
    }))
}

/// Make a library of the notes that were fetched to `got`. `to` must be new.
/// It's a new device of the same library. The books can come later, one by one
/// ([`shelve`]). `places` are folders for the places in books, as in [`brain`].
/// Says what had no place.
pub fn unfold_brain(got: &Path, to: &Path, places: &[(&str, PathBuf)]) -> Result<Vec<String>> {
    let io = |e: std::io::Error| Trouble::Here(format!("{}: {e}", to.display()));
    let mut left = Vec::new();
    let dir = tempfile::tempdir_in(got).map_err(io)?;
    let notes = dir.path().join("notes");
    fs::create_dir(&notes).map_err(io)?;
    if !got.join(NOTES).is_file() {
        return Err(Trouble::Damaged("the notes aren't there".into()));
    }
    unpack(&got.join(NOTES), &mut left, u64::MAX, |at| {
        Some(notes.join(at))
    })?;
    restore_bundle_isolated(&notes, to, &RestoreOptions::default()).map_err(trouble)?;
    if got.join(PLACES).is_file() {
        unpack(&got.join(PLACES), &mut left, SMALL, |at| {
            let (name, at) = at.split_once('/')?;
            let folder = places.iter().find(|(n, _)| *n == name)?;
            let mut path = folder.1.clone();
            for part in at.split('/') {
                if path.is_symlink() {
                    return None;
                }
                path.push(part);
            }
            (!path.is_symlink()).then_some(path)
        })?;
    }
    for (name, path) in below(&got.join("files")).map_err(io)? {
        if !shelve(&path, &name, to)? {
            left.push(name);
        }
    }
    Ok(left)
}

/// Put a fetched book, PDF or recording into the library. Says no to one that
/// isn't what its name says.
pub fn shelve(file: &Path, sum: &str, library: &Path) -> Result<bool> {
    let io = |e: std::io::Error| Trouble::Here(format!("{}: {e}", library.display()));
    if !is_sum(sum) || crate::Mark::of(file)?.sha256 != sum {
        return Ok(false);
    }
    let (_folder, files) =
        grimoire_core::book_copy::create_project_folder(library, Path::new("files")).map_err(io)?;
    let to = files.join(sum);
    if to.exists() && crate::Mark::of(&to)?.sha256 == sum {
        return Ok(true);
    }
    let mut new = tempfile::NamedTempFile::new_in(&files).map_err(io)?;
    std::io::copy(&mut fs::File::open(file).map_err(io)?, &mut new).map_err(io)?;
    new.as_file().sync_all().map_err(io)?;
    // The file can have changed since it was checked.
    if crate::Mark::of(new.path())?.sha256 != sum {
        return Ok(false);
    }
    // A local file that appeared during the download belongs to the writer.
    if let Err(e) = new.persist_noclobber(&to) {
        if e.error.kind() == ErrorKind::AlreadyExists && crate::Mark::of(&to)?.sha256 == sum {
            return Ok(true);
        }
        return Err(io(e.error));
    }
    grimoire_core::atomic::sync_parent(&to);
    Ok(true)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::stand_in::StandIn;
    use crate::*;
    use grimoire_brain::bounded_store::PagedBrain;
    use grimoire_brain::library::{Edition, bibliography_for_work};
    use grimoire_brain::model::{Builtin, Place};

    struct Desk {
        dir: tempfile::TempDir,
        marks: Marks,
    }

    impl Desk {
        /// A library with two notes and a book, and a place in it.
        fn new() -> Desk {
            let dir = tempfile::tempdir().unwrap();
            let desk = Desk {
                dir,
                marks: Marks::default(),
            };
            let mut brain = desk.open();
            for text in ["Wren keeps the lamp", "Quillon"] {
                brain.create_note_with_text(Place::default(), text).unwrap();
            }
            let work = bibliography_for_work(Builtin::Book, "Lamps", &[]);
            let key = brain
                .create_work(Place::default(), Edition::new(work, 1))
                .unwrap();
            let book = desk.dir.path().join("Lamps.pdf");
            fs::write(&book, "pages about lamps").unwrap();
            brain.attach_media(key, &book).unwrap();
            fs::create_dir_all(desk.places()[0].1.join("sub")).unwrap();
            fs::write(desk.places()[0].1.join("sub/a.pdf.json"), "{\"page\":7}").unwrap();
            desk
        }

        fn library(&self) -> PathBuf {
            self.dir.path().join("Library")
        }

        fn places(&self) -> [(&'static str, PathBuf); 1] {
            [("pdf", self.dir.path().join("places"))]
        }

        fn open(&self) -> PagedBrain {
            PagedBrain::open_library(&self.library(), &self.dir.path().join("cache")).unwrap()
        }

        fn copy(&mut self, shelf: &StandIn, more: bool) -> Sent {
            let made = tempfile::tempdir().unwrap();
            let what = brain(&self.library(), &self.places(), made.path());
            let what = what.unwrap().unwrap();
            let out = Outgoing {
                kind: Kind::Brain,
                id: what.id,
                title: "Brain".into(),
                device: Device {
                    id: "red".into(),
                    name: "Red".into(),
                },
                book: 0,
                time: "2026-12-25T10:00:00Z".into(),
                wros: "0.1.0-rc37".into(),
                last: 0,
                files: what.files,
                left: what.left,
            };
            let sent = send(shelf, &out, &mut self.marks, &mut || more).unwrap();
            assert_eq!(sent.untidy, None);
            sent
        }

        fn book(&self) -> PathBuf {
            let mut all = fs::read_dir(self.library().join("files")).unwrap();
            all.next().unwrap().unwrap().path()
        }
    }

    /// The newest copy, as a new library: its notes, and its folder.
    fn back(shelf: &StandIn) -> (Desk, Vec<String>) {
        let one = look(shelf).unwrap().found.remove(0).manifest;
        let desk = Desk {
            dir: tempfile::tempdir().unwrap(),
            marks: Marks::default(),
        };
        let got = desk.dir.path().join("got");
        assert!(fetch(shelf, &one, &got, &mut |_| true).unwrap().is_empty());
        let left = unfold_brain(&got, &desk.library(), &desk.places()).unwrap();
        (desk, left)
    }

    #[test]
    #[cfg(unix)]
    fn r2_reading_places_cannot_follow_a_link() {
        let shelf = StandIn::default();
        Desk::new().copy(&shelf, true);
        let one = look(&shelf).unwrap().found.remove(0).manifest;
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let got = dir.path().join("got");
        let places = dir.path().join("places");
        fs::create_dir(&places).unwrap();
        std::os::unix::fs::symlink(outside.path(), places.join("sub")).unwrap();
        fetch(&shelf, &one, &got, &mut |_| true).unwrap();
        let left = unfold_brain(&got, &dir.path().join("library"), &[("pdf", places)]).unwrap();
        assert_eq!(left, ["pdf/sub/a.pdf.json"]);
        assert!(!outside.path().join("a.pdf.json").exists());
    }

    #[test]
    fn brain_comes_back_whole() {
        let shelf = StandIn::default();
        let mut red = Desk::new();
        // It may be open, with something saved just now.
        let mut open = red.open();
        open.create_note_with_text(Place::default(), "Just now")
            .unwrap();
        let sent = red.copy(&shelf, true);
        assert_eq!((sent.uploaded, sent.waiting.len()), (3, 0));
        let (new, left) = back(&shelf);
        assert!(left.is_empty(), "{left:?}");
        assert_eq!(
            new.open().project().unwrap(),
            open.project().unwrap(),
            "every note, tag and book"
        );
        assert_eq!(fs::read(new.book()).unwrap(), b"pages about lamps");
        let place = new.places()[0].1.join("sub/a.pdf.json");
        assert_eq!(fs::read(place).unwrap(), b"{\"page\":7}");
        // It's another device of the same library.
        let id = |d: &Desk| fs::read(d.library().join("device-id")).unwrap();
        assert_ne!(id(&new), id(&red));
        let made = tempfile::tempdir().unwrap();
        let (a, b) = (made.path().join("a"), made.path().join("b"));
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        let a = brain(&new.library(), &[], &a).unwrap().unwrap().id;
        let b = brain(&red.library(), &[], &b).unwrap().unwrap().id;
        assert_eq!(a, b);
    }

    #[test]
    fn notes_go_before_books_and_come_back_without_them() {
        let shelf = StandIn::default();
        let mut red = Desk::new();
        let sent = red.copy(&shelf, false);
        assert_eq!(sent.waiting.len(), 2, "{:?}", sent.waiting);
        let (new, _) = back(&shelf);
        assert_eq!(new.open().project().unwrap(), red.open().project().unwrap());
        // The book follows, but nothing else in its place.
        let sum = red
            .book()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        let wrong = new.dir.path().join("wrong");
        fs::write(&wrong, "pages about boats").unwrap();
        assert!(!shelve(&wrong, &sum, &new.library()).unwrap());
        assert!(shelve(&red.book(), &sum, &new.library()).unwrap());
        assert_eq!(fs::read(new.book()).unwrap(), b"pages about lamps");
        // Nothing new: nothing goes twice.
        assert_eq!(red.copy(&shelf, true).uploaded, 2);
        assert_eq!(red.copy(&shelf, true).uploaded, 0);
    }

    #[test]
    fn a_damaged_book_here_never_replaces_the_good_one_there() {
        let shelf = StandIn::default();
        let mut red = Desk::new();
        // It was damaged before the first copy: it stays out, and is named.
        fs::write(red.book(), "pages about boats").unwrap();
        let sent = red.copy(&shelf, true);
        assert_eq!(sent.waiting.len(), 1);
        let why = sent.waiting[0].why.clone().unwrap();
        assert!(why.contains("damaged"), "{why}");
        fs::write(red.book(), "pages about lamps").unwrap();
        assert!(red.copy(&shelf, true).waiting.is_empty());
        for damage in [Some("pages about boats"), Some(""), None] {
            match damage {
                Some(text) => fs::write(red.book(), text).unwrap(),
                None => fs::remove_file(red.book()).unwrap(),
            }
            for n in 0..3 {
                let text = format!("Another note, {n}");
                red.open()
                    .create_note_with_text(Place::default(), &text)
                    .unwrap();
                assert!(red.copy(&shelf, true).waiting.is_empty());
            }
            let (new, _) = back(&shelf);
            assert_eq!(fs::read(new.book()).unwrap(), b"pages about lamps");
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_book_that_changes_while_it_is_put_away_is_not_taken() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path().join("Library");
        fs::create_dir_all(library.join("files")).unwrap();
        let got = dir.path().join("got");
        fs::write(&got, "pages about lamps").unwrap();
        let sum = Mark::of(&got).unwrap().sha256;
        // What is there already is looked at after the new one. A pipe holds
        // that up until the new one has changed.
        let there = library.join("files").join(&sum);
        let made = std::process::Command::new("mkfifo").arg(&there).status();
        assert!(made.unwrap().success());
        let (pipe, file) = (there.clone(), got.clone());
        let change = std::thread::spawn(move || {
            let held = fs::File::options().write(true).open(pipe).unwrap();
            fs::write(file, "pages about boats").unwrap();
            drop(held);
        });
        let taken = shelve(&got, &sum, &library).unwrap();
        change.join().unwrap();
        assert!(!taken);
        assert!(!there.is_file());
    }

    #[test]
    fn shelving_never_overwrites_a_file_that_is_already_there() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path().join("Library");
        fs::create_dir_all(library.join("files")).unwrap();
        let got = dir.path().join("got");
        fs::write(&got, "pages about lamps").unwrap();
        let sum = Mark::of(&got).unwrap().sha256;
        let there = library.join("files").join(&sum);
        fs::write(&there, "pages about lambs").unwrap();
        let result = shelve(&got, &sum, &library);
        assert_eq!(fs::read(there).unwrap(), b"pages about lambs");
        assert!(result.is_err());
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn shelving_rejects_a_link_in_place_of_the_media_folder() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path().join("Library");
        let other = dir.path().join("Other");
        fs::create_dir(&library).unwrap();
        fs::create_dir(&other).unwrap();
        std::os::unix::fs::symlink(&other, library.join("files")).unwrap();
        let got = dir.path().join("got");
        fs::write(&got, "pages about lamps").unwrap();
        let sum = Mark::of(&got).unwrap().sha256;

        let result = shelve(&got, &sum, &library);
        assert!(!other.join(&sum).exists(), "wrote outside the library");
        assert!(result.is_err());
    }

    #[test]
    fn an_empty_brain_has_nothing_to_copy() {
        let desk = Desk {
            dir: tempfile::tempdir().unwrap(),
            marks: Marks::default(),
        };
        drop(desk.open());
        let made = tempfile::tempdir().unwrap();
        assert!(brain(&desk.library(), &[], made.path()).unwrap().is_none());
    }

    #[test]
    fn damaged_notes_are_refused_and_nothing_is_made() {
        let shelf = StandIn::default();
        Desk::new().copy(&shelf, true);
        let one = look(&shelf).unwrap().found.remove(0).manifest;
        let dir = tempfile::tempdir().unwrap();
        let got = dir.path().join("got");
        fetch(&shelf, &one, &got, &mut |_| true).unwrap();
        let mut bytes = fs::read(got.join(NOTES)).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 1;
        let to = dir.path().join("Library");
        for damage in [Some(&bytes[..]), Some(&bytes[..100]), None] {
            match damage {
                Some(bytes) => fs::write(got.join(NOTES), bytes).unwrap(),
                None => fs::remove_file(got.join(NOTES)).unwrap(),
            }
            let new = unfold_brain(&got, &to, &[]);
            assert!(matches!(new, Err(Trouble::Damaged(_))), "{new:?}");
            assert!(!to.exists());
        }
    }

    #[test]
    fn r3_an_oversized_place_is_named() {
        let mut desk = Desk::new();
        let path = desk.places()[0].1.join("large.json");
        fs::File::create(path).unwrap().set_len(SMALL + 1).unwrap();
        let sent = desk.copy(&StandIn::default(), true);
        assert!(sent.waiting.iter().any(|w| w.name.ends_with("/large.json")));
    }
}
