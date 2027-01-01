#![cfg(test)]

//! Book files written by the pinned `loro` must keep opening.
//!
//! `tests/fixtures/old-books/` holds an invented project as one laptop left it, and what
//! went to Google Drive from it and from a second one (see its README). These tests open a
//! copy, check all of it, merge it, write in it, close it and open it again. A save that was
//! cut off must cost nothing.
//!
//! To make the fixtures again with the code checked out:
//!
//! ```sh
//! WROS_WRITE_OLD_BOOKS=1 cargo test -p grimoire-book --locked --test old_books -- \
//!     --ignored write_old_book_fixtures
//! ```
//!
//! To see whether going back works, write with the new code and read with the old one. Every
//! test here reads the folder in `WROS_OLD_BOOKS` instead of the fixtures, if it's set:
//!
//! ```sh
//! # With the new code: go on with the fixtures as an updated laptop does.
//! WROS_CARRY_ON=/tmp/updated cargo test -p grimoire-book --locked --test old_books -- \
//!     --ignored carry_on_with_old_books
//! # With the code of the version to go back to:
//! WROS_OLD_BOOKS=/tmp/updated cargo test -p grimoire-book --locked --test old_books
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use grimoire_book::store::{BOOK, DIR, Store, from_file, to_file};
use grimoire_book::working::Reader;
use grimoire_book::{Book, Judged, Pick, State, Text, Trial};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The project's folder. Git leaves `.grimoire/` out, so it's called `grimoire/` in here.
const LAPTOP: &str = "laptop";
/// Book files as they go to Google Drive.
const DRIVE: &str = "drive";
/// The other laptop's, with changes that fit without a question.
const FITS: &str = "other-fits.wros";
/// The other laptop's a little later: both have changed one paragraph.
const ASKS: &str = "other-asks.wros";
/// This laptop's, with a shortened history.
const SHORT: &str = "shortened.wros";
/// This laptop's, after its history was forgotten.
const FORGOT: &str = "forgotten.wros";
const SUMS: &str = "SHA256SUMS";
const EXPECTED: &str = "expected.json";
const CHANGES: &str = "changes.wros";

const WREN: &str = "manuscript/01-Part/01-Harbour/01-Wren.md";
const TIDE: &str = "manuscript/01-Part/01-Harbour/02-Tide.md";
const LETTER: &str = "manuscript/01-Part/01-Harbour/03-Letter.md";
const NIGHT: &str = "manuscript/01-Part/02-Storm/01-Night.md";
const BOAT: &str = "manuscript/01-Part/02-Storm/02-Boat.md";
const ROAD: &str = "manuscript/02-Part/01-Road/01-Salt.md";
const KEEPER: &str = "characters/Wren.md";
const LATER: &str = "notes/ideas/Later.md";
const SETTINGS: &str = "project.toml";
/// A paragraph that is carried from one chapter to another.
const CARRIED: &str = "Nobody on the quay would say whose boat it had been.";

/// What the fixture says, as the code that made it read it.
#[derive(Debug, Serialize, Deserialize)]
struct Expected {
    made_with: BTreeMap<String, String>,
    project: String,
    /// How much of its past the book knows, from each time it was opened.
    past: BTreeMap<String, i64>,
    saved: State,
    /// Before the last save, and the words of that one.
    before_last: State,
    last_words: String,
    /// Each file on Drive.
    drive: BTreeMap<String, State>,
    /// The two laptops' last common version, and what it is with [`FITS`] taken in.
    fits_base: State,
    fits: State,
    /// What [`ASKS`] asks about, and what the answers make of it.
    asks: BTreeSet<String>,
    mine: State,
    theirs: State,
    both_words: Vec<String>,
}

fn fixtures() -> PathBuf {
    std::env::var_os("WROS_OLD_BOOKS").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/old-books"),
        PathBuf::from,
    )
}

/// Which box a text is in isn't written down: only an answer changes it.
fn plain(mut state: State) -> State {
    for text in state.texts.values_mut() {
        text.held.clear();
    }
    state
}

fn past(book: &Book) -> BTreeMap<String, i64> {
    let version = book.version();
    let all = version.iter();
    all.map(|(peer, n)| (peer.to_string(), i64::from(*n)))
        .collect()
}

