use super::*;
use crate::working::tests::{files, project};
use crate::{Judged, Pick};

const WREN: &str = "manuscript/01-Part/01-Harbour/01-Wren.md";
const HARBOUR: &str = "typst/manuscript/01-Part/01-Harbour.typ";

fn book_file(root: &Path, name: &str) -> PathBuf {
    root.join(DIR).join(name)
}

fn change(root: &Path, at: &str, from: &str, to: &str) {
    let was = fs::read_to_string(root.join(at)).unwrap();
    assert!(was.contains(from), "{at}: {was}");
    fs::write(root.join(at), was.replace(from, to)).unwrap();
}

/// Every file of the project but the book's own and the copies.
fn own(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut all = files(root);
    all.retain(|at, _| !at.starts_with(DIR) && !at.starts_with("typst/"));
    all
}

fn guarded(path: &Path, text: Option<&str>) -> Result<()> {
    match text {
        Some(text) => {
            fs::create_dir_all(path.parent().unwrap())?;
            atomic::write(path, text.as_bytes())
        }
        None => Ok(fs::remove_file(path)?),
    }
}

#[cfg(target_os = "linux")]
#[test]
fn an_unlocked_drive_still_allows_only_one_local_book_writer() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    UNLOCKED_DRIVE.set(true);
    let first = Store::create(&root).unwrap();
    let duplicate = Store::open(&root);
    drop(first);
    let busy = matches!(duplicate, Err(e) if e.is::<Busy>());
    let next = Store::open(&root);
    UNLOCKED_DRIVE.set(false);
    assert!(busy);
    assert!(next.is_ok());
}

#[cfg(target_os = "linux")]
#[test]
fn r6_book_reads_do_not_wait_for_pipes() {
    use std::os::unix::fs::FileTypeExt as _;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    let dir = tempfile::tempdir().unwrap();
    let (say, said) = mpsc::channel();
    let targets = [
        BOOK,
        BEFORE,
        CHANGES,
        SEEN,
        WRITING,
        "forgetting.json",
        "forgot.json",
        HARBOUR,
    ];
    for (i, at) in targets.into_iter().enumerate() {
        let base = dir.path().join(i.to_string());
        fs::create_dir(&base).unwrap();
        let root = project(&base);
        let store = Store::create(&root).unwrap();
        let path = if at == HARBOUR {
            root.join(at)
        } else {
            book_file(&root, at)
        };
        if path.exists() {
            fs::remove_file(&path).unwrap();
        }
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        let say = say.clone();
        std::thread::spawn(move || {
            match at {
                HARBOUR => {
                    assert!(store.edited_copies().unwrap().is_empty());
                    assert!(!store.is_plain_copy(HARBOUR));
                }
                "forgot.json" => assert_eq!(crate::forget::count(&root), 0),
                _ => {
                    drop(store);
                    assert!(Store::open(&root).is_err());
                }
            }
            assert!(path.symlink_metadata().unwrap().file_type().is_fifo());
            say.send(at).unwrap();
        });
    }
    drop(say);
    let until = Instant::now() + Duration::from_secs(20);
    let mut waiting: BTreeSet<_> = targets.into_iter().collect();
    while !waiting.is_empty() {
        let at = said
            .recv_timeout(until.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|e| panic!("did not finish reading {waiting:?}: {e}"));
        waiting.remove(at);
    }
}

#[test]
fn making_a_book_changes_nothing_that_was_there() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let before = own(&root);
    let store = Store::create(&root).unwrap();
    assert_eq!(own(&root), before);
    let copy = fs::read_to_string(root.join(HARBOUR)).unwrap();
    assert!(copy.starts_with("#import \"../../wros.typ\": *; #show: wros\n\n\n#scene("));
    assert!(copy.contains("Wren lit the _old_ lamp."));
    assert!(root.join("typst/characters/Wren.typ").exists());
    drop(store);
    assert!(Store::create(&root).is_err(), "never a second one");
}

#[test]
fn every_save_is_there_after_opening_again() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    for n in 0..5 {
        change(&root, WREN, "went out", &format!("word{n} went out"));
        assert_eq!(store.take_in(false).unwrap().texts.len(), 1);
    }
    let before = store.book.state();
    let whole = fs::read(book_file(&root, BOOK)).unwrap();
    drop(store);
    let mut store = Store::open(&root).unwrap();
    assert_eq!(store.book.state(), before);
    assert!(store.notice.is_none());
    // The big file wasn't written again for a word.
    assert_eq!(fs::read(book_file(&root, BOOK)).unwrap(), whole);
    assert!(store.is_current().unwrap());
    change(&root, WREN, "word1", "other");
    assert!(!store.is_current().unwrap());
}

#[test]
fn a_save_cut_off_at_any_byte_loses_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    change(&root, WREN, "old", "older");
    store.take_in(false).unwrap();
    let first = fs::metadata(book_file(&root, CHANGES)).unwrap().len();
    change(&root, WREN, "older", "oldest");
    store.take_in(false).unwrap();
    drop(store);
    let all = fs::read(book_file(&root, CHANGES)).unwrap();
    let saved = files(&root);
    for cut in (first as usize..all.len()).step_by(7) {
        for (at, bytes) in &saved {
            fs::write(root.join(at), bytes).unwrap();
        }
        fs::write(book_file(&root, CHANGES), &all[..cut]).unwrap();
        let mut store = Store::open(&root).unwrap();
        let said = |s: &Store, w: &str| s.book.state().texts.values().any(|t| t.typst.contains(w));
        assert!(said(&store, "older"), "what was whole is there");
        // The folder has the rest.
        store.take_in(false).unwrap();
        assert!(said(&store, "oldest"));
        drop(store);
        assert!(!Store::open(&root).unwrap().notice.is_some());
    }
}

/// A change that can't be read hides those saved after it. Somebody may still
/// get words out of them.
#[test]
fn changes_behind_a_damaged_one_are_kept() {
    for (damaged, also_the_book) in [(1, false), (1, true), (2, false)] {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let mut store = Store::create(&root).unwrap();
        let mut ends = vec![0];
        for (from, to) in [
            ("old", "older"),
            ("older", "harbour"),
            ("harbour", "oldest"),
        ] {
            change(&root, WREN, from, to);
            store.take_in(false).unwrap();
            ends.push(fs::metadata(book_file(&root, CHANGES)).unwrap().len() as usize);
        }
        drop(store);
        if also_the_book {
            fs::copy(book_file(&root, BOOK), book_file(&root, BEFORE)).unwrap();
            fs::write(book_file(&root, BOOK), "WrOS bo").unwrap();
        }
        let path = book_file(&root, CHANGES);
        let mut all = fs::read(&path).unwrap();
        all[ends[damaged] - 1] ^= 0x20;
        fs::write(&path, &all).unwrap();
        let mut store = Store::open(&root).unwrap();
        assert!(store.notice.take().is_some(), "{damaged} {also_the_book}");
        store.take_in(true).unwrap();
        drop(store);
        let store = Store::open(&root).unwrap();
        assert!(store.notice.is_none());
        let has = |w: &str| {
            store
                .book
                .state()
                .texts
                .values()
                .any(|t| t.typst.contains(w))
        };
        assert!(has("oldest"));
        drop(store);
        let kept = files(&root).into_iter().find(|(_, bytes)| *bytes == all);
        let (at, _) = kept.unwrap_or_else(|| panic!("{damaged} {also_the_book}: it's gone"));
        assert!(at.ends_with(".damaged.wros"), "{at}");
    }
}

/// A save that failed couldn't take back its half, or the saves that came
/// before are gone.
#[test]
fn a_save_never_builds_on_changes_it_does_not_know() {
    for left in ["half", "nothing", "other"] {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let mut store = Store::create(&root).unwrap();
        change(&root, WREN, "old", "older");
        store.take_in(false).unwrap();
        let path = book_file(&root, CHANGES);
        let mut all = fs::read(&path).unwrap();
        match left {
            "half" => all.extend_from_slice(&all.clone()[..40]),
            "nothing" => all.clear(),
            _ => all.truncate(all.len() - 1),
        }
        fs::write(&path, all).unwrap();
        change(&root, WREN, "older", "oldest");
        store.take_in(false).unwrap();
        let (state, version) = (store.book.state(), store.book.version());
        drop(store);
        let store = Store::open(&root).unwrap();
        assert_eq!(store.book.state(), state, "{left}");
        assert_eq!(store.book.version(), version, "{left}");
    }
}

#[test]
fn a_damaged_book_falls_back_to_the_one_before() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    change(&root, WREN, "old", "older");
    store.take_in(false).unwrap();
    store.put_together().unwrap();
    change(&root, WREN, "older", "oldest");
    store.take_in(false).unwrap();
    let words = store.book.working();
    drop(store);
    let path = book_file(&root, BOOK);
    let good = fs::read(&path).unwrap();
    let mut kept = Vec::new();
    for at in [0, 5, 20, 60, good.len() / 2, good.len() - 1] {
        let mut bad = good.clone();
        bad[at] ^= 0x20;
        fs::write(&path, &bad).unwrap();
        let mut store = Store::open(&root).unwrap();
        assert!(store.notice.is_some(), "byte {at}");
        store.take_in(true).unwrap();
        assert_eq!(store.book.working().prose(), words.prose());
        drop(store);
        // The next opening has nothing to say.
        assert!(Store::open(&root).unwrap().notice.is_none());
        kept.push(bad);
        let left: Vec<_> = files(&root).into_values().collect();
        assert!(kept.iter().all(|bad| left.contains(bad)), "byte {at}");
    }
}

