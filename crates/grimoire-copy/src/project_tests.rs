#![allow(clippy::unwrap_used)]

use crate::stand_in::StandIn;
use crate::*;
use grimoire_book::store::{BOOK, DIR, Store};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

fn put(root: &Path, at: &str, bytes: impl AsRef<[u8]>) {
    let path = root.join(at);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// Every file with what it holds, and every folder. Not the book's own files.
fn all(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &str, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(root.join(dir)).unwrap() {
            let entry = entry.unwrap();
            let at = format!("{dir}{}", entry.file_name().to_str().unwrap());
            if at == DIR {
                continue;
            }
            if entry.path().is_dir() {
                walk(root, &format!("{at}/"), out);
            } else {
                out.insert(at, fs::read(entry.path()).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, "", &mut out);
    out
}

const SCENE: &str = "manuscript/01-The-Harbour/01-Wren.md";

#[test]
fn r5_an_empty_chapter_changes_the_copy_stamp() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    harbour(root);
    let before = stamp(root);
    let chapter = root.join("manuscript/03-Empty");
    fs::create_dir(&chapter).unwrap();
    let added = stamp(root);
    assert_ne!(added, before);
    fs::rename(&chapter, root.join("manuscript/04-Renamed")).unwrap();
    let renamed = stamp(root);
    assert_ne!(renamed, added);
    fs::remove_dir(root.join("manuscript/04-Renamed")).unwrap();
    assert_ne!(stamp(root), renamed);
    assert_eq!(stamp(root), before);
}

#[cfg(target_os = "linux")]
#[test]
fn r5_a_copy_can_read_a_project_and_staging_reached_through_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("disk");
    let link = dir.path().join("link");
    fs::create_dir(&real).unwrap();
    harbour(&real.join("project"));
    fs::create_dir(real.join("made")).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let store = Store::create(&link.join("project")).unwrap();
    let packed = project(&store, &link.join("made"), "2026-12-25").unwrap();
    let real = real.canonicalize().unwrap();
    for (name, wants) in [
        ("book.wros", real.join("made/book.wros")),
        (
            "files/exports/The Lamp.pdf",
            real.join("project/exports/The Lamp.pdf"),
        ),
    ] {
        let source = packed.files.iter().find(|f| f.name == name).unwrap();
        assert!(matches!(&source.what, What::File(path) if *path == wants));
    }
}

fn harbour(root: &Path) {
    put(root, "project.toml", "title = \"The Lamp\"\n");
    put(
        root,
        SCENE,
        "# Wren\n\nWren lit the *lamp*.\n\nIt rained.\n",
    );
    put(root, "manuscript/01-The-Harbour/02-Tide.md", "Low tide.\n");
    fs::create_dir_all(root.join("manuscript/02-Nothing-yet")).unwrap();
    put(
        root,
        "characters/Wren.md",
        "---\nage: 30\n---\nKeeps the lamp.\n",
    );
    put(root, "notes/map.png", [0, 159, 146, 150]);
    put(root, "notes/old.md", [b'c', 0xe9, b'!']);
    put(root, "exports/The Lamp.pdf", "pages");
    put(root, "dictionary.txt", "Quillon\n");
    put(root, ".grimoire/project-id", "the-lamp");
    put(root, ".grimoire/writingdeck/pins.json", "{}");
    put(root, ".grimoire/trash/cut.md", "A cut scene.\n");
    put(root, ".grimoire/trash/big.png", vec![7; 1024 * 1024 + 1]);
    let kept = ".grimoire/history/manuscript/01-The-Harbour/01-Wren";
    for date in [
        "2026-10-02",
        "2026-10-30",
        "2026-11-05",
        "2026-12-24",
        "2026-12-25",
    ] {
        for time in ["080000", "090000"] {
            let text = format!("Wren at {date}, {time}.\n");
            put(root, &format!("{kept}/{date}_{time}.md"), text);
        }
    }
}

struct Laptop {
    dir: tempfile::TempDir,
    store: Store,
    marks: Marks,
}

impl Laptop {
    fn new() -> Laptop {
        let dir = tempfile::tempdir().unwrap();
        harbour(dir.path());
        let mut store = Store::create(dir.path()).unwrap();
        store.take_in(true).unwrap();
        Laptop {
            dir,
            store,
            marks: Marks::default(),
        }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn copy(&mut self, shelf: &StandIn, today: &str) -> (Sent, Vec<String>) {
        self.store.take_in(true).unwrap();
        let made = tempfile::tempdir().unwrap();
        let what = project(&self.store, made.path(), today).unwrap();
        let names = what.files.iter().map(|f| f.name.clone()).collect();
        let out = Outgoing {
            kind: Kind::Project,
            id: "the-lamp".into(),
            title: "The Lamp".into(),
            device: Device {
                id: "red".into(),
                name: "Red".into(),
            },
            book: 0,
            time: format!("{today}T10:00:00Z"),
            wros: "0.1.0-rc37".into(),
            last: 0,
            files: what.files,
            left: what.left,
        };
        let sent = send(shelf, &out, &mut self.marks, &mut || true).unwrap();
        assert_eq!(sent.untidy, None);
        (sent, names)
    }
}

/// The newest copy as a project's folder, and what had no place.
fn back(shelf: &StandIn, to: &Path) -> Result<Vec<String>> {
    let one = look(shelf)?.found.remove(0).manifest;
    let dir = tempfile::tempdir().unwrap();
    let got = dir.path().join("got");
    fetch(shelf, &one, &got, &mut |_| true)?;
    unfold(&got, to)
}

#[test]
fn a_project_comes_back_whole() {
    let shelf = StandIn::default();
    let mut red = Laptop::new();
    // Only for this laptop, or only for now.
    put(red.root(), ".grimoire/sync.json", "{}");
    put(red.root(), ".grimoire/x.lock", "");
    let (sent, names) = red.copy(&shelf, "2026-12-25");
    assert_eq!(names[0], "book.wros");
    assert_eq!(
        names[1..],
        [
            "history/2026-12-25.zip",
            "history/2026-12-24.zip",
            "history/2026-11.zip",
            "history/2026-10.zip",
            "hidden.zip",
            "files/notes/old.md",
            "files/notes/map.png",
            "files/exports/The Lamp.pdf",
            "files/.grimoire/trash/big.png",
        ]
    );
    assert!(sent.waiting.is_empty(), "{:?}", sent.waiting);
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("The Lamp");
    assert_eq!(back(&shelf, &to).unwrap(), Vec::<String>::new());
    fs::remove_file(red.root().join(".grimoire/sync.json")).unwrap();
    fs::remove_file(red.root().join(".grimoire/x.lock")).unwrap();
    assert_eq!(all(&to), all(red.root()));
    assert!(to.join("manuscript/02-Nothing-yet").is_dir());
    // It's the same book: every paragraph keeps its ID, and nothing is new.
    let mut new = Store::open(&to).unwrap();
    assert_eq!(new.book.state(), red.store.book.state());
    let before = new.book.version();
    new.take_in(true).unwrap();
    assert_eq!(new.book.version(), before);
    assert!(new.edited_copies().unwrap().is_empty());
}

#[test]
#[cfg(target_os = "linux")]
fn a_copy_leaves_private_recovery_receipts_on_the_laptop() {
    let shelf = StandIn::default();
    let mut red = Laptop::new();
    let receipts = [
        "manuscript/01-The-Harbour/.wros-pouring-12345-test",
        "exports/.wros-displaced-12345-test",
        ".grimoire/trash/.wros-pouring-12345-test",
    ];
    for at in receipts {
        put(red.root(), at, "A private recovery record.");
    }
    let (sent, _) = red.copy(&shelf, "2026-12-25");
    assert!(sent.waiting.is_empty(), "{:?}", sent.waiting);
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("The Lamp");
    assert!(back(&shelf, &to).unwrap().is_empty());
    for at in receipts {
        assert!(!to.join(at).exists(), "{at}");
        assert!(red.root().join(at).exists(), "{at}");
    }
    assert!(to.join(SCENE).is_file());
}

#[test]
fn only_what_is_new_goes_and_an_old_month_never_again() {
    let shelf = StandIn::default();
    let mut red = Laptop::new();
    red.copy(&shelf, "2026-12-25");
    assert_eq!(red.copy(&shelf, "2026-12-25").0.uploaded, 0);
    put(red.root(), SCENE, "Wren lit the old lamp.\n");
    let kept = ".grimoire/history/manuscript/01-The-Harbour/01-Wren/2026-12-25_100000.md";
    put(red.root(), kept, "Wren lit the *lamp*.\n");
    let (sent, _) = red.copy(&shelf, "2026-12-25");
    assert_eq!(sent.uploaded, 2, "the book and today");
    // In the new year December becomes one pack.
    let (sent, names) = red.copy(&shelf, "2027-01-01");
    assert_eq!(sent.uploaded, 1);
    assert!(names.contains(&"history/2026-12.zip".to_string()));
    assert!(!names.contains(&"history/2026-12-24.zip".to_string()));
    assert_eq!(red.copy(&shelf, "2027-01-02").0.uploaded, 0);
}

#[test]
fn a_changed_plain_copy_still_waits_for_the_writer() {
    let shelf = StandIn::default();
    let mut red = Laptop::new();
    let file = "typst/characters/Wren.typ";
    let text = fs::read_to_string(red.root().join(file)).unwrap();
    put(red.root(), file, text.replace("Keeps", "Kept"));
    let mine = "typst/my own.typ";
    put(red.root(), mine, "mine");
    let (_, names) = red.copy(&shelf, "2026-12-25");
    let typst = names.iter().filter(|n| n.contains("typst/")).count();
    assert_eq!(typst, 2, "{names:?}");
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("new");
    assert!(back(&shelf, &to).unwrap().is_empty());
    assert_eq!(all(&to), all(red.root()));
    let edited = Store::open(&to).unwrap().edited_copies().unwrap();
    assert_eq!(edited, red.store.edited_copies().unwrap());
    assert_eq!(edited.len(), 1);
}

#[test]
fn what_stays_out_is_named() {
    let shelf = StandIn::default();
    let mut red = Laptop::new();
    put(red.root(), ".git/HEAD", "ref: refs/heads/main\n");
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc/passwd", red.root().join("notes/link")).unwrap();
    let (sent, names) = red.copy(&shelf, "2026-12-25");
    let left: Vec<_> = sent.waiting.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(left[0], ".git");
    #[cfg(unix)]
    assert_eq!(left[1..], ["notes/link"]);
    assert!(sent.waiting.iter().all(|w| w.why.is_some()));
    assert!(
        !names
            .iter()
            .any(|n| n.contains(".git/") || n.contains("link"))
    );
}

#[test]
fn a_scene_newer_than_the_book_waits_for_the_next_copy() {
    let mut red = Laptop::new();
    red.store.take_in(true).unwrap();
    put(red.root(), "manuscript/01-The-Harbour/03-New.md", "New.\n");
    let made = tempfile::tempdir().unwrap();
    let what = project(&red.store, made.path(), "2026-12-25").unwrap();
    let loose = "files/exports/The Lamp.pdf";
    assert!(what.files.iter().any(|f| f.name == loose));
    assert!(!what.files.iter().any(|f| f.name.contains("03-New")));
}

#[cfg(target_os = "linux")]
#[test]
fn r7_a_failed_second_read_does_not_lose_the_committed_book_copy() {
    use std::os::unix::fs::PermissionsExt as _;

    let red = Laptop::new();
    let scene = red.root().join(SCENE);
    fs::set_permissions(&scene, fs::Permissions::from_mode(0o000)).unwrap();
    assert!(fs::read(&scene).is_err());
    let made = tempfile::tempdir().unwrap();
    let result = project(&red.store, made.path(), "2026-12-25");
    fs::set_permissions(&scene, fs::Permissions::from_mode(0o600)).unwrap();
    let what = result.unwrap();
    assert!(
        what.left
            .iter()
            .any(|item| item.why.as_ref().is_some_and(|why| why.contains(SCENE)))
    );
    assert!(!what.files.iter().any(|f| f.name.ends_with(SCENE)));
    assert!(
        what.files
            .iter()
            .any(|f| f.name == "files/exports/The Lamp.pdf")
    );
    let into = made.path().join("back");
    unfold(made.path(), &into).unwrap();
    assert_eq!(
        fs::read_to_string(into.join(SCENE)).unwrap(),
        fs::read_to_string(scene).unwrap()
    );
}

/// One scene can't be read just then, and another is newer than the book. The
/// copy names both, and can still be brought back.
#[cfg(target_os = "linux")]
#[test]
fn a_new_scene_beside_one_that_cant_be_read_waits_too() {
    use std::os::unix::fs::PermissionsExt as _;
    for new in ["manuscript/01-The-Harbour/03-New.md", "notes/New.md"] {
        let mut red = Laptop::new();
        red.store.take_in(true).unwrap();
        let scene = red.root().join(SCENE);
        put(red.root(), new, "New.\n");
        fs::set_permissions(&scene, fs::Permissions::from_mode(0o000)).unwrap();
        assert!(fs::read(&scene).is_err());
        let made = tempfile::tempdir().unwrap();
        let result = project(&red.store, made.path(), "2026-12-25");
        fs::set_permissions(&scene, fs::Permissions::from_mode(0o600)).unwrap();
        let what = result.unwrap();
        for file in &what.files {
            if let What::File(from) = &file.what
                && file.name != BOOK
            {
                let to = made.path().join(&file.name);
                fs::create_dir_all(to.parent().unwrap()).unwrap();
                fs::copy(from, to).unwrap();
            }
        }
        let into = made.path().join("back");
        unfold(made.path(), &into).unwrap();
        assert!(into.join(SCENE).is_file() && !into.join(new).exists());
        assert!(into.join("exports/The Lamp.pdf").is_file());
        assert!(what.left.iter().any(|item| item.name == new), "{new}");
    }
}

/// Files as if they had been fetched.
fn fetched(red: &mut Laptop) -> tempfile::TempDir {
    let shelf = StandIn::default();
    red.copy(&shelf, "2026-12-25");
    let one = look(&shelf).unwrap().found.remove(0).manifest;
    let dir = tempfile::tempdir().unwrap();
    fetch(&shelf, &one, &dir.path().join("got"), &mut |_| true).unwrap();
    dir
}

/// A note that wasn't text goes along as a file. Somebody saves it as text just
/// before it's sent, so the book doesn't have it yet.
#[test]
fn a_note_mended_while_the_copy_is_sent_comes_back() {
    let mut red = Laptop::new();
    let dir = fetched(&mut red);
    let got = dir.path().join("got");
    fs::write(got.join("files/notes/old.md"), "A café.\n").unwrap();
    let to = dir.path().join("back");
    assert_eq!(unfold(&got, &to).unwrap(), Vec::<String>::new());
    let note = || fs::read_to_string(to.join("notes/old.md")).unwrap();
    assert_eq!(note(), "A café.\n");
    let mut store = Store::open(&to).unwrap();
    store.take_in(true).unwrap();
    let working = store.book.working();
    let prose = working.prose();
    assert_eq!(prose["notes/old.md"].typst.trim(), "A café.");
    assert_eq!(note(), "A café.\n");
}

#[test]
fn without_the_book_there_is_no_project() {
    let mut red = Laptop::new();
    let dir = fetched(&mut red);
    let (got, to) = (dir.path().join("got"), dir.path().join("new"));
    // One more or less of the small packs is no reason to give nothing back.
    fs::remove_file(got.join("history/2026-10.zip")).unwrap();
    unfold(&got, &to).unwrap();
    assert!(!all(&to).keys().any(|at| at.contains("2026-10")));
    let book = fs::read(got.join("book.wros")).unwrap();
    for (n, damage) in [&book[..book.len() / 2], b"", b"WrOS book 2 x 1\nx"]
        .into_iter()
        .enumerate()
    {
        fs::write(got.join("book.wros"), damage).unwrap();
        let new = unfold(&got, &dir.path().join(format!("bad-{n}")));
        assert!(new.is_err());
        assert_eq!(new == Err(Trouble::Newer), n == 2, "{n}: {new:?}");
    }
    fs::remove_file(got.join("book.wros")).unwrap();
    let new = unfold(&got, &dir.path().join("none"));
    assert!(matches!(new, Err(Trouble::Damaged(_))));
    // Never into a folder that is there.
    fs::write(got.join("book.wros"), &book).unwrap();
    let before = all(&to);
    assert!(unfold(&got, &to).is_err());
    assert_eq!(all(&to), before);
}

#[test]
fn nothing_in_a_copy_gets_past_the_projects_folder() {
    use std::io::Write as _;
    let mut red = Laptop::new();
    let dir = fetched(&mut red);
    let (got, to) = (dir.path().join("got"), dir.path().join("new"));
    let file = fs::File::create(got.join("hidden.zip")).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    let bad = [
        "../away.md",
        ".grimoire/../../away.md",
        "/away.md",
        "manuscript/away.md",
        ".grimoire/book/changes.wros",
        ".grimoire/sync.json",
        ".grimoire/writingdeck/pins.json",
    ];
    for at in bad.iter().chain(&[".grimoire/fine"]) {
        let how = zip::write::SimpleFileOptions::default();
        zip.start_file(*at, how).unwrap();
        zip.write_all(b"other words").unwrap();
    }
    zip.finish().unwrap();
    // The book has this one already.
    put(&got, &format!("files/{SCENE}"), "Other words.\n");
    put(&got, "files/.grimoire/book/book.wros", "Other words.\n");
    let mut left = unfold(&got, &to).unwrap();
    left.sort();
    let mut want: Vec<String> = bad.iter().map(|at| at.to_string()).collect();
    want.push(SCENE.into());
    want.push(".grimoire/book/book.wros".into());
    want.sort();
    assert_eq!(left, want);
    let files = all(&to);
    assert!(files.contains_key(".grimoire/fine"));
    assert_eq!(files[SCENE], fs::read(red.root().join(SCENE)).unwrap());
    let beside: Vec<_> = fs::read_dir(dir.path()).unwrap().collect();
    assert_eq!(beside.len(), 2, "{beside:?}");
}

/// A camera or an old archive can date a file before 1970.
#[test]
fn a_file_dated_before_1970_changes_the_stamp_too() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("old.jpg");
    let day = std::time::Duration::from_secs(86_400);
    let stamp = |bytes: &[u8], days: u32| {
        fs::write(&file, bytes).unwrap();
        let open = fs::File::options().write(true).open(&file).unwrap();
        open.set_modified(std::time::UNIX_EPOCH - day * days)
            .unwrap();
        crate::source::stamp_files([(file.clone(), "old.jpg".to_string())].into_iter())
    };
    let was = stamp(b"sea", 10);
    assert_eq!(stamp(b"sea", 10), was);
    assert_ne!(stamp(b"sea and sky", 10), was);
    assert_ne!(stamp(b"sky", 11), was);
}

#[test]
fn a_stamp_is_the_same_until_a_file_changes() {
    let red = Laptop::new();
    let root = red.root().to_path_buf();
    let mut last = stamp(&root);
    assert_eq!(stamp(&root), last);
    // What only WrOS's own book file says is known from the other files.
    fs::write(root.join(".grimoire/book/more"), "x").unwrap();
    assert_eq!(stamp(&root), last);
    put(&root, "images/new.png", "new");
    let mut changed = |what: &str| {
        let now = stamp(&root);
        assert_ne!(now, last, "{what}");
        last = now;
    };
    changed("a new file");
    put(&root, "images/new.png", "newer");
    changed("another size");
    let file = fs::File::options()
        .write(true)
        .open(root.join("images/new.png"))
        .unwrap();
    file.set_modified(std::time::UNIX_EPOCH).unwrap();
    changed("another time");
    fs::rename(root.join("images/new.png"), root.join("images/old.png")).unwrap();
    changed("another name");
    fs::remove_file(root.join("images/old.png")).unwrap();
    changed("one is gone");
}