fn put(root: &Path, at: &str, text: &str) {
    let path = root.join(at);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn change(root: &Path, at: &str, from: &str, to: &str) {
    let was = fs::read_to_string(root.join(at)).unwrap();
    assert!(was.contains(from), "{from:?} in {at}: {was}");
    fs::write(root.join(at), was.replacen(from, to, 1)).unwrap();
}

fn write(path: &Path, text: Option<&str>) -> anyhow::Result<()> {
    match text {
        Some(text) => {
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, text)?;
        }
        None => fs::remove_file(path)?,
    }
    Ok(())
}

/// A laptop that has nothing but a file from Drive.
fn laptop_from(root: &Path, file: &[u8]) -> Store {
    fs::create_dir_all(root.join(DIR)).unwrap();
    fs::write(root.join(DIR).join(BOOK), file).unwrap();
    let mut store = Store::open(root).unwrap();
    store.write_out(write).unwrap();
    store
}

fn fits(book: &Book, file: &[u8]) -> Trial {
    match book.judge(from_file(file).unwrap()).unwrap() {
        Judged::Fits(trial) => trial,
        Judged::Asks(trial) => panic!("asks about {:?}", trial.ask),
        Judged::Old => panic!("nothing new in it"),
    }
}

fn asks(book: &Book, file: &[u8]) -> Trial {
    match book.judge(from_file(file).unwrap()).unwrap() {
        Judged::Asks(trial) => trial,
        Judged::Fits(_) => panic!("it doesn't ask"),
        Judged::Old => panic!("nothing new in it"),
    }
}

/// Take in what the other laptop uploads. `pick`: it asks, and this is the answer.
fn send(from: &Store, to: &mut Store, pick: Option<Pick>) {
    let file = to_file(&from.book).unwrap();
    match pick {
        None => {
            let trial = fits(&to.book, &file);
            to.book.accept(trial).unwrap();
        }
        Some(pick) => {
            let trial = asks(&to.book, &file);
            assert!(to.book.answer_with(&trial, pick).unwrap());
        }
    }
    to.save().unwrap();
    to.write_out(write).unwrap();
}

/// The invented project, and the first days with it on two laptops.
fn first_days(dir: &Path) -> (Store, Store) {
    let one = dir.join("one/The Salt Road");
    put(
        &one,
        WREN,
        "---\ntitle: Wren\nstatus: draft\n---\n\nWren lit the *old* lamp above the harbour steps.\n\n\
         It went out **twice**, and she said \u{201c}enough\u{201d} to nobody.\n",
    );
    put(
        &one,
        TIDE,
        &format!("The tide was early.\n%% check the date %%\n\n***\n\n{CARRIED}\n"),
    );
    put(
        &one,
        NIGHT,
        "Rain on the roof.\r\n\r\nShe counted to nine, and then once more.\r\n",
    );
    put(
        &one,
        BOAT,
        "The boat came in with no lights on, and this scene is one too many.\n",
    );
    put(
        &one,
        ROAD,
        "The road was white. \u{1f30a} Caf\u{e9} \u{201c}Zur M\u{f6}we\u{201d} was shut.\n\n\
         \u{76d0}\u{8def}\u{5f88}\u{957f}\u{3002}\u{5979}\u{8d70}\u{4e86}\u{4e00}\u{591c}\u{3002}\n",
    );
    put(&one, KEEPER, "---\nage: 34\n---\n\nKeeper of the lamp.\n");
    put(&one, LATER, "A ship with no lights.");
    put(
        &one,
        SETTINGS,
        "title = \"The Salt Road\"\n\nauthor = \"Ada Fenwick\"\n",
    );
    put(&one, ".grimoire/days.txt", "2026-12-24 20 20\n");

    let mut a = Store::create(&one).unwrap();
    let file = to_file(&a.book).unwrap();
    let mut b = laptop_from(&dir.join("two/The Salt Road"), &file);

    // Typed in, a new scene, a scene deleted, a note deleted, a paragraph carried to
    // another chapter, and a chapter with another name. Each is a save.
    change(&one, WREN, "It went out", "It went out in the wind");
    a.take_in(true).unwrap();
    put(
        &one,
        LETTER,
        "The letter was three lines long.\n\n- salt\n- rope\n- a new wick\n",
    );
    a.take_in(true).unwrap();
    fs::remove_file(one.join(BOAT)).unwrap();
    a.take_in(true).unwrap();
    fs::remove_file(one.join(LATER)).unwrap();
    a.take_in(true).unwrap();
    change(&one, TIDE, &format!("\n\n{CARRIED}"), "");
    change(
        &one,
        NIGHT,
        "\r\n\r\nShe",
        &format!("\r\n\r\n{CARRIED}\r\n\r\nShe"),
    );
    a.take_in(true).unwrap();
    fs::rename(
        one.join("manuscript/02-Part"),
        one.join("manuscript/02-Inland"),
    )
    .unwrap();
    a.take_in(true).unwrap();

    // The other laptop wrote somewhere else meanwhile: a merge without a question.
    change(b.root(), KEEPER, "Keeper of", "Keeper, and the last, of");
    b.take_in(true).unwrap();
    send(&b, &mut a, None);
    a.put_together().unwrap();
    send(&a, &mut b, None);
    (a, b)
}