#[test]
fn a_newer_books_file_is_refused_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    drop(Store::create(&root).unwrap());
    let path = book_file(&root, BOOK);
    let new = String::from_utf8_lossy(&fs::read(&path).unwrap()[..11]).replace('1', "2");
    let mut bytes = fs::read(&path).unwrap();
    bytes[..11].copy_from_slice(new.as_bytes());
    fs::write(&path, &bytes).unwrap();
    let e = format!("{:#}", Store::open(&root).err().unwrap());
    assert!(e.contains("newer version of WrOS"), "{e}");
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn one_program_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let store = Store::create(&root).unwrap();
    let e = Store::open(&root).err().unwrap().to_string();
    assert!(e.contains("open in another"), "{e}");
    drop(store);
    Store::open(&root).unwrap();
}

/// It looks for a book only once nobody else can make one.
#[test]
fn a_book_is_never_made_beside_one_that_is_open() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let store = Store::create(&root).unwrap();
    let e = Store::create(&root).err().unwrap();
    assert!(e.is::<Busy>(), "{e}");
    drop(store);
    let e = Store::create(&root).err().unwrap().to_string();
    assert!(e.contains("already"), "{e}");
}

#[test]
fn a_change_from_another_device_reaches_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    let (root, other) = (project(dir.path()), dir.path().join("other"));
    let mut store = Store::create(&root).unwrap();
    // The other device starts from this one's file, in an empty folder.
    let mut far = Book::read(from_file(&to_file(&store.book).unwrap()).unwrap()).unwrap();
    let mut w = far.working();
    w.folders[0].scenes[0].typst = w.folders[0].scenes[0].typst.replace("lamp", "lantern");
    w.folders[1].place = "manuscript/01-Part/03-Storm".into();
    w.pages.remove("notes/ideas/Later.md").unwrap();
    far.take_in(&w, true).unwrap();
    let Judged::Fits(t) = store.book.judge(&far.bytes().unwrap()).unwrap() else {
        panic!("asked");
    };
    store.book.accept(t).unwrap();
    store.save().unwrap();
    let done = store.write_out(guarded).unwrap();
    assert_eq!(
        done,
        [
            WREN,
            "manuscript/01-Part/03-Storm/01-Night.md",
            "manuscript/01-Part/02-Storm/01-Night.md",
            "notes/ideas/Later.md"
        ]
    );
    assert!(
        fs::read_to_string(root.join(WREN))
            .unwrap()
            .contains("lantern")
    );
    assert!(store.write_out(guarded).unwrap().is_empty());
    assert!(store.is_current().unwrap());
    // And a folder with nothing in it gets the whole project.
    fs::create_dir_all(other.join(DIR)).unwrap();
    fs::write(book_file(&other, BOOK), to_file(&store.book).unwrap()).unwrap();
    Store::open(&other).unwrap().write_out(guarded).unwrap();
    assert_eq!(own(&other), own(&root));
}

#[test]
fn a_copy_changed_outside_is_offered_and_never_written_over() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    assert!(store.edited_copies().unwrap().is_empty());
    change(&root, HARBOUR, "Nobody came.", "Everybody came.");
    // Words written in the app meanwhile don't wipe it out.
    change(&root, WREN, "went out", "burned");
    store.take_in(false).unwrap();
    let edited = store.edited_copies().unwrap();
    assert_eq!(edited.len(), 1);
    assert_eq!(edited[0].file, HARBOUR);
    store.leave_copy(&edited[0]).unwrap();
    let kept = root.join("typst/manuscript/01-Part/01-Harbour.changed-1.typ");
    assert!(fs::read_to_string(kept).unwrap().contains("Everybody"));
    assert!(
        fs::read_to_string(root.join(HARBOUR))
            .unwrap()
            .contains("burned")
    );
    assert!(store.edited_copies().unwrap().is_empty());

    change(&root, HARBOUR, "Nobody came.", "Everybody came.");
    let edited = store.edited_copies().unwrap();
    // Stopped halfway, it's asked about again.
    let full = store.take_copy(&edited[0], |_, _| anyhow::bail!("the disk is full"));
    assert!(full.is_err());
    drop(store);
    let mut store = Store::open(&root).unwrap();
    store.take_in(false).unwrap();
    assert_eq!(store.edited_copies().unwrap(), edited);
    store.take_copy(&edited[0], guarded).unwrap();
    let tide = root.join("manuscript/01-Part/01-Harbour/02-Tide.md");
    assert!(
        fs::read_to_string(tide)
            .unwrap()
            .contains("Everybody came.")
    );
    assert!(store.edited_copies().unwrap().is_empty());

    change(&root, HARBOUR, "Everybody came.", "#let x = [");
    let edited = store.edited_copies().unwrap();
    assert!(store.take_copy(&edited[0], guarded).is_err());
    assert!(!store.edited_copies().unwrap().is_empty(), "still offered");
}

/// A copy with changes in two scenes stops after the first. It's asked about
/// again with both, and what was written since stays.
#[test]
fn a_changed_copy_that_stops_between_two_scenes_is_offered_whole() {
    for written_since in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let mut store = Store::create(&root).unwrap();
        change(&root, HARBOUR, "Nobody came.", "Everybody came.");
        change(&root, HARBOUR, "went out", "burned");
        let edited = store.edited_copies().unwrap().remove(0);
        let before = own(&root);
        let mut wrote = 0;
        let stopped = store.take_copy(&edited, |path, text| {
            wrote += 1;
            anyhow::ensure!(wrote < 2, "the disk is full");
            guarded(path, text)
        });
        assert!(stopped.is_err());
        assert_eq!(wrote, 2);
        drop(store);
        let day = own(&root).into_iter().find(|(at, b)| before[at] != *b);
        let (first, _) = day.unwrap();
        if written_since {
            let mut words = fs::read_to_string(root.join(&first)).unwrap();
            words.push_str("\nWritten since.\n");
            fs::write(root.join(&first), words).unwrap();
        }
        let mut store = Store::open(&root).unwrap();
        if !written_since {
            assert_eq!(own(&root), before);
        }
        store.take_in(true).unwrap();
        let again = store.edited_copies().unwrap().remove(0);
        assert_eq!(again.typst, edited.typst);
        let now = fs::read_to_string(root.join(&first)).unwrap();
        assert_eq!(now.contains("Written since."), written_since);
        if !written_since {
            store.take_copy(&again, guarded).unwrap();
            let all = own(&root);
            let has = |words: &str| {
                let words = words.as_bytes();
                all.values()
                    .any(|b| b.windows(words.len()).any(|w| w == words))
            };
            assert!(has("Everybody came.") && has("burned"));
        }
    }
}

#[test]
fn a_changed_copy_must_still_match_what_was_offered() {
    for take in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let mut store = Store::create(&root).unwrap();
        change(&root, HARBOUR, "Nobody came.", "Everybody came.");
        let offered = store.edited_copies().unwrap().remove(0);
        change(&root, HARBOUR, "Everybody came.", "Somebody came.");
        let current = fs::read_to_string(root.join(HARBOUR)).unwrap();
        let before = own(&root);
        let result = if take {
            store.take_copy(&offered, guarded).map(drop)
        } else {
            store.leave_copy(&offered)
        };
        assert!(result.is_err());
        assert_eq!(own(&root), before);
        assert_eq!(fs::read_to_string(root.join(HARBOUR)).unwrap(), current);
        assert_eq!(store.edited_copies().unwrap()[0].typst, current);
    }
}

#[test]
fn a_changed_copy_cannot_take_the_place_of_newer_scene_words() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    change(&root, HARBOUR, "Nobody came.", "Everybody came.");
    let offered = store.edited_copies().unwrap().remove(0);
    change(&root, WREN, "went out", "burned");
    store.take_in(false).unwrap();
    assert!(store.take_copy(&offered, guarded).is_err());
    assert!(
        fs::read_to_string(root.join(WREN))
            .unwrap()
            .contains("burned")
    );
    let up_to_date = store.edited_copies().unwrap().remove(0);
    store.take_copy(&up_to_date, guarded).unwrap();
}

const STORM: &str = "typst/manuscript/01-Part/02-Storm.typ";

/// The first scene of a chapter's copy, with the line that begins it.
fn first_scene(root: &Path) -> String {
    let copy = fs::read_to_string(root.join(HARBOUR)).unwrap();
    let mut scenes = copy.split("#scene(").skip(1);
    format!("#scene({}", scenes.next().unwrap().trim_end())
}

#[test]
fn a_copy_with_one_scene_twice_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    let copy = fs::read_to_string(root.join(HARBOUR)).unwrap();
    let again = first_scene(&root).replace("Wren lit", "Ada lit");
    fs::write(root.join(HARBOUR), format!("{copy}\n\n{again}\n")).unwrap();
    let edited = store.edited_copies().unwrap();
    let (folder, book) = (own(&root), store.book.state());
    let e = store.take_copy(&edited[0], guarded).unwrap_err();
    assert!(e.to_string().contains("twice"), "{e}");
    assert!(own(&root) == folder, "a file changed");
    assert_eq!(store.book.state(), book);
    assert_eq!(store.edited_copies().unwrap(), edited, "still offered");
}

