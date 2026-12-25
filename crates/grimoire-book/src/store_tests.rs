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
        assert_eq!(
            fs::read(book_file(&root, "book.damaged.wros")).unwrap(),
            bad
        );
    }
    fs::write(&path, b"").unwrap();
    fs::remove_file(book_file(&root, BEFORE)).unwrap();
    assert!(Store::open(&root).is_err());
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