/// Some more days on two laptops that have the same. `tag` is in every word that is new.
fn more_days(a: &mut Store, b: &mut Store, tag: &str) -> (Expected, BTreeMap<String, Vec<u8>>) {
    let (one, two) = (a.root().to_path_buf(), b.root().to_path_buf());

    // Both change one paragraph: a merge with an answer.
    change(
        &one,
        WREN,
        "harbour steps",
        &format!("harbour steps {tag}a"),
    );
    a.take_in(true).unwrap();
    change(&two, WREN, "*old* lamp", &format!("*old* lamp {tag}b"));
    b.take_in(true).unwrap();
    send(b, a, Some(Pick::Both));
    send(a, b, None);

    // Now they have the same, and the book is one file again.
    a.put_together().unwrap();
    let mut drive = BTreeMap::new();
    let short = a.book.trimmed(&b.book.version()).unwrap();
    drive.insert(SHORT.to_string(), to_file(&short).unwrap());
    let forgot = a.book.without_past().unwrap();
    drive.insert(FORGOT.to_string(), to_file(&forgot).unwrap());

    // The other laptop goes on without this one.
    change(&two, KEEPER, "the lamp", &format!("the lamp {tag}b"));
    change(
        &two,
        SETTINGS,
        "Ada Fenwick",
        &format!("Ada Fenwick {tag}b"),
    );
    b.take_in(true).unwrap();
    drive.insert(FITS.to_string(), to_file(&b.book).unwrap());
    change(
        &two,
        NIGHT,
        "counted to nine",
        &format!("counted to nine {tag}b"),
    );
    b.take_in(true).unwrap();
    drive.insert(ASKS.to_string(), to_file(&b.book).unwrap());

    // And this one makes three saves of its own.
    change(&one, NIGHT, "once more", &format!("once more {tag}a"));
    change(&one, SETTINGS, "Salt Road", &format!("Salt Road {tag}a"));
    a.take_in(true).unwrap();
    let salt = "manuscript/02-Inland/01-Road/01-Salt.md";
    change(
        &one,
        salt,
        "\u{76d0}\u{8def}",
        &format!("{tag}\u{1f9c2}\u{76d0}\u{8def}"),
    );
    a.take_in(true).unwrap();
    let before_last = plain(a.book.state());
    let last_words = format!("{tag}: the last thing written before the update.");
    let last = format!("manuscript/02-Inland/01-Road/02-Last-{tag}.md");
    put(&one, &last, &format!("{last_words}\n"));
    a.take_in(true).unwrap();

    let trial = fits(&a.book, &drive[FITS]);
    let fits_base = plain(trial.base.clone().unwrap());
    let mut all = Vec::new();
    let mut book = again(&a.book);
    book.accept(trial).unwrap();
    all.push(plain(book.state()));
    let asked = asks(&a.book, &drive[ASKS]);
    let mut both_words = Vec::new();
    for pick in [Pick::Mine, Pick::Theirs, Pick::Both] {
        let mut book = again(&a.book);
        assert!(book.answer_with(&asked, pick).unwrap());
        all.push(plain(book.state()));
        both_words = book.working().words();
    }
    let mut all = all.into_iter();
    let expected = Expected {
        made_with: BTreeMap::new(),
        project: a.book.project(),
        past: past(&a.book),
        saved: plain(a.book.state()),
        before_last,
        last_words,
        drive: drive
            .iter()
            .map(|(name, file)| {
                let book = Book::read(from_file(file).unwrap()).unwrap();
                (name.clone(), plain(book.state()))
            })
            .collect(),
        fits_base,
        fits: all.next().unwrap(),
        asks: asked.ask,
        mine: all.next().unwrap(),
        theirs: all.next().unwrap(),
        both_words,
    };
    (expected, drive)
}