#[test]
fn a_scene_put_in_another_chapters_copy_takes_no_other_ones_place() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let storm = root.join("manuscript/01-Part/02-Storm");
    fs::write(storm.join("01-Wren.md"), "Another Wren.\n").unwrap();
    let mut store = Store::create(&root).unwrap();
    let before = own(&root);
    let copy = fs::read_to_string(root.join(STORM)).unwrap();
    let scene = first_scene(&root);

    // Its new name comes after the other Wren scene in the outline. Put before that one,
    // it would move.
    let place = copy.match_indices("#scene(").nth(1).unwrap().0;
    let between = format!("{}{scene}\n\n{}", &copy[..place], &copy[place..]);
    fs::write(root.join(STORM), between).unwrap();
    let edited = store.edited_copies().unwrap();
    assert!(store.take_copy(&edited[0], guarded).is_err());
    assert_eq!(own(&root), before);
    assert_eq!(store.edited_copies().unwrap(), edited);

    fs::write(root.join(STORM), format!("{copy}\n\n{scene}\n")).unwrap();
    let edited = store.edited_copies().unwrap();
    store.take_copy(&edited[0], guarded).unwrap();
    let there = |name: &str| fs::read_to_string(storm.join(name)).unwrap_or_default();
    assert!(there("01-Wren.md").contains("Another Wren."));
    let new = there("01-Wren-2.md");
    assert!(new.starts_with("---\ntitle: Wren\n"), "{new}");
    assert!(new.contains("Wren lit the *old* lamp."), "{new}");
    assert_eq!(fs::read(root.join(WREN)).unwrap(), before[WREN]);
    // From here on they are two scenes, each with its own name.
    fs::rename(storm.join("01-Wren-2.md"), storm.join("05-Lamp.md")).unwrap();
    store.take_in(true).unwrap();
    let folder = Reader::default().read(&root).unwrap();
    assert_eq!(store.book.working().prose(), folder.prose());
}

/// A scene gets its file's name from its ID when nobody described it.
#[test]
fn a_scene_typed_into_a_copy_stays_in_its_chapter() {
    for id in ["foo/bar", "../../notes/bar", "", "a\\b", &"long".repeat(99)] {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let mut store = Store::create(&root).unwrap();
        let before = own(&root);
        let copy = fs::read_to_string(root.join(STORM)).unwrap();
        let typed = format!("{copy}\n\n#scene(\"{id}\")\n\nTyped in Typst.\n");
        fs::write(root.join(STORM), typed).unwrap();
        let edited = store.edited_copies().unwrap();
        store.take_copy(&edited[0], guarded).unwrap();
        let now = own(&root);
        let new: Vec<&String> = now.keys().filter(|at| !before.contains_key(*at)).collect();
        assert_eq!(new.len(), 1, "{id}: {new:?}");
        let at = Path::new(new[0]);
        assert_eq!(
            at.parent(),
            Some(Path::new("manuscript/01-Part/02-Storm")),
            "{id}"
        );
        assert!(
            fs::read_to_string(root.join(at))
                .unwrap()
                .contains("Typed in Typst.")
        );
        let state = store.book.state();
        store.take_in(true).unwrap();
        assert_eq!(store.book.state(), state, "{id}");
    }
}

/// In Typst words can go on right behind the line that begins a scene.
#[test]
fn words_behind_a_scenes_line_are_words_of_that_scene() {
    for (tail, want) in [
        (" #text(\"New words\")", "New words"),
        (" New words (\"so\")", "New words (\"so\")"),
        ("New words", "New words"),
        ("  ", ""),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let mut store = Store::create(&root).unwrap();
        let names: Vec<String> = own(&root).into_keys().collect();
        let copy = fs::read_to_string(root.join(HARBOUR)).unwrap();
        let first = copy.lines().find(|l| l.starts_with("#scene(")).unwrap();
        let typed = copy.replace(first, &format!("{first}{tail}"));
        fs::write(root.join(HARBOUR), typed).unwrap();
        let edited = store.edited_copies().unwrap();
        store.take_copy(&edited[0], guarded).unwrap();
        let now: Vec<String> = own(&root).into_keys().collect();
        assert_eq!(now, names, "{tail:?}");
        let page = fs::read_to_string(root.join(WREN)).unwrap();
        assert!(page.contains(want), "{tail:?}: {page}");
        assert!(
            page.contains("Wren lit the *old* lamp."),
            "{tail:?}: {page}"
        );
        let state = store.book.state();
        store.take_in(true).unwrap();
        assert_eq!(store.book.state(), state, "{tail:?}");
    }
}

/// A folder can have the name of another one's copy.
#[test]
fn a_folder_named_like_a_copy_has_its_own_copies() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let all = [
        ("notes/Maps.md", "Of the coast."),
        ("notes/Maps.typ/Old.md", "Of the river."),
        ("notes/Maps.typ.d/Old.md", "Of the town."),
    ];
    for later in [false, true] {
        for (at, _) in all {
            let _ = fs::remove_dir_all(root.join(at).parent().unwrap().join("Maps.typ"));
            let _ = fs::remove_file(root.join(at));
        }
        let _ = fs::remove_dir_all(root.join(DIR));
        let _ = fs::remove_dir_all(root.join(COPIES));
        let put = |(at, words): (&str, &str)| {
            fs::create_dir_all(root.join(at).parent().unwrap()).unwrap();
            fs::write(root.join(at), words).unwrap();
        };
        put(all[0]);
        let mut store = if later {
            let store = Store::create(&root).unwrap();
            put(all[1]);
            put(all[2]);
            store
        } else {
            put(all[1]);
            put(all[2]);
            Store::create(&root).unwrap()
        };
        store.take_in(true).unwrap();
        let copies = copies(&store.book.state());
        for (_, words) in all {
            let there = copies.values().filter(|(at, _)| {
                fs::read_to_string(root.join(at)).is_ok_and(|copy| copy.contains(words))
            });
            assert_eq!(there.count(), 1, "{words}, {later}");
        }
        assert!(store.edited_copies().unwrap().is_empty(), "{later}");
    }
}

/// Typst reads an example in backticks, or a comment, as it stands.
#[test]
fn an_example_of_a_scenes_line_begins_no_scene() {
    let tide = "manuscript/01-Part/01-Harbour/02-Tide.md";
    for example in [
        "```\n#scene(\"example\")\n```",
        "/* later:\n\n#scene(\"example\")\n\n*/",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let mut store = Store::create(&root).unwrap();
        let names: Vec<String> = own(&root).into_keys().collect();
        let words = format!("Nobody came.\n\n{example}\n\nThe end.");
        change(&root, HARBOUR, "Nobody came.", &words);
        let edited = store.edited_copies().unwrap();
        store.take_copy(&edited[0], guarded).unwrap();
        let now: Vec<String> = own(&root).into_keys().collect();
        assert_eq!(now, names, "{example}");
        let page = fs::read_to_string(root.join(tide)).unwrap();
        // The words around it are ordinary words still.
        assert!(page.starts_with("The tide was early.\n%% check"), "{page}");
        assert!(page.contains(example), "{page}");
        assert!(page.contains("\nThe end."), "{page}");
        assert!(store.take_in(true).unwrap().texts.is_empty(), "{example}");
    }
}

#[test]
fn a_file_somebody_wrote_in_since_isnt_removed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Later.md");
    fs::write(&path, "Written since.").unwrap();
    assert!(!remove_same(&path, &mark_of(b"As it was.")).unwrap());
    assert_eq!(fs::read(&path).unwrap(), b"Written since.");
    assert!(remove_same(&path, &mark_of(b"Written since.")).unwrap());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

/// Another program saves in a copy after WrOS looked at it, and before the new
/// copy is in its place.
#[cfg(target_os = "linux")]
#[test]
fn a_copy_changed_while_a_new_one_is_written_is_offered() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    let copy = root.join(HARBOUR);
    let folder = copy.parent().unwrap();
    let theirs = fs::read_to_string(&copy).unwrap();
    let theirs = theirs.replace("Nobody came.", "Everybody came.");
    change(&root, WREN, "went out", "burned");
    // A save that looks again waits for this, with the new words ready.
    let turn = File::open(folder).unwrap();
    turn.try_lock().unwrap();
    let done = AtomicBool::new(false);
    let ready = || {
        let mut all = fs::read_dir(folder).unwrap().flatten();
        all.any(|e| atomic::is_temp(&e.path()))
    };
    let pause = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
    let begun = std::time::Instant::now();
    let editor = || {
        loop {
            if ready() {
                pause(100);
                if ready() {
                    break;
                }
            }
            // The save would wait for ever if it made nothing before its turn.
            if done.load(Ordering::Relaxed) || begun.elapsed().as_secs() > 60 {
                turn.unlock().unwrap();
                return false;
            }
            pause(1);
        }
        fs::write(&copy, &theirs).unwrap();
        turn.unlock().unwrap();
        true
    };
    let (in_between, taken) = std::thread::scope(|s| {
        let editor = s.spawn(editor);
        let taken = store.take_in(false);
        done.store(true, Ordering::Relaxed);
        (editor.join().unwrap(), taken)
    });
    taken.unwrap();
    assert!(in_between, "it was written over without another look");
    assert_eq!(fs::read_to_string(&copy).unwrap(), theirs);
    let edited = store.edited_copies().unwrap();
    assert_eq!(edited.len(), 1);
    assert_eq!(edited[0].typst, theirs);
}

/// The copy is written before the note that says so. The power goes in
/// between, and the scene changes before WrOS takes it in again.
#[test]
fn a_copy_wros_wrote_before_a_power_cut_isnt_somebodys_work() {
    for cut in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let mut store = Store::create(&root).unwrap();
        let seen = fs::read(book_file(&root, SEEN)).unwrap();
        change(&root, WREN, "the *old* lamp", "the new lamp");
        store.take_in(true).unwrap();
        drop(store);
        if cut {
            fs::write(book_file(&root, SEEN), seen).unwrap();
        }
        change(&root, WREN, "the new lamp", "both lamps");
        let mut store = Store::open(&root).unwrap();
        store.take_in(true).unwrap();
        assert_eq!(store.edited_copies().unwrap(), [], "power cut: {cut}");
        let copy = fs::read_to_string(root.join(HARBOUR)).unwrap();
        assert!(copy.contains("both lamps"), "power cut: {cut}");
    }
}

#[test]
fn a_copy_goes_when_its_text_goes() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    fs::remove_file(root.join("notes/ideas/Later.md")).unwrap();
    store.take_in(true).unwrap();
    assert!(!root.join("typst/notes").exists());
    assert!(root.join(HARBOUR).exists());
}

/// A copy that was changed stays when its note is deleted, and it's asked about
/// once the note is back. If another note gets the place, both stay.
#[test]
fn a_changed_copy_waits_for_its_deleted_note() {
    for other in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let (later, soon) = (
            root.join("notes/ideas/Later.md"),
            root.join("notes/Soon.md"),
        );
        let words = fs::read_to_string(&later).unwrap();
        fs::write(&soon, "Nine crates of oranges.").unwrap();
        let mut store = Store::create(&root).unwrap();
        let copy = "typst/notes/ideas/Later.typ";
        change(&root, copy, "no lights", "one light");
        fs::remove_file(&later).unwrap();
        if other {
            fs::rename(&soon, &later).unwrap();
        }
        store.take_in(true).unwrap();
        assert!(store.edited_copies().unwrap().is_empty());
        let kept = if other {
            let now = fs::read_to_string(root.join(copy)).unwrap();
            assert!(now.contains("oranges"), "{now}");
            "typst/notes/ideas/Later.changed-1.typ"
        } else {
            copy
        };
        let kept = fs::read_to_string(root.join(kept)).unwrap();
        assert!(kept.contains("one light"), "{kept}");
        if !other {
            fs::write(&later, words).unwrap();
            store.take_in(true).unwrap();
            assert_eq!(store.edited_copies().unwrap().len(), 1);
        }
    }
}

/// A pipe has no length, like a log that isn't there yet. Writing to it would
/// wait for somebody to read.
#[cfg(unix)]
#[test]
fn a_save_never_waits_for_a_pipe_in_the_place_of_its_changes() {
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let elsewhere = dir.path().join("elsewhere");
        fs::write(&elsewhere, "").unwrap();
        let mut store = Store::create(&root).unwrap();
        let log = root.join(DIR).join(CHANGES);
        for (step, words) in ["burned", "smoked"].into_iter().enumerate() {
            store.put_together().unwrap();
            assert!(!log.exists());
            if step == 0 {
                let made = std::process::Command::new("mkfifo").arg(&log).status();
                assert!(made.unwrap().success());
            } else {
                std::os::unix::fs::symlink(&elsewhere, &log).unwrap();
            }
            let now = ["went out", "burned"][step];
            change(&root, WREN, now, words);
            store.take_in(true).unwrap();
            store.save().unwrap();
        }
        assert_eq!(fs::read(&elsewhere).unwrap(), b"");
        drop(store);
        let store = Store::open(&root).unwrap();
        assert!(store.book.working().words().join(" ").contains("smoked"));
        tell.send(()).unwrap();
    });
    told.recv_timeout(std::time::Duration::from_secs(60))
        .expect("the save waits");
}

/// The order is the outline's, and not letter by letter.
#[test]
fn a_changed_copy_with_scene_ten_after_scene_nine_is_taken() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let chapter = root.join("manuscript/01-Part/01-Harbour");
    fs::write(chapter.join("9-Nine.md"), "The ninth bell.\n").unwrap();
    fs::write(chapter.join("10-Ten.md"), "The tenth bell.\n").unwrap();
    let mut store = Store::create(&root).unwrap();
    let copy = fs::read_to_string(root.join(HARBOUR)).unwrap();
    assert!(copy.find("ninth") < copy.find("tenth"), "{copy}");
    fs::write(root.join(HARBOUR), copy.replace("tenth", "last")).unwrap();
    let edited = store.edited_copies().unwrap();
    store.take_copy(&edited[0], guarded).unwrap();
    let ten = fs::read_to_string(chapter.join("10-Ten.md")).unwrap();
    assert_eq!(ten, "The last bell.\n");
}

/// Words above the first scene of a copy become a scene. The next ones take
/// another name, or the two would be one file.
#[test]
fn words_above_the_first_scene_come_in_every_time() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    let all = ["Fog came first.", "Then the gulls.", "Then a bell."];
    for words in all {
        let copy = fs::read_to_string(root.join(HARBOUR)).unwrap();
        let copy = copy.replacen("#scene(", &format!("{words}\n\n#scene("), 1);
        fs::write(root.join(HARBOUR), copy).unwrap();
        let edited = store.edited_copies().unwrap();
        store.take_copy(&edited[0], guarded).unwrap();
        store.take_in(true).unwrap();
    }
    let files: Vec<String> = own(&root)
        .into_values()
        .filter_map(|bytes| String::from_utf8(bytes).ok())
        .collect();
    for words in all {
        assert_eq!(
            files.iter().filter(|f| f.contains(words)).count(),
            1,
            "{words}"
        );
    }
}

#[test]
fn an_answer_is_saved_and_written_out() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    let mut far = Book::read(&store.book.bytes().unwrap()).unwrap();
    let mut w = far.working();
    w.folders[0].scenes[0].typst = "Theirs.".into();
    far.take_in(&w, true).unwrap();
    change(&root, WREN, "went out", "burned");
    store.take_in(false).unwrap();
    let Judged::Asks(t) = store.book.judge(&far.bytes().unwrap()).unwrap() else {
        panic!("not asked");
    };
    assert!(store.book.answer_with(&t, Pick::Theirs).unwrap());
    store.save().unwrap();
    store.write_out(guarded).unwrap();
    assert!(
        fs::read_to_string(root.join(WREN))
            .unwrap()
            .ends_with("---\n\nTheirs.")
    );
    let state = store.book.state();
    drop(store);
    assert_eq!(Store::open(&root).unwrap().book.state(), state);
}

/// Every form the copies use means something to Typst itself.
#[test]
fn typst_can_print_the_copies() {
    let Ok(typst) = std::env::var("WROS_TYPST") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let all = "# Head\n\n*a* **b** w*or*d -- and ---- ~ `x`\n\n> verse\n> more\n\n- one\n1. two\n\n\
               A note[^1] and [@key, p. 4], [@a; @b], [[Wren|her]], [a](https://example.org).\n\n\
               [^1]: Below.\n\n![Map](map.png)\n\n***\n\n%% mine %%\n\nEnd %% open\n";
    fs::write(root.join(WREN), all).unwrap();
    let _store = Store::create(&root).unwrap();
    let mut done = 0;
    for at in files(&root).keys() {
        if !at.starts_with("typst/") || at.ends_with("wros.typ") {
            continue;
        }
        let out = std::process::Command::new(&typst)
            .args(["compile", "--root"])
            .arg(root.join("typst"))
            .arg(root.join(at))
            .arg(dir.path().join("out.pdf"))
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "{at}: {said}");
        done += 1;
    }
    assert_eq!(done, 4);
}

#[test]
fn a_folder_that_went_away_deletes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    let words = store.book.working().words();
    assert!(!words.is_empty());
    let away = root.join("manuscript-away");
    fs::rename(root.join("manuscript"), &away).unwrap();
    assert!(store.take_in(true).is_err());
    assert_eq!(store.book.working().words(), words);
    fs::rename(&away, root.join("manuscript")).unwrap();
    store.take_in(true).unwrap();
    assert_eq!(store.book.working().words(), words);
}

#[test]
fn words_typed_while_a_change_is_written_out_win() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    let (at, _) = store.book.working().prose().into_iter().next().unwrap();
    fs::write(root.join(&at), "Another device's words.").unwrap();
    store.take_in(false).unwrap();
    // The folder goes back to something the book doesn't say, then changes
    // again as soon as the first file is written.
    fs::write(root.join(&at), "Old.").unwrap();
    let mut wrote = 0;
    let mut other = None;
    for (a, _) in store.book.working().prose() {
        if a != at && other.is_none() {
            fs::write(root.join(&a), "Old too.").unwrap();
            other = Some(a);
        }
    }
    let other = other.unwrap();
    let result = store.write_out(|path, text| {
        wrote += 1;
        for a in [&at, &other] {
            if path != root.join(a) {
                fs::write(root.join(a), "Typed just now.")?;
            }
        }
        Ok(fs::write(path, text.unwrap_or_default())?)
    });
    assert!(result.is_err());
    assert_eq!(wrote, 1);
    let left = [&at, &other].map(|a| fs::read_to_string(root.join(a)).unwrap());
    assert!(left.iter().any(|t| t == "Typed just now."), "{left:?}");
}