/// The same book, opened once more.
fn again(book: &Book) -> Book {
    Book::read(&book.bytes().unwrap()).unwrap()
}

/// What each paragraph of a text says, and its ID.
fn paragraphs(text: &Text) -> BTreeMap<&str, &str> {
    let words: Vec<&str> = text
        .typst
        .split("\n\n")
        .map(str::trim)
        .filter(|words| !words.is_empty())
        .collect();
    assert_eq!(words.len(), text.ids.len(), "{words:?}");
    let ids = text.ids.iter().map(String::as_str);
    words.into_iter().zip(ids).collect()
}

fn files_under(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            let kind = fs::symlink_metadata(&path).unwrap().file_type();
            assert!(!kind.is_symlink(), "a link: {}", path.display());
            if kind.is_dir() {
                folders.push(path);
            } else {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

fn name_in(root: &Path, path: &Path) -> String {
    let name = path.strip_prefix(root).unwrap().to_string_lossy();
    name.replace('\\', "/")
}

/// The checksum of everything the tests go by.
fn sums(folder: &Path) -> String {
    let mut files = files_under(&folder.join(LAPTOP));
    files.extend(files_under(&folder.join(DRIVE)));
    files.push(folder.join(EXPECTED));
    let line = |path: &PathBuf| {
        let sum = Sha256::digest(fs::read(path).unwrap());
        let sum: String = sum.iter().map(|b| format!("{b:02x}")).collect();
        format!("{sum}  {}\n", name_in(folder, path))
    };
    files.iter().map(line).collect()
}

fn is_unchanged(folder: &Path) -> bool {
    fs::read_to_string(folder.join(SUMS)).unwrap() == sums(folder)
}

/// Write the folder of the first laptop, the files on Drive and what they say.
fn keep(folder: &Path, a: Store, mut expected: Expected, drive: &BTreeMap<String, Vec<u8>>) {
    for old in [LAPTOP, DRIVE] {
        if folder.join(old).exists() {
            fs::remove_dir_all(folder.join(old)).unwrap();
        }
    }
    let root = a.root().to_path_buf();
    drop(a);
    for path in files_under(&root) {
        let name = name_in(&root, &path);
        if name == format!("{DIR}/lock") {
            continue;
        }
        let name = name.strip_prefix('.').unwrap_or(&name);
        let to = folder.join(LAPTOP).join(name);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(&path, to).unwrap();
    }
    fs::create_dir_all(folder.join(DRIVE)).unwrap();
    for (name, file) in drive {
        fs::write(folder.join(DRIVE).join(name), file).unwrap();
    }
    let lock =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock")).unwrap();
    let (_, loro) = lock.split_once("name = \"loro\"\nversion = \"").unwrap();
    let loro = loro.split('"').next().unwrap();
    expected.made_with.insert("loro".into(), loro.into());
    let text = serde_json::to_string_pretty(&expected).unwrap() + "\n";
    fs::write(folder.join(EXPECTED), text).unwrap();
    fs::write(folder.join(SUMS), sums(folder)).unwrap();
}

/// A copy of the fixture project, checked against its sums first.
fn copied(dir: &Path) -> (Expected, PathBuf) {
    let folder = fixtures();
    assert!(is_unchanged(&folder), "the fixtures differ from {SUMS}");
    let text = fs::read_to_string(folder.join(EXPECTED)).unwrap();
    let root = dir.join("The Salt Road");
    let from = folder.join(LAPTOP);
    for path in files_under(&from) {
        let name = name_in(&from, &path);
        let hidden = if name.starts_with("grimoire/") {
            "."
        } else {
            ""
        };
        let to = root.join(format!("{hidden}{name}"));
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(&path, to).unwrap();
    }
    (serde_json::from_str(&text).unwrap(), root)
}

fn on_drive(name: &str) -> Vec<u8> {
    fs::read(fixtures().join(DRIVE).join(name)).unwrap()
}

/// Everything of the project but the book's own folder and the plain copies.
fn own(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let files = files_under(root);
    let files = files.iter().map(|p| (name_in(root, p), p));
    files
        .filter(|(name, _)| !name.starts_with(DIR) && !name.starts_with("typst/"))
        .map(|(name, path)| (name, fs::read(path).unwrap()))
        .collect()
}

#[test]
fn an_old_project_opens_whole_takes_new_words_and_opens_again() {
    let dir = tempfile::tempdir().unwrap();
    let (x, root) = copied(dir.path());
    let before = own(&root);
    let mut store = Store::open(&root).unwrap();
    assert_eq!(store.notice, None);
    assert_eq!(plain(store.book.state()), x.saved);
    assert_eq!(past(&store.book), x.past);
    assert_eq!(store.book.project(), x.project);
    // The folder has what the book has, so nothing is new and nothing is written.
    // The version that wrote this didn't note the folders yet. WrOS always looks
    // at the project first, and that notes them.
    assert!(store.take_in(true).unwrap().texts.is_empty());
    assert!(store.is_current().unwrap());
    assert!(store.write_out(write).unwrap().is_empty());
    assert_eq!(plain(store.book.state()), x.saved);
    assert_eq!(own(&root), before);
    let words = store.book.working().words().join(" ");
    assert!(words.contains(&x.last_words) && words.contains(CARRIED));
    assert!(!words.contains("one too many"), "a deleted scene is back");

    // Add to it, once as a change beside the book and once in one file with it.
    change(&root, WREN, "It went out", "After the update it went out");
    store.take_in(true).unwrap();
    put(&root, BOAT, "A scene written after the update.\n");
    fs::remove_file(root.join(LETTER)).unwrap();
    store.take_in(true).unwrap();
    let words = store.book.working().words().join(" ");
    assert!(words.contains("After the update it went out"));
    assert!(words.contains("A scene written after the update."));
    let state = store.book.state();
    drop(store);
    let mut store = Store::open(&root).unwrap();
    assert_eq!(store.book.state(), state);
    store.put_together().unwrap();
    drop(store);
    let store = Store::open(&root).unwrap();
    assert_eq!((store.book.state(), store.notice.as_ref()), (state, None));
    // Paragraphs that nobody touched kept their IDs.
    let state = store.book.state();
    let mut kept = 0;
    for (text, was) in &x.saved.texts {
        let now = paragraphs(&state.texts[text]);
        for (words, id) in paragraphs(was) {
            if let Some(there) = now.get(words) {
                assert_eq!(*there, id, "{words}");
                kept += 1;
            }
        }
    }
    assert!(kept >= 10, "{kept}");
}

#[test]
fn what_is_on_drive_opens_whole_on_a_new_laptop() {
    let dir = tempfile::tempdir().unwrap();
    let (x, _) = copied(dir.path());
    assert_eq!(x.drive.len(), 4);
    for (name, want) in &x.drive {
        let root = dir.path().join(name);
        let mut store = laptop_from(&root, &on_drive(name));
        assert_eq!(&plain(store.book.state()), want, "{name}");
        assert_eq!(store.book.project(), x.project, "{name}");
        let now = Reader::default().read(&root).unwrap();
        assert_eq!(now, store.book.working(), "{name}");
        change(&root, WREN, "It went out", "After the update it went out");
        store.take_in(true).unwrap();
        let words = store.book.working().words().join(" ");
        assert!(words.contains("After the update it went out"), "{name}");
        let state = store.book.state();
        drop(store);
        assert_eq!(Store::open(&root).unwrap().book.state(), state, "{name}");
    }
    let short = Book::read(from_file(&on_drive(SHORT)).unwrap()).unwrap();
    let forgot = Book::read(from_file(&on_drive(FORGOT)).unwrap()).unwrap();
    assert_eq!(forgot.number().0, short.number().0 + 1);
}

#[test]
fn two_laptops_merge_what_older_versions_wrote_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let (x, root) = copied(dir.path());
    let mut store = Store::open(&root).unwrap();
    assert!(store.take_in(true).unwrap().texts.is_empty());
    let mine = again(&store.book);

    // Without a question, the same as the version that wrote it.
    let trial = fits(&store.book, &on_drive(FITS));
    assert_eq!(trial.base.clone().map(plain), Some(x.fits_base));
    store.book.accept(trial).unwrap();
    assert_eq!(plain(store.book.state()), x.fits);
    store.save().unwrap();
    store.write_out(write).unwrap();
    let state = store.book.state();
    drop(store);
    assert_eq!(Store::open(&root).unwrap().book.state(), state);

    // With one, and each answer to it.
    let file = on_drive(ASKS);
    let trial = asks(&mine, &file);
    assert_eq!(trial.ask, x.asks);
    for (pick, want) in [
        (Pick::Mine, Some(&x.mine)),
        (Pick::Theirs, Some(&x.theirs)),
        (Pick::Both, None),
    ] {
        let mut book = again(&mine);
        assert!(book.answer_with(&trial, pick).unwrap());
        match want {
            Some(want) => assert_eq!(&plain(book.state()), want, "{pick:?}"),
            // A paragraph that is there twice now has a new ID.
            None => assert_eq!(book.working().words(), x.both_words),
        }
        // The other laptop takes the answer without being asked again.
        let mut other = Book::read(from_file(&file).unwrap()).unwrap();
        let answer = to_file(&book).unwrap();
        let trial = fits(&other, &answer);
        other.accept(trial).unwrap();
        assert_eq!(other.state(), book.state(), "{pick:?}");
    }
}

#[test]
fn a_shortened_history_still_merges_and_a_forgotten_one_still_asks() {
    let mut short = Book::read(from_file(&on_drive(SHORT)).unwrap()).unwrap();
    let mut other = Book::read(from_file(&on_drive(FITS)).unwrap()).unwrap();
    let trial = fits(&short, &on_drive(FITS));
    short.accept(trial).unwrap();
    assert_eq!(short.state(), other.state());

    let forgot = on_drive(FORGOT);
    let trial = asks(&other, &forgot);
    assert!(other.answer_with(&trial, Pick::Mine).unwrap());
    assert_eq!(other.number().0, 1);
    assert_eq!(other.working().words(), short.working().words());
}

/// Its last look was before the past that the other laptop has let go of.
#[test]
fn a_laptop_that_was_away_too_long_is_told_so() {
    let dir = tempfile::tempdir().unwrap();
    let one = dir.path().join("one");
    put(&one, WREN, "Wren lit the lamp.\n\nIt went out.\n");
    let mut a = Store::create(&one).unwrap();
    let mut b = again(&a.book);
    for words in ["at dusk", "at night", "at dawn"] {
        change(&one, WREN, "the lamp", &format!("the lamp {words}"));
        a.take_in(true).unwrap();
    }
    let short = a.book.trimmed(&a.book.version()).unwrap();
    let refused = |here: &Book, there: &Book| {
        let error = here.judge(&there.bytes().unwrap()).err().unwrap();
        assert!(error.to_string().contains("away too long"), "{error:#}");
    };
    refused(&b, &short);
    // Nor when it wrote something itself, and that can't be taken there either.
    let mut now = b.working();
    now.folders[0].scenes[0].typst.push_str(" She slept.");
    b.take_in(&now, true).unwrap();
    refused(&b, &short);
    refused(&short, &b);
}

/// Where each piece of a file of changes begins, and where the last one ends.
fn pieces(changes: &[u8]) -> Vec<usize> {
    let mut out = vec![0];
    let mut at = 0;
    while at < changes.len() {
        let line = changes[at..].iter().position(|&b| b == b'\n').unwrap();
        let head = std::str::from_utf8(&changes[at..at + line]).unwrap();
        let len: usize = head.rsplit(' ').next().unwrap().parse().unwrap();
        at += line + 1 + len;
        out.push(at);
    }
    assert_eq!(at, changes.len());
    out
}

#[test]
fn an_old_save_that_was_cut_off_costs_nothing() {
    let whole = {
        let dir = tempfile::tempdir().unwrap();
        let (_, root) = copied(dir.path());
        fs::read(root.join(DIR).join(CHANGES)).unwrap()
    };
    let ends = pieces(&whole);
    assert_eq!(ends.len(), 4, "three saves after the book");
    let (last, end) = (ends[2], ends[3]);
    for cut in [last + 1, last + 20, (last + end) / 2, end - 1] {
        let dir = tempfile::tempdir().unwrap();
        let (x, root) = copied(dir.path());
        fs::write(root.join(DIR).join(CHANGES), &whole[..cut]).unwrap();
        let mut store = Store::open(&root).unwrap();
        // All but the last save is there, and the folder has the words of that one.
        assert_eq!(plain(store.book.state()), x.before_last, "cut at {cut}");
        store.take_in(true).unwrap();
        let now = store.book.working();
        assert_eq!(now, Reader::default().read(&root).unwrap());
        assert!(now.words().join(" ").contains(&x.last_words));
        let state = store.book.state();
        drop(store);
        assert_eq!(Store::open(&root).unwrap().book.state(), state);
    }
}

#[test]
fn the_old_book_before_opens_when_the_book_is_damaged() {
    let dir = tempfile::tempdir().unwrap();
    let (x, root) = copied(dir.path());
    let path = root.join(DIR).join(BOOK);
    let mut book = fs::read(&path).unwrap();
    let middle = book.len() / 2;
    book[middle] ^= 1;
    fs::write(&path, book).unwrap();
    let mut store = Store::open(&root).unwrap();
    let notice = store.notice.clone().unwrap();
    assert!(notice.contains("The one before it is open"), "{notice}");
    store.take_in(true).unwrap();
    let now = store.book.working().words();
    assert_eq!(now, Reader::default().read(&root).unwrap().words());
    assert!(now.join(" ").contains(&x.last_words));
}

#[test]
fn a_changed_byte_in_a_fixture_is_noticed() {
    let from = fixtures();
    let dir = tempfile::tempdir().unwrap();
    for path in files_under(&from) {
        let to = dir.path().join(path.strip_prefix(&from).unwrap());
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(&path, to).unwrap();
    }
    assert!(is_unchanged(dir.path()));
    let mut files = files_under(&dir.path().join(LAPTOP));
    files.extend(files_under(&dir.path().join(DRIVE)));
    files.push(dir.path().join(EXPECTED));
    for path in files {
        let was = fs::read(&path).unwrap();
        for at in [0, was.len() / 2, was.len() - 1] {
            let mut now = was.clone();
            now[at] ^= 1;
            fs::write(&path, now).unwrap();
            assert!(!is_unchanged(dir.path()), "{} at {at}", path.display());
        }
        fs::write(&path, was).unwrap();
    }
    fs::write(dir.path().join(LAPTOP).join("stray"), "x").unwrap();
    assert!(!is_unchanged(dir.path()));
}

/// Makes the fixtures again with the code checked out. Does nothing unless
/// `WROS_WRITE_OLD_BOOKS` is set: `1` for the fixtures, or a folder of its own.
#[test]
#[ignore = "writes the fixtures; see the top of this file"]
fn write_old_book_fixtures() {
    let Some(to) = std::env::var_os("WROS_WRITE_OLD_BOOKS") else {
        return;
    };
    let folder = if to == "1" { fixtures() } else { to.into() };
    let dir = tempfile::tempdir().unwrap();
    let (mut a, mut b) = first_days(dir.path());
    let (expected, drive) = more_days(&mut a, &mut b, "early");
    keep(&folder, a, expected, &drive);
}

/// Goes on with the fixtures the way an updated laptop does, and keeps what comes of it in
/// the folder that `WROS_CARRY_ON` names.
#[test]
#[ignore = "writes a folder for trying to go back; see the top of this file"]
fn carry_on_with_old_books() {
    let Some(folder) = std::env::var_os("WROS_CARRY_ON") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let (_, root) = copied(dir.path());
    let mut a = Store::open(&root).unwrap();
    let mut b = laptop_from(&dir.path().join("two/The Salt Road"), &on_drive(ASKS));
    send(&b, &mut a, Some(Pick::Theirs));
    send(&a, &mut b, None);
    let (expected, drive) = more_days(&mut a, &mut b, "later");
    keep(Path::new(&folder), a, expected, &drive);
}