#[test]
fn a_book_file_that_was_deleted_is_made_again_beside_the_same_copies() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let words = Store::create(&root).unwrap().book.working().words();
    fs::remove_dir_all(root.join(".grimoire")).unwrap();
    assert!(had_one(&root) && !is_there(&root));
    let store = Store::create(&root).unwrap();
    assert_eq!(store.book.working().words(), words);
    let left = files(&root);
    let aside = left.keys().filter(|f| f.contains(".changed-"));
    assert_eq!(aside.count(), 0, "{:?}", left.keys());
    assert!(!had_one(&root));
}

/// Another device's changes: a word, a new scene, a scene that moved, a note that went.
fn from_far(store: &Store, dir: &Path) -> Vec<u8> {
    let mut far = Book::read(&store.book.bytes().unwrap()).unwrap();
    let there = dir.join("far");
    fs::create_dir_all(there.join(DIR)).unwrap();
    fs::write(book_file(&there, BOOK), to_file(&store.book).unwrap()).unwrap();
    Store::open(&there).unwrap().write_out(guarded).unwrap();
    change(&there, WREN, "went out", "lit her lantern");
    let new = "manuscript/01-Part/01-Harbour/09-Dawn.md";
    fs::write(there.join(new), "The sun came up.").unwrap();
    fs::remove_file(there.join("notes/ideas/Later.md")).unwrap();
    far.take_in(&Reader::default().read(&there).unwrap(), true)
        .unwrap();
    far.bytes().unwrap()
}

fn accept(store: &mut Store, far: &[u8]) {
    let Judged::Fits(t) = store.book.judge(far).unwrap() else {
        panic!("not a quiet change");
    };
    store.book.accept(t).unwrap();
}

#[test]
fn a_change_from_elsewhere_cut_off_while_it_is_written_is_never_taken_for_ours() {
    for saved_first in [false, true] {
        for cut in 0..4 {
            let dir = tempfile::tempdir().unwrap();
            let root = project(dir.path());
            let mut store = Store::create(&root).unwrap();
            let far = from_far(&store, dir.path());
            let (folder, book) = (own(&root), store.book.state());
            accept(&mut store, &far);
            let after = store.book.state();
            assert_ne!(after, book);
            if saved_first {
                store.save().unwrap();
            }
            let mut wrote = 0;
            let result = store.write_out(|path, text| {
                if wrote == cut {
                    bail!("the power went");
                }
                wrote += 1;
                guarded(path, text)
            });
            let all_written = result.is_ok();
            assert_eq!((all_written, wrote), (cut == 3, cut.min(3)));
            drop(store);

            let mut store = Store::open(&root).unwrap();
            let taken = store.take_in(true).unwrap();
            assert!(taken.texts.is_empty(), "{saved_first} {cut}: {taken:?}");
            if saved_first || all_written {
                assert_eq!(store.book.state(), after, "{saved_first} {cut}");
            } else {
                assert_eq!(store.book.state(), book, "{cut}");
                assert_eq!(own(&root), folder, "{cut}");
                // It's judged again as what it is: a change from the other device.
                accept(&mut store, &far);
                store.write_out(guarded).unwrap();
                assert_eq!(store.book.state(), after);
            }
            assert!(!book_file(&root, WRITING).exists());
            assert!(store.is_current().unwrap());
            assert_eq!(own(&root), own(&dir.path().join("far")));
        }
    }
}

#[test]
fn words_typed_after_a_change_was_cut_off_stay() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    let far = from_far(&store, dir.path());
    accept(&mut store, &far);
    let mut wrote = 0;
    let cut = store.write_out(|path, text| {
        wrote += 1;
        if wrote == 3 {
            bail!("the power went");
        }
        guarded(path, text)
    });
    assert!(cut.is_err());
    drop(store);
    // Before the book file is open again, the page with the new word gets another.
    change(&root, WREN, "lit her lantern", "lit her lantern twice");
    let mut store = Store::open(&root).unwrap();
    store.take_in(true).unwrap();
    let page = fs::read_to_string(root.join(WREN)).unwrap();
    assert!(page.contains("lit her lantern twice"), "{page}");
    assert!(
        !root
            .join("manuscript/01-Part/01-Harbour/09-Dawn.md")
            .exists()
    );
}

/// A project with a book file, the one before it, and a change after both.
fn with_all_three(dir: &Path) -> PathBuf {
    let root = project(dir);
    let mut store = Store::create(&root).unwrap();
    change(&root, WREN, "old", "older");
    store.take_in(false).unwrap();
    store.put_together().unwrap();
    change(&root, WREN, "older", "oldest");
    store.take_in(false).unwrap();
    root
}

/// The same file, if a later version of WrOS had written it.
fn newer(file: &[u8]) -> Vec<u8> {
    let rest = file.strip_prefix(b"WrOS book 1 ").unwrap();
    [b"WrOS book 2 ".as_slice(), rest].concat()
}

/// Opening it says to update, and every file stays as it was.
fn refused_and_left_alone(root: &Path, what: &str) {
    let before = files(root);
    let Err(e) = Store::open(root) else {
        panic!("{what}: it was opened");
    };
    let e = format!("{e:#}");
    assert!(e.contains("newer version of WrOS"), "{what}: {e}");
    assert!(files(root) == before, "{what}: a file changed");
}

#[test]
fn a_newer_book_is_refused_with_an_older_one_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = with_all_three(dir.path());
    let path = book_file(&root, BOOK);
    fs::write(&path, newer(&fs::read(&path).unwrap())).unwrap();
    refused_and_left_alone(&root, "the book");
}

#[test]
fn a_newer_book_before_is_refused_too() {
    let dir = tempfile::tempdir().unwrap();
    let root = with_all_three(dir.path());
    let (path, before) = (book_file(&root, BOOK), book_file(&root, BEFORE));
    fs::write(&before, newer(&fs::read(&before).unwrap())).unwrap();
    // The next whole book would be written over it.
    refused_and_left_alone(&root, "beside a good book");
    fs::write(&path, b"WrOS bo").unwrap();
    refused_and_left_alone(&root, "beside a damaged book");
    fs::remove_file(&path).unwrap();
    refused_and_left_alone(&root, "alone");
}

#[test]
fn a_newer_change_is_refused_and_not_cut_off() {
    let dir = tempfile::tempdir().unwrap();
    let root = with_all_three(dir.path());
    let path = book_file(&root, CHANGES);
    let ours = fs::read(&path).unwrap();
    fs::write(&path, [ours.clone(), newer(&ours)].concat()).unwrap();
    refused_and_left_alone(&root, "a change");
}

#[test]
fn a_newer_change_is_refused_beside_a_damaged_book_too() {
    for before in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let root = with_all_three(dir.path());
        let path = book_file(&root, CHANGES);
        let ours = fs::read(&path).unwrap();
        fs::write(&path, [ours.clone(), newer(&ours)].concat()).unwrap();
        fs::write(book_file(&root, BOOK), b"WrOS bo").unwrap();
        if !before {
            fs::remove_file(book_file(&root, BEFORE)).unwrap();
        }
        refused_and_left_alone(&root, &format!("one before it: {before}"));
    }
}

#[test]
fn no_book_is_made_over_a_newer_change() {
    let dir = tempfile::tempdir().unwrap();
    let root = with_all_three(dir.path());
    let path = book_file(&root, CHANGES);
    fs::write(&path, newer(&fs::read(&path).unwrap())).unwrap();
    for name in [BOOK, BEFORE] {
        fs::remove_file(book_file(&root, name)).unwrap();
    }
    assert!(had_one(&root));
    let before = files(&root);
    let made = Store::create(&root);
    assert!(made.is_err_and(|e| e.is::<Newer>()), "it was made");
    assert!(files(&root) == before, "a file changed");
}

#[test]
fn a_change_that_makes_the_book_a_newer_one_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    let about = store.book.doc.get_map("book");
    about.insert("format", crate::doc::FORMAT + 1).unwrap();
    store.book.doc.commit();
    store.save().unwrap();
    drop(store);
    refused_and_left_alone(&root, "the format in the book");
}

#[test]
fn a_file_that_cant_be_read_just_now_isnt_taken_for_a_damaged_one() {
    for name in [BOOK, CHANGES] {
        let dir = tempfile::tempdir().unwrap();
        let root = with_all_three(dir.path());
        let (path, away) = (book_file(&root, name), dir.path().join("away"));
        // No system reads a folder as a file.
        fs::rename(&path, &away).unwrap();
        fs::create_dir(&path).unwrap();
        let before = files(&root);
        assert!(Store::open(&root).is_err(), "{name}: it was opened");
        assert!(files(&root) == before, "{name}: a file changed");
        assert!(path.is_dir(), "{name}: it was put away");
        fs::remove_dir(&path).unwrap();
        fs::rename(&away, &path).unwrap();
        let store = Store::open(&root).unwrap();
        assert!(store.notice.is_none(), "{name}");
        let words = store.book.working().words();
        assert!(words.iter().any(|w| w == "*oldest*"), "{name}");
    }
}

/// A folder with only the book file in it gets the whole project.
fn restored(store: &Store, root: &Path) -> Store {
    fs::create_dir_all(root.join(DIR)).unwrap();
    fs::write(book_file(root, BOOK), to_file(&store.book).unwrap()).unwrap();
    let mut back = Store::open(root).unwrap();
    back.write_out(guarded).unwrap();
    back
}

#[test]
fn sources_come_back_from_the_book_file_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (root, other) = (project(dir.path()), dir.path().join("other"));
    // More than any other small file may be.
    let long = "word ".repeat(400_000);
    let one = serde_json::json!([{ "id": "lamp", "type": "book", "abstract": long }]);
    let sources = one.to_string();
    fs::write(root.join("sources.json"), &sources).unwrap();
    let store = Store::create(&root).unwrap();
    restored(&store, &other);
    let back = fs::read_to_string(other.join("sources.json"));
    assert!(back.is_ok_and(|b| b == sources), "the sources are gone");
}

const EMPTY: &str = "manuscript/01-Part/04-Empty";

#[test]
fn a_chapter_without_scenes_comes_back_and_stays() {
    let dir = tempfile::tempdir().unwrap();
    let (root, other) = (project(dir.path()), dir.path().join("other"));
    fs::create_dir(root.join(EMPTY)).unwrap();
    let store = Store::create(&root).unwrap();
    let mut back = restored(&store, &other);
    assert!(other.join(EMPTY).is_dir(), "the chapter is gone");
    assert!(back.take_in(true).unwrap().texts.is_empty());
    assert_eq!(back.book.state(), store.book.state());
}

#[test]
fn a_project_without_a_scene_comes_back() {
    let dir = tempfile::tempdir().unwrap();
    let (root, other) = (dir.path().join("New"), dir.path().join("other"));
    fs::create_dir_all(root.join("manuscript")).unwrap();
    fs::write(root.join("project.toml"), "title = \"New\"\n").unwrap();
    let store = Store::create(&root).unwrap();
    let mut back = restored(&store, &other);
    assert!(other.join("manuscript").is_dir());
    assert_eq!(own(&other), own(&root));
    assert!(back.take_in(true).unwrap().texts.is_empty());
}

/// Wherever the writing stops, no folder is left that would be a chapter.
#[test]
fn chapters_renamed_and_made_elsewhere_leave_no_others_behind() {
    let was = "manuscript/01-Part/02-Storm";
    let now = "manuscript/01-Part/03-Storm";
    for saved_first in [false, true] {
        for cut in 0..3 {
            let what = format!("saved first: {saved_first}, cut at {cut}");
            let dir = tempfile::tempdir().unwrap();
            let root = project(dir.path());
            let mut store = Store::create(&root).unwrap();
            let book = store.book.state();
            let mut far = Book::read(&store.book.bytes().unwrap()).unwrap();
            let mut w = far.working();
            assert_eq!(w.folders[1].place, was);
            w.folders[1].place = now.into();
            w.folders.push(crate::working::Folder {
                place: EMPTY.into(),
                scenes: Vec::new(),
            });
            far.take_in(&w, true).unwrap();
            accept(&mut store, &far.bytes().unwrap());
            let after = store.book.state();
            if saved_first {
                store.save().unwrap();
            }
            let mut wrote = 0;
            let result = store.write_out(|path, text| {
                if wrote == cut {
                    bail!("the power went");
                }
                wrote += 1;
                guarded(path, text)
            });
            assert_eq!(result.is_ok(), cut == 2, "{what}");
            drop(store);

            let mut store = Store::open(&root).unwrap();
            let taken = store.take_in(true).unwrap();
            assert!(taken.texts.is_empty(), "{what}: {taken:?}");
            let new = saved_first || cut == 2;
            let want = if new { &after } else { &book };
            assert_eq!(store.book.state(), *want, "{what}");
            let there = [was, now, EMPTY].map(|at| root.join(at).is_dir());
            assert_eq!(there, [!new, new, new], "{what}");
        }
    }
}

#[test]
fn a_book_that_forgot_is_never_added_to_the_old_one() {
    let dir = tempfile::tempdir().unwrap();
    let root = with_all_three(dir.path());
    let old = fs::read(book_file(&root, CHANGES)).unwrap();
    let mut store = Store::open(&root).unwrap();
    store.book = store.book.without_past().unwrap();
    let (version, state) = (store.book.version(), store.book.state());
    store.save().unwrap();
    drop(store);
    let store = Store::open(&root).unwrap();
    assert_eq!(store.book.version(), version, "the old book is in it");
    assert_eq!(store.book.state(), state);
    drop(store);
    // The power went before the old one's changes were cleared away.
    fs::write(book_file(&root, CHANGES), old).unwrap();
    let store = Store::open(&root).unwrap();
    assert_eq!(store.book.version(), version);
    assert_eq!(store.book.state(), state);
}

#[test]
fn a_newer_book_from_elsewhere_is_never_added_to_the_old_one() {
    let dir = tempfile::tempdir().unwrap();
    let root = with_all_three(dir.path());
    let mut store = Store::open(&root).unwrap();
    let mut far = store.book.without_past().unwrap();
    let mut w = far.working();
    w.folders[0].scenes[0].typst = w.folders[0].scenes[0].typst.replace("lamp", "lantern");
    far.take_in(&w, true).unwrap();
    accept(&mut store, &far.bytes().unwrap());
    let (version, state) = (store.book.version(), store.book.state());
    store.write_out(guarded).unwrap();
    let page = fs::read_to_string(root.join(WREN)).unwrap();
    assert!(page.contains("lantern"), "{page}");
    drop(store);
    let store = Store::open(&root).unwrap();
    assert_eq!(store.book.version(), version, "the old book is in it");
    assert_eq!(store.book.state(), state);
}

#[test]
fn a_trimmed_book_is_saved_without_what_was_trimmed() {
    let dir = tempfile::tempdir().unwrap();
    let root = with_all_three(dir.path());
    let mut store = Store::open(&root).unwrap();
    store.book = store.book.trimmed(&store.book.version()).unwrap();
    let state = store.book.state();
    store.save().unwrap();
    drop(store);
    let mut store = Store::open(&root).unwrap();
    let begins = store.book.doc.shallow_since_vv();
    assert!(!begins.is_empty(), "all of its past is still there");
    assert_eq!(store.book.state(), state);
    // And it goes on from there.
    change(&root, WREN, "oldest", "last");
    store.take_in(false).unwrap();
    let state = store.book.state();
    drop(store);
    assert_eq!(Store::open(&root).unwrap().book.state(), state);
}

#[test]
fn with_no_good_book_file_left_a_new_one_is_made_from_the_folder() {
    for before in [Some(b"nothing".as_slice()), None] {
        let dir = tempfile::tempdir().unwrap();
        let root = with_all_three(dir.path());
        let words = Store::open(&root).unwrap().book.working().words();
        fs::write(book_file(&root, BOOK), b"WrOS bo").unwrap();
        match before {
            Some(bytes) => fs::write(book_file(&root, BEFORE), bytes).unwrap(),
            None => fs::remove_file(book_file(&root, BEFORE)).unwrap(),
        }
        let changes = fs::read(book_file(&root, CHANGES)).unwrap();
        let store = Store::open(&root).unwrap();
        let notice = store.notice.clone().unwrap_or_default();
        assert!(notice.contains("made again"), "{notice}");
        assert_eq!(store.book.working().words(), words);
        drop(store);
        // Somebody may still get words out of the damaged ones.
        let left: Vec<_> = files(&root).into_values().collect();
        for bytes in [
            Some(b"WrOS bo".as_slice()),
            before,
            Some(changes.as_slice()),
        ] {
            assert!(bytes.is_none_or(|b| left.iter().any(|l| l == b)));
        }
        let store = Store::open(&root).unwrap();
        assert!(store.notice.is_none());
        assert_eq!(store.book.working().words(), words);
    }
}

/// The first damaged one may know the most of the past.
#[test]
fn damaged_files_never_replace_each_other() {
    let dir = tempfile::tempdir().unwrap();
    let root = with_all_three(dir.path());
    for n in 1..4 {
        for name in [BOOK, BEFORE, CHANGES] {
            fs::write(book_file(&root, name), format!("{name}, time {n}")).unwrap();
        }
        drop(Store::open(&root).unwrap());
    }
    let left: Vec<_> = files(&root).into_values().collect();
    for n in 1..4 {
        for name in [BOOK, BEFORE, CHANGES] {
            let bytes = format!("{name}, time {n}").into_bytes();
            assert!(left.contains(&bytes), "{name}, time {n}");
        }
    }
    let mut store = Store::open(&root).unwrap();
    store.forget(false).unwrap();
    let left = files(&root).into_keys().collect::<Vec<_>>();
    assert!(!left.iter().any(|at| at.contains("damaged")), "{left:?}");
}

/// The ID of the first text of a kind.
fn one_of(store: &Store, kind: Kind) -> String {
    let texts = store.book.state().texts;
    let one = texts.iter().find(|(_, t)| t.kind == kind && !t.gone);
    one.unwrap().0.clone()
}

/// The change is refused, and no file anywhere is made, changed or removed.
fn never_written(what: &str, change: impl FnOnce(&Store, &Path)) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::create(&project(dir.path())).unwrap();
    change(&store, dir.path());
    let before = files(dir.path());
    let result = store.write_out(guarded);
    assert!(files(dir.path()) == before, "{what}: a file changed");
    assert!(result.is_err(), "{what}: it was taken");
}

#[test]
fn a_book_from_elsewhere_writes_only_where_its_words_belong() {
    for at in [
        "../away.md",
        "notes/../../away.md",
        "/away.md",
        "notes//away.md",
        "notes/./away.md",
        "notes/.git/away.md",
        "notes/away.sh",
        "away.md",
        ".git/away.md",
        "exports/away.md",
    ] {
        never_written(at, |store, _| {
            let page = one_of(store, Kind::Page);
            store.book.place(&page, Kind::Page, at, false).unwrap();
        });
    }
    never_written("an absolute place", |store, dir| {
        let page = one_of(store, Kind::Page);
        let at = dir.join("away.md");
        let at = at.to_str().unwrap();
        store.book.place(&page, Kind::Page, at, false).unwrap();
    });
    for at in ["../away", "manuscript/../../away", "notes", ".git"] {
        never_written(at, |store, _| {
            let one = one_of(store, Kind::Chapter);
            store.book.place(&one, Kind::Chapter, at, false).unwrap();
        });
    }
    never_written("the file of a scene", |store, _| {
        let state = store.book.state();
        // A page has details too, but its place is another entry.
        let mut scenes = state.scenes.iter();
        let (id, scene) = scenes
            .find(|(id, _)| !state.texts.contains_key(*id))
            .unwrap();
        let mut scene = scene.clone();
        scene.file = "../../../../away.md".into();
        store.book.describe(id, &scene).unwrap();
    });
    for name in [
        "../away",
        ".git/config",
        ".grimoire/sync.json",
        ".grimoire/book/book.wros",
        ".grimoire/writingdeck/../sync.json",
        ".grimoire/writingdeck",
        "project.toml/away",
    ] {
        never_written(name, |store, _| {
            store.book.file(name, Some("away")).unwrap();
        });
    }
}

#[cfg(unix)]
#[test]
fn a_change_from_elsewhere_never_goes_through_a_link() {
    never_written("through a link", |store, dir| {
        let ideas = store.root().join("notes/ideas");
        let elsewhere = dir.join("elsewhere");
        fs::remove_dir_all(&ideas).unwrap();
        fs::create_dir(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &ideas).unwrap();
    });
}

/// A drive that has a bad moment isn't a project without a book file.
#[cfg(unix)]
#[test]
fn a_book_file_nobody_can_look_at_just_now_is_still_there() {
    let dir = tempfile::tempdir().unwrap();
    let root = with_all_three(dir.path());
    let (at, away) = (root.join(DIR), dir.path().join("away"));
    fs::rename(&at, &away).unwrap();
    std::os::unix::fs::symlink(&at, &at).unwrap();
    assert!(is_there(&root) && !had_one(&root));
    assert!(Store::create(&root).is_err() && Store::open(&root).is_err());
    fs::remove_file(&at).unwrap();
    fs::rename(&away, &at).unwrap();
    assert!(Store::open(&root).unwrap().notice.is_none());
}

/// A project is its folder, not the folder's name: another one may come to
/// stand where it was.
#[cfg(target_os = "linux")]
#[test]
fn another_project_in_its_place_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    let before = store.book.state();
    let moved = dir.path().join("moved");
    fs::rename(&root, &moved).unwrap();
    assert_eq!(project(dir.path()), root);
    change(&root, WREN, "lit the", "broke the");
    drop(Store::create(&root).unwrap());
    let (first, second) = (files(&moved), files(&root));
    assert!(store.take_in(true).is_err());
    assert!(store.write_out(|_, _| panic!("written")).is_err());
    assert!(store.is_current().is_err());
    assert!(store.book.state() == before);
    assert!(files(&moved) == first && files(&root) == second);
    // Its own folder is back, and everything goes on.
    fs::rename(&root, dir.path().join("other")).unwrap();
    fs::rename(&moved, &root).unwrap();
    change(&root, WREN, "went out", "never went out");
    assert_eq!(store.take_in(true).unwrap().texts.len(), 1);
}

/// A copy of the project comes to stand there between two files. It says the
/// same, so only the folder tells that it's another one.
#[cfg(target_os = "linux")]
#[test]
fn a_project_that_comes_between_two_files_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    let mut far = Book::read(from_file(&to_file(&store.book).unwrap()).unwrap()).unwrap();
    let mut w = far.working();
    for scene in &mut w.folders[0].scenes {
        scene.typst.push_str("\n\nA gull called.\n");
    }
    far.take_in(&w, true).unwrap();
    let Judged::Fits(t) = store.book.judge(&far.bytes().unwrap()).unwrap() else {
        panic!("asked");
    };
    store.book.accept(t).unwrap();
    store.save().unwrap();
    let (moved, spare) = (dir.path().join("moved"), dir.path().join("spare"));
    fs::create_dir(&spare).unwrap();
    let spare = project(&spare);
    let before = files(&spare);
    let mut written = 0;
    let done = store.write_out(|path, text| {
        guarded(path, text)?;
        written += 1;
        if written == 1 {
            fs::rename(&root, &moved)?;
            fs::rename(&spare, &root)?;
        }
        Ok(())
    });
    assert!(done.is_err());
    assert_eq!(written, 1);
    assert!(files(&root) == before);
    // Back in its place, the rest is written.
    drop(store);
    fs::rename(&root, &spare).unwrap();
    fs::rename(&moved, &root).unwrap();
    let mut store = Store::open(&root).unwrap();
    store.write_out(guarded).unwrap();
    for at in [WREN, "manuscript/01-Part/01-Harbour/02-Tide.md"] {
        let now = fs::read_to_string(root.join(at)).unwrap();
        assert!(now.contains("A gull called."), "{at}: {now}");
    }
}

#[cfg(unix)]
#[test]
fn a_file_that_cant_be_read_is_never_written_over() {
    use std::os::unix::fs::PermissionsExt as _;
    let shut = |path: &Path, mode: u32| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        fs::read(path).is_err()
    };
    let dir = tempfile::tempdir().unwrap();
    let root = with_all_three(dir.path());
    let mut store = Store::open(&root).unwrap();
    let (path, copy) = (book_file(&root, BOOK), root.join(HARBOUR));
    let was = fs::read(&path).unwrap();
    if !shut(&path, 0o000) {
        return; // Root reads everything.
    }
    assert!(store.put_together().is_err(), "it was written over");
    assert!(!shut(&path, 0o644));
    assert_eq!(fs::read(&path).unwrap(), was);
    // A plain copy somebody may have worked in.
    fs::write(&copy, "My own words.").unwrap();
    assert!(shut(&copy, 0o000));
    change(&root, WREN, "went out", "burned");
    let _ = store.take_in(false);
    assert!(!shut(&copy, 0o644));
    assert_eq!(fs::read_to_string(&copy).unwrap(), "My own words.");
}

#[test]
fn r2_words_on_the_import_line_survive() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    change(&root, HARBOUR, "#show: wros", "#show: wros; A new dawn.");
    let edit = store.edited_copies().unwrap().remove(0);
    store.take_copy(&edit, guarded).unwrap();
    assert!(
        store
            .book
            .working()
            .words()
            .join(" ")
            .contains("A new dawn.")
    );
}

#[test]
fn r2_rebuilding_keeps_prose_on_a_marker_line() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    drop(Store::create(&root).unwrap());
    let line = first_scene(&root);
    let line = line.lines().next().unwrap();
    change(&root, HARBOUR, line, &format!("{line} Another dawn."));
    fs::remove_dir_all(root.join(".grimoire")).unwrap();
    drop(Store::create(&root).unwrap());
    assert!(
        files(&root).iter().any(|(p, v)| p.starts_with("typst/")
            && String::from_utf8_lossy(v).contains("Another dawn."))
    );
}

#[cfg(unix)]
#[test]
fn r2_copies_stay_in_the_project() {
    for folder in ["typst", "typst/manuscript"] {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let away = tempfile::tempdir().unwrap();
        let path = root.join(folder);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(away.path(), path).unwrap();
        let made = Store::create(&root).and_then(|mut store| store.save());
        assert!(files(away.path()).is_empty());
        assert!(made.is_err(), "{folder}");
    }
}

#[test]
fn r2_a_late_edit_does_not_count_as_saved() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    let far = from_far(&store, dir.path());
    accept(&mut store, &far);
    store
        .write_out(|p, t| {
            guarded(p, t)?;
            if p == root.join(WREN) {
                fs::write(p, "The tide turned.")?;
            }
            Ok(())
        })
        .unwrap();
    assert!(!store.is_current().unwrap());
}

#[test]
fn r2_reordered_scenes_are_never_silently_reverted() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    let copy = fs::read_to_string(root.join(HARBOUR)).unwrap();
    let parts: Vec<_> = copy.split("#scene(").collect();
    let swapped = format!("{}#scene({}\n\n#scene({}", parts[0], parts[2], parts[1]);
    fs::write(root.join(HARBOUR), &swapped).unwrap();
    let edit = store.edited_copies().unwrap().remove(0);
    if store.take_copy(&edit, guarded).is_err() {
        assert_eq!(store.edited_copies().unwrap(), [edit]);
        return;
    }
    store.take_in(true).unwrap();
    let after = fs::read_to_string(root.join(HARBOUR)).unwrap();
    assert!(after.find("The tide").unwrap() < after.find("Wren lit").unwrap());
}

#[test]
fn r3_an_edit_after_accepting_a_merge_stays() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    let far = from_far(&store, dir.path());
    accept(&mut store, &far);
    fs::write(root.join(WREN), "Later").unwrap();
    assert!(store.write_out(guarded).is_err());
    assert!(!book_file(&root, WRITING).exists());
    assert_eq!(fs::read_to_string(root.join(WREN)).unwrap(), "Later");
}

#[test]
fn r4_leaving_a_copy_cannot_write_through_a_missing_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    change(&root, HARBOUR, "lamp", "light");
    let edited = store.edited_copies().unwrap().remove(0);
    let page = one_of(&store, Kind::Page);
    let at = "notes/new/../../../../outside.md";
    store.book.place(&page, Kind::Page, at, false).unwrap();
    store.save().unwrap();
    drop(store);
    let mut store = Store::open(&root).unwrap();
    let result = store.leave_copy(&edited);
    assert!(!dir.path().join("outside.typ").exists());
    assert!(result.is_err());
}

#[test]
fn r4_prose_intake_cannot_authorize_overwriting_settings() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    let far = from_far(&store, dir.path());
    let path = root.join("project.toml");
    let new = "title = 'Morning'\n";
    fs::write(&path, new).unwrap();
    store.take_in(false).unwrap();
    accept(&mut store, &far);
    let _ = store.save().and_then(|()| store.write_out(guarded));
    assert_eq!(fs::read_to_string(path).unwrap(), new);
}

#[cfg(target_os = "linux")]
#[test]
fn r5_parking_a_copy_leaves_an_occupied_name_alone() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    change(&root, HARBOUR, "Nobody came.", "Everybody came.");
    let edit = store.edited_copies().unwrap().remove(0);
    let occupied = root.join("typst/manuscript/01-Part/01-Harbour.changed-1.typ");
    let next = occupied.with_file_name("01-Harbour.changed-2.typ");
    std::os::unix::fs::symlink("not here", &occupied).unwrap();

    store.leave_copy(&edit).unwrap();

    assert_eq!(fs::read_link(occupied).unwrap(), Path::new("not here"));
    assert_eq!(fs::read_to_string(next).unwrap(), edit.typst);
}

#[test]
fn r5_edited_copies_follow_their_text_across_a_rename_and_reopen() {
    for (before, after, old_copy, old_word) in [
        (
            "notes/ideas/Later.md",
            "notes/ideas/Soon.md",
            "typst/notes/ideas/Later.typ",
            "ship",
        ),
        (
            "manuscript/01-Part/01-Harbour",
            "manuscript/01-Part/01-Cove",
            HARBOUR,
            "Nobody",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let mut store = Store::create(&root).unwrap();
        let prior = fs::read_to_string(root.join(old_copy)).unwrap();
        let edited_words = prior.replace(old_word, "Something new");
        assert_ne!(edited_words, prior);
        fs::write(root.join(old_copy), &edited_words).unwrap();
        let original = store.edited_copies().unwrap().remove(0);

        fs::rename(root.join(before), root.join(after)).unwrap();
        store.take_in(true).unwrap();
        if before.starts_with("notes/") {
            fs::write(root.join(before), "A different note.\n").unwrap();
            store.take_in(true).unwrap();
        }
        drop(store);
        let mut store = Store::open(&root).unwrap();
        assert_eq!(
            store.edited_copies().unwrap(),
            std::slice::from_ref(&original)
        );

        store.take_copy(&original, guarded).unwrap();
        assert!(store.edited_copies().unwrap().is_empty());
        assert!(own(&root).iter().any(|(at, text)| {
            at.starts_with(after) && String::from_utf8_lossy(text).contains("Something new")
        }));
        if before.starts_with("notes/") {
            assert_eq!(
                fs::read_to_string(root.join(before)).unwrap(),
                "A different note.\n"
            );
            assert!(
                fs::read_to_string(root.join(old_copy))
                    .unwrap()
                    .contains("A different note.")
            );
        }
    }
}

#[test]
fn r5_inserting_a_scene_cannot_change_its_position_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    let typst = fs::read_to_string(root.join(HARBOUR)).unwrap();
    let second = typst.match_indices("#scene(").nth(1).unwrap().0;
    let edited = format!(
        "{}#scene(\"NewScene01\")\n\nAnother light.\n\n{}",
        &typst[..second],
        &typst[second..]
    );
    fs::write(root.join(HARBOUR), edited).unwrap();
    let edit = store.edited_copies().unwrap().remove(0);
    let before = store.book.state();
    if store.take_copy(&edit, guarded).is_err() {
        assert_eq!(store.book.state(), before);
        assert_eq!(store.edited_copies().unwrap(), [edit]);
    } else {
        let disk = Reader::default().read(&root).unwrap();
        let scene = &disk
            .folders
            .iter()
            .find(|f| f.place.ends_with("01-Harbour"))
            .unwrap()
            .scenes[1];
        assert!(scene.raw().contains("Another light."));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn r5_open_and_create_do_not_put_a_lock_behind_a_link() {
    for folder in [".grimoire", DIR] {
        for entry in [Store::create, Store::open] {
            let dir = tempfile::tempdir().unwrap();
            let root = project(dir.path());
            let away = tempfile::tempdir().unwrap();
            let linked = root.join(folder);
            if linked.is_dir() {
                fs::rename(&linked, dir.path().join("kept")).unwrap();
            }
            std::os::unix::fs::symlink(away.path(), &linked).unwrap();
            assert!(entry(&root).is_err());
            assert_eq!(fs::read_dir(away.path()).unwrap().count(), 0, "{folder}");
        }
    }
}

thread_local! {
    pub(super) static BEFORE_SETTLE: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(target_os = "linux")]
#[test]
fn r5_recovery_refuses_a_parent_swapped_for_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    drop(Store::create(&root).unwrap());
    let file = root.join(WREN);
    let chapter = file.parent().unwrap().to_path_buf();
    let original = fs::read(&file).unwrap();
    let outside = tempfile::tempdir().unwrap();
    let alternate = outside.path().join(file.file_name().unwrap());
    let stopped = b"Stopped before the next save.";
    fs::write(&alternate, stopped).unwrap();
    let writing = book_file(&root, WRITING);
    let note = Writing::from([(
        WREN.into(),
        [Some(mark_of(&original)), Some(mark_of(stopped))],
    )]);
    fs::write(&writing, serde_json::to_vec(&note).unwrap()).unwrap();

    let parked = dir.path().join("original");
    let target = outside.path().to_path_buf();
    BEFORE_SETTLE.with(|change| {
        change.set(Some(Box::new(move || {
            fs::rename(&chapter, parked).unwrap();
            std::os::unix::fs::symlink(target, chapter).unwrap();
        })))
    });

    assert!(Store::open(&root).is_err());
    assert!(writing.is_file());
    assert_eq!(fs::read(alternate).unwrap(), stopped);
}

#[test]
fn r7_chapter_changes_stop_merge_save_and_publication() {
    for remove in [false, true] {
        for save in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = project(dir.path());
            let empty = root.join("manuscript/01-Part/03-Dawn");
            if remove {
                fs::create_dir(&empty).unwrap();
            }
            let mut store = Store::create(&root).unwrap();
            let far = from_far(&store, dir.path());
            accept(&mut store, &far);
            if remove {
                fs::remove_dir(&empty).unwrap();
            } else {
                fs::create_dir(&empty).unwrap();
            }
            let result = if save {
                store.save()
            } else {
                store.write_out(guarded).map(drop)
            };
            assert!(result.is_err());
            assert_eq!(empty.exists(), !remove);
            assert!(!book_file(&root, WRITING).exists());
        }
    }
}

/// Some programs leave no line break at the end of a file.
#[test]
fn a_copy_with_only_its_first_line_is_empty() {
    for end in ["", ";", "\n", "; "] {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let mut store = Store::create(&root).unwrap();
        let at = "typst/notes/ideas/Later.typ";
        let copy = format!("{}{end}", head_of(at).trim_end());
        fs::write(root.join(at), copy).unwrap();
        let edit = store.edited_copies().unwrap().remove(0);
        store.take_copy(&edit, guarded).unwrap();
        let pages = store.book.working().pages;
        assert_eq!(pages["notes/ideas/Later.md"].typst.trim(), "", "{end:?}");
    }
}

#[test]
fn r7_editing_a_copy_keeps_leading_breaks_after_the_header() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut store = Store::create(&root).unwrap();
    let at = "typst/notes/ideas/Later.typ";
    let copy = format!("{}\n\n\n\nAlpha", head_of(at));
    fs::write(root.join(at), copy).unwrap();
    let edit = store.edited_copies().unwrap().remove(0);
    store.take_copy(&edit, guarded).unwrap();
    let pages = store.book.working().pages;
    assert_eq!(pages["notes/ideas/Later.md"].typst, "\n\nAlpha");
}
