#![allow(clippy::unwrap_used)]

use crate::stand_in::{Break, StandIn};
use crate::*;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// What a project holds: each file by its place.
type Files = BTreeMap<String, Vec<u8>>;

const BOOK: &str = ".grimoire/book/book.wros";

fn files(all: &[(&str, &str)]) -> Files {
    let all = all.iter();
    all.map(|(at, text)| (at.to_string(), text.as_bytes().to_vec()))
        .collect()
}

fn device(id: &str) -> Device {
    Device {
        id: id.into(),
        name: format!("The {id} laptop"),
    }
}

fn outgoing(dir: &Path, project: &Files, from: &str, time: usize) -> Outgoing {
    let mut out = Vec::new();
    for (n, (at, bytes)) in project.iter().enumerate() {
        let path = dir.join(format!("{from}-{n}"));
        fs::write(&path, bytes).unwrap();
        out.push(Source {
            name: at.clone(),
            what: What::File(path),
            own: (at == BOOK).then(|| "book.wros".to_string()),
            must: None,
        });
    }
    Outgoing {
        kind: Kind::Project,
        id: "the-lamp".into(),
        title: "The Lamp".into(),
        device: device(from),
        book: 0,
        time: format!("2026-12-25T{:02}:{:02}:00Z", time / 60, time % 60),
        wros: "0.1.0-rc37".into(),
        last: 0,
        files: out,
        left: Vec::new(),
    }
}

fn try_copy(shelf: &StandIn, project: &Files, from: &str, time: usize) -> Result<Sent> {
    let dir = tempfile::tempdir().unwrap();
    let out = outgoing(dir.path(), project, from, time);
    send(shelf, &out, &mut Marks::default(), &mut || true)
}

fn copy(shelf: &StandIn, project: &Files, from: &str, time: usize) -> Sent {
    let sent = try_copy(shelf, project, from, time).unwrap();
    assert_eq!(sent.untidy, None);
    sent
}

/// The files of a copy, and those that were bad.
fn bring(shelf: &StandIn, one: &Manifest) -> (Files, Vec<String>) {
    let dir = tempfile::tempdir().unwrap();
    let into = dir.path().join("new");
    let bad = fetch(shelf, one, &into, &mut |_| true).unwrap();
    let mut out = Files::new();
    for file in &one.files {
        if let Ok(bytes) = fs::read(into.join(&file.name)) {
            out.insert(file.name.clone(), bytes);
        }
    }
    (out, bad.into_iter().map(|b| b.0).collect())
}

/// The newest copy of this device that has all its files.
fn newest(shelf: &StandIn, from: &str) -> Option<Files> {
    let all = look(shelf).unwrap().found.into_iter();
    let mut mine = all.filter(|f| f.manifest.device.id == from && f.missing.is_empty());
    mine.find_map(|f| {
        let (files, bad) = bring(shelf, &f.manifest);
        bad.is_empty().then_some(files)
    })
}

fn lamp() -> Files {
    files(&[
        (BOOK, "Wren lit the lamp."),
        ("notes/map.png", "a map"),
        ("exports/The Lamp.pdf", "pages"),
        ("notes/the same map.png", "a map"),
    ])
}

fn lamp_later() -> Files {
    files(&[
        (BOOK, "Wren lit the old lamp."),
        ("notes/map.png", "a better map"),
        ("exports/The Lamp.pdf", "pages"),
    ])
}

#[test]
fn r7_cleanup_returns_room_to_the_shelf() {
    let shelf = StandIn::default();
    shelf.room.set(Some(3));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("words");
    fs::write(&path, b"abc").unwrap();
    let mark = Mark::of(&path).unwrap();
    shelf.put(&path, "old", &mark).unwrap();
    assert_eq!(shelf.put(&path, "new", &mark), Err(Trouble::Full));
    shelf.break_at(1, Break::After(Trouble::Offline));
    assert_eq!(shelf.delete("old"), Err(Trouble::Offline));
    shelf.delete("old").unwrap();
    shelf.put(&path, "new", &mark).unwrap();
    assert_eq!(shelf.room.get(), Some(0));
}

#[cfg(target_os = "linux")]
#[test]
fn r7_a_replaced_copy_source_does_not_supply_outside_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    fs::create_dir(&root).unwrap();
    let outside = dir.path().join("elsewhere");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("red-1"), b"unrelated words").unwrap();
    let data = files(&[(BOOK, "Lamp."), ("extra", "Original.")]);
    for parent in [false, true] {
        let source = root.join("attachments");
        fs::create_dir(&source).unwrap();
        let out = outgoing(&source, &data, "red", 0);
        let path = source.join("red-1");
        if parent {
            fs::rename(&source, root.join("held")).unwrap();
            std::os::unix::fs::symlink(&outside, &source).unwrap();
        } else {
            fs::remove_file(&path).unwrap();
            std::os::unix::fs::symlink(outside.join("red-1"), &path).unwrap();
        }
        let mut out = out;
        // Its required input is in separate, private staging.
        let book = root.join("book");
        fs::write(&book, b"Lamp.").unwrap();
        out.files[0].what = What::File(book);
        let shelf = StandIn::default();
        let sent = send(&shelf, &out, &mut Marks::default(), &mut || true).unwrap();
        assert_eq!(sent.waiting.len(), 1);
        assert_eq!(sent.waiting[0].name, "extra");
        assert!(sent.waiting[0].why.is_some());
        assert_eq!(newest(&shelf, "red").unwrap(), files(&[(BOOK, "Lamp.")]));
        if !parent {
            fs::remove_dir_all(source).unwrap();
        }
    }
}

#[test]
fn r6_bad_sequence_names_do_not_advance_the_copy_counter() {
    let shelf = StandIn::default();
    copy(&shelf, &lamp(), "red", 1);
    shelf.files.borrow_mut().insert(
        "projects/the-lamp/red/copy-18446744073709551615-0000000000000000.json".into(),
        vec![b"damaged list".to_vec()],
    );
    assert_eq!(copy(&shelf, &lamp_later(), "red", 2).number, 2);
    let dir = tempfile::tempdir().unwrap();
    let mut out = outgoing(dir.path(), &lamp(), "red", 3);
    out.last = u64::MAX;
    assert!(matches!(
        send(&shelf, &out, &mut Marks::default(), &mut || true),
        Err(Trouble::Here(_))
    ));
}

#[test]
fn r6_copy_checks_unhashed_files_before_reuse_or_retention() {
    let shelf = StandIn::default();
    copy(&shelf, &lamp(), "red", 1);
    copy(&shelf, &lamp_later(), "red", 2);
    let at = format!(
        "projects/the-lamp/files/{}",
        Mark::of_bytes(b"a better map").sha256
    );
    shelf
        .files
        .borrow_mut()
        .insert(at.clone(), vec![b"a broken map".to_vec()]);
    copy(&shelf, &files(&[(BOOK, "Dawn.")]), "red", 3);
    assert_eq!(look(&shelf).unwrap().found[1].manifest.number, 1);

    shelf
        .files
        .borrow_mut()
        .insert(at.clone(), vec![b"a broken map".to_vec()]);
    assert_eq!(copy(&shelf, &lamp_later(), "red", 4).waiting.len(), 0);
    assert_eq!(shelf.files.borrow()[&at], [b"a better map".to_vec()]);
}

#[test]
fn r6_copy_reuses_a_verified_duplicate_without_trying_to_replace_it() {
    for sums in [true, false] {
        let shelf = StandIn::default();
        shelf.sums.set(sums);
        copy(&shelf, &lamp(), "red", 1);
        let at = format!(
            "projects/the-lamp/files/{}",
            Mark::of_bytes(b"a map").sha256
        );
        let copies = vec![b"a mat".to_vec(), b"a map".to_vec()];
        shelf.files.borrow_mut().insert(at.clone(), copies.clone());
        let sent = copy(&shelf, &lamp(), "red", 2);
        assert!(sent.waiting.is_empty());
        assert_eq!(sent.uploaded, 0);
        assert_eq!(shelf.files.borrow()[&at], copies);
        assert_eq!(newest(&shelf, "red").unwrap(), lamp());
    }
}

#[test]
fn a_copy_comes_back_whole() {
    let shelf = StandIn::default();
    let sent = copy(&shelf, &lamp(), "red", 1);
    assert_eq!(
        (sent.number, sent.uploaded),
        (1, 3),
        "the same map goes once"
    );
    assert!(sent.waiting.is_empty());
    let all = look(&shelf).unwrap();
    assert!(all.refused.is_empty());
    let one = &all.found[0];
    assert_eq!(all.found.len(), 1);
    assert_eq!(one.manifest.title, "The Lamp");
    assert_eq!(one.manifest.device, device("red"));
    assert!(one.missing.is_empty());
    assert_eq!(bring(&shelf, &one.manifest), (lamp(), vec![]));
}

#[test]
fn nothing_new_sends_nothing() {
    for sums in [true, false] {
        let shelf = StandIn::default();
        shelf.sums.set(sums);
        copy(&shelf, &lamp(), "red", 1);
        let (puts, names) = (shelf.puts.get(), shelf.names());
        let again = copy(&shelf, &lamp(), "red", 2);
        assert_eq!((again.number, again.uploaded), (1, 0));
        assert_eq!((shelf.puts.get(), shelf.names()), (puts, names));
        // Only what's new is sent, and the copy before it stays.
        let sent = copy(&shelf, &lamp_later(), "red", 3);
        assert_eq!((sent.number, sent.uploaded), (2, 2));
        assert_eq!(look(&shelf).unwrap().found.len(), 2);
        let last = copy(&shelf, &files(&[(BOOK, "The end.")]), "red", 4);
        assert_eq!(last.number, 3);
        assert_eq!(look(&shelf).unwrap().found.len(), 2);
        let text = shelf.names().join("\n");
        assert_eq!(text.matches("/book-").count(), 2, "{text}");
        assert_eq!(text.matches("/files/").count(), 2, "{text}");
    }
}

#[test]
fn cut_off_at_any_request_the_newest_copy_is_whole() {
    for answer_lost in [false, true] {
        for n in 1.. {
            let shelf = StandIn::default();
            shelf.sums.set(n % 2 == 0);
            copy(
                &shelf,
                &files(&[(BOOK, "Before."), ("old.png", "old")]),
                "red",
                1,
            );
            copy(&shelf, &lamp(), "red", 2);
            let how = if answer_lost {
                Break::After
            } else {
                Break::Before
            };
            shelf.break_at(n, how(Trouble::Offline));
            let sent = try_copy(&shelf, &lamp_later(), "red", 3);
            if !shelf.mend() {
                assert!(n > 9, "only {} requests", n - 1);
                break;
            }
            let now = newest(&shelf, "red").unwrap();
            match &sent {
                Ok(sent) => {
                    // The words were there. Only the clearing up was cut off.
                    assert_eq!(sent.untidy, Some(Trouble::Offline), "request {n}");
                    assert_eq!(now, lamp_later(), "request {n}");
                }
                Err(e) => {
                    assert_eq!(*e, Trouble::Offline);
                    let whole = now == lamp() || answer_lost && now == lamp_later();
                    assert!(whole, "request {n}: {now:?}");
                }
            }
            // The next one finishes it and clears up.
            copy(&shelf, &lamp_later(), "red", 4);
            assert_eq!(newest(&shelf, "red").unwrap(), lamp_later());
            let clean = StandIn::default();
            copy(&clean, &lamp(), "red", 2);
            copy(&clean, &lamp_later(), "red", 3);
            let count = |s: &StandIn, what: &str| {
                let names = s.names();
                names.iter().filter(|name| name.contains(what)).count()
            };
            for what in ["/copy-", "/book-", "/files/"] {
                assert_eq!(count(&shelf, what), count(&clean, what), "{n}: {what}");
            }
        }
    }
}

#[test]
fn a_damaged_or_missing_file_is_named_and_the_copy_before_is_whole() {
    let shelf = StandIn::default();
    copy(&shelf, &lamp(), "red", 1);
    copy(&shelf, &lamp_later(), "red", 2);
    let first = look(&shelf).unwrap().found[0].manifest.clone();
    let book = first.files.iter().find(|f| f.name == BOOK).unwrap();
    let at = format!("projects/the-lamp/{}", book.at);
    let good = shelf.files.borrow()[&at].clone();
    // The same length, other words: only the checksum tells.
    let bad = vec![b"Wren lit the odd lamp.".to_vec()];
    shelf.files.borrow_mut().insert(at.clone(), bad);
    let (got, named) = bring(&shelf, &first);
    assert_eq!(named, [BOOK]);
    assert!(!got.contains_key(BOOK), "a bad file is never handed over");
    assert_eq!(newest(&shelf, "red").unwrap(), lamp());
    shelf.files.borrow_mut().remove(&at);
    let all = look(&shelf).unwrap().found;
    assert_eq!(all[0].missing, [BOOK]);
    assert!(all[1].missing.is_empty());
    assert_eq!(bring(&shelf, &first).1, [BOOK]);
    // The next copy puts it right.
    copy(&shelf, &lamp_later(), "red", 3);
    assert_eq!(shelf.files.borrow()[&at], good);
    // Another device cleared a picture away that this one had just named.
    let map = first.files.iter().find(|f| f.name == "notes/map.png");
    let map = format!("projects/the-lamp/{}", map.unwrap().at);
    assert!(shelf.files.borrow_mut().remove(&map).is_some());
    assert_eq!(look(&shelf).unwrap().found[0].missing, ["notes/map.png"]);
    assert_eq!(copy(&shelf, &lamp_later(), "red", 4).uploaded, 1);
    assert_eq!(newest(&shelf, "red").unwrap(), lamp_later());
    // Two files of one name, and one of them wrong. Keep the good one safe.
    shelf.sums.set(true);
    let mut two = good.clone();
    two.insert(0, b"Wren lit the odd lamp.".to_vec());
    shelf.files.borrow_mut().insert(at.clone(), two.clone());
    copy(&shelf, &lamp_later(), "red", 5);
    assert_eq!(shelf.files.borrow()[&at], two);
    assert_eq!(newest(&shelf, "red").unwrap(), lamp_later());
}

#[test]
fn a_damaged_list_is_refused_and_replaced() {
    let shelf = StandIn::default();
    copy(&shelf, &lamp(), "red", 1);
    copy(&shelf, &lamp_later(), "red", 2);
    let name = shelf.names().into_iter().rfind(|n| n.contains("/copy-"));
    let name = name.unwrap();
    for damage in [
        |b: &mut Vec<u8>| b.truncate(20),
        |b: &mut Vec<u8>| b.clear(),
        |b: &mut Vec<u8>| {
            // Still a list, with another title.
            let text = String::from_utf8(b.clone()).unwrap();
            *b = text.replace("The Lamp\"", "The Damp\"").into_bytes();
        },
    ] {
        let good = shelf.files.borrow()[&name].clone();
        damage(&mut shelf.files.borrow_mut().get_mut(&name).unwrap()[0]);
        let all = look(&shelf).unwrap();
        assert_eq!(all.found.len(), 1);
        assert!(matches!(&all.refused[..], [(_, Trouble::Damaged(_))]));
        assert_eq!(newest(&shelf, "red").unwrap(), lamp());
        shelf.files.borrow_mut().insert(name.clone(), good);
    }
    shelf.files.borrow_mut().get_mut(&name).unwrap()[0].clear();
    let dir = tempfile::tempdir().unwrap();
    let mut out = outgoing(dir.path(), &lamp_later(), "red", 3);
    out.last = 2; // The laptop still knows the number of the damaged copy.
    assert_eq!(
        send(&shelf, &out, &mut Marks::default(), &mut || true)
            .unwrap()
            .number,
        3
    );
    assert!(!shelf.names().contains(&name));
    assert!(look(&shelf).unwrap().refused.is_empty());
    assert_eq!(newest(&shelf, "red").unwrap(), lamp_later());
}

/// Put a list there as if some version of WrOS had written it.
fn plant(shelf: &StandIn, from: &str, number: u64, list: &serde_json::Value) {
    let bytes = serde_json::to_vec(list).unwrap();
    let mark = &Mark::of_bytes(&bytes).sha256[..16];
    let name = format!("projects/the-lamp/{from}/copy-{number:08}-{mark}.json");
    shelf.files.borrow_mut().insert(name, vec![bytes]);
}

fn list_of(shelf: &StandIn) -> serde_json::Value {
    let one = look(shelf).unwrap().found.remove(0).manifest;
    serde_json::to_value(one).unwrap()
}

#[test]
fn a_newer_format_is_refused_and_left_alone() {
    let shelf = StandIn::default();
    copy(&shelf, &lamp(), "red", 1);
    let later = serde_json::json!({ "format": 2, "all": "different" });
    plant(&shelf, "red", 2, &later);
    let before = shelf.files.borrow().clone();
    assert_eq!(
        try_copy(&shelf, &lamp_later(), "red", 3),
        Err(Trouble::Newer)
    );
    assert_eq!(*shelf.files.borrow(), before);
    let all = look(&shelf).unwrap();
    assert_eq!(
        all.refused,
        [("projects/the-lamp/red".to_string(), Trouble::Newer)]
    );
    assert_eq!(all.found.len(), 1);
    // Another device's newer copy may need any of the files they share.
    let shelf = StandIn::default();
    copy(&shelf, &lamp(), "red", 1);
    plant(&shelf, "blue", 1, &later);
    let shared = |s: &StandIn| {
        let names = s.names().into_iter();
        names.filter(|n| n.contains("/files/")).collect::<Vec<_>>()
    };
    let had = shared(&shelf);
    for (n, words) in ["One.", "Two.", "Three."].into_iter().enumerate() {
        let sent = try_copy(&shelf, &files(&[(BOOK, words)]), "red", n + 2).unwrap();
        assert_eq!(sent.untidy, Some(Trouble::Newer));
    }
    assert_eq!(shared(&shelf), had);
}

#[test]
fn a_list_never_leads_out_of_its_folder() {
    let shelf = StandIn::default();
    copy(&shelf, &lamp(), "red", 1);
    let good = list_of(&shelf);
    let sum = "a".repeat(64);
    let mut bad = Vec::new();
    for name in ["../away", "/away", "notes/../../away", "notes//away", "."] {
        let mut one = good.clone();
        one["files"][0]["name"] = name.into();
        bad.push(one);
    }
    // One file where another needs a folder, and one place twice.
    for (a, b) in [("notes", "notes/map.png"), ("map.png", "map.png")] {
        let mut one = good.clone();
        one["files"][0]["name"] = a.into();
        one["files"][1]["name"] = b.into();
        bad.push(one);
    }
    for at in [
        format!("blue/book-{sum}.wros"),
        format!("files/../../../{sum}"),
        format!("files/{}", "b".repeat(64)),
        format!("../files/{sum}"),
    ] {
        let mut one = good.clone();
        one["files"][0]["at"] = at.into();
        one["files"][0]["sha256"] = sum.clone().into();
        bad.push(one);
    }
    for (key, value) in [("id", "another"), ("kind", "brain"), ("id", "../..")] {
        let mut one = good.clone();
        one[key] = value.into();
        bad.push(one);
    }
    for one in &bad {
        let shelf = StandIn::default();
        plant(&shelf, "red", 1, one);
        let all = look(&shelf).unwrap();
        assert!(all.found.is_empty(), "{one}");
        assert!(matches!(&all.refused[..], [(_, Trouble::Damaged(_))]));
    }
    let mut out = lamp();
    out.insert("../away".into(), b"words".to_vec());
    assert!(try_copy(&StandIn::default(), &out, "red", 1).is_err());
}

#[test]
fn a_full_place_says_so_and_keeps_the_copy_before() {
    for room in 0..60 {
        let shelf = StandIn::default();
        copy(&shelf, &lamp(), "red", 1);
        shelf.room.set(Some(room));
        let sent = try_copy(&shelf, &lamp_later(), "red", 2);
        assert_eq!(sent, Err(Trouble::Full), "{room} bytes");
        assert_eq!(newest(&shelf, "red").unwrap(), lamp());
    }
    for (trouble, says) in [
        (Trouble::Full, "no room"),
        (Trouble::Offline, "can't be reached"),
        (Trouble::SignedOut, "sign in"),
        (Trouble::Limited, "tries again later"),
        (Trouble::Newer, "Update WrOS"),
    ] {
        assert!(trouble.to_string().contains(says), "{trouble}");
    }
}

#[test]
fn words_go_first_and_big_files_may_wait() {
    let shelf = StandIn::default();
    let dir = tempfile::tempdir().unwrap();
    let mut out = outgoing(dir.path(), &lamp(), "red", 1);
    out.files.reverse();
    let sent = send(&shelf, &out, &mut Marks::default(), &mut || false).unwrap();
    let names: Vec<_> = sent.waiting.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(names.len(), 3, "{names:?}");
    let one = look(&shelf).unwrap().found.remove(0);
    assert_eq!(one.manifest.waiting, sent.waiting);
    assert_eq!(
        bring(&shelf, &one.manifest).0,
        files(&[(BOOK, "Wren lit the lamp.")])
    );
    // One more each time.
    let mut left = 1;
    let mut one_more = || {
        left -= 1;
        left >= 0
    };
    let sent = send(&shelf, &out, &mut Marks::default(), &mut one_more).unwrap();
    assert_eq!((sent.number, sent.uploaded), (2, 1));
    let sent = send(&shelf, &out, &mut Marks::default(), &mut || true).unwrap();
    assert!(sent.waiting.is_empty());
    assert_eq!(newest(&shelf, "red").unwrap(), lamp());
}

#[test]
fn one_file_that_cant_be_read_doesnt_hold_up_the_words() {
    let shelf = StandIn::default();
    let dir = tempfile::tempdir().unwrap();
    let mut out = outgoing(dir.path(), &lamp(), "red", 1);
    let map = out.files.iter_mut().find(|f| f.name == "notes/map.png");
    map.unwrap().what = What::File(dir.path().join("gone"));
    let sent = send(&shelf, &out, &mut Marks::default(), &mut || true).unwrap();
    assert_eq!(sent.waiting.len(), 1);
    assert_eq!(sent.waiting[0].name, "notes/map.png");
    assert!(sent.waiting[0].why.is_some());
    assert_eq!(newest(&shelf, "red").unwrap().len(), 3);
    // The words themselves have to be there.
    let book = out.files.iter_mut().find(|f| f.own.is_some());
    book.unwrap().what = What::File(dir.path().join("gone"));
    let sent = send(&shelf, &out, &mut Marks::default(), &mut || true);
    assert!(matches!(sent, Err(Trouble::Here(_))), "{sent:?}");
}

#[test]
fn a_file_is_read_again_only_when_it_changed() {
    let shelf = StandIn::default();
    let dir = tempfile::tempdir().unwrap();
    let out = outgoing(dir.path(), &lamp(), "red", 1);
    // Old enough to tell a change by its time.
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    let age = |path: &Path, time| {
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    };
    let paths: Vec<_> = fs::read_dir(dir.path()).unwrap().collect();
    let paths: Vec<_> = paths.into_iter().map(|e| e.unwrap().path()).collect();
    paths.iter().for_each(|path| age(path, old));
    let mut marks = Marks::default();
    let first = send(&shelf, &out, &mut marks, &mut || true).unwrap();
    // The same files: the marks are still good.
    let pages = paths.iter().find(|p| fs::read(p).unwrap() == b"pages");
    let sent = send(&shelf, &out, &mut marks, &mut || true).unwrap();
    assert_eq!((sent.number, sent.uploaded), (first.number, 0));
    // A replacement can keep both length and time.
    fs::rename(pages.unwrap(), dir.path().join("before")).unwrap();
    fs::write(pages.unwrap(), "PAGES").unwrap();
    age(pages.unwrap(), old);
    let sent = send(&shelf, &out, &mut marks, &mut || true).unwrap();
    assert_eq!((sent.number, sent.uploaded), (first.number + 1, 1));
    // A new time: it's read.
    let first = sent;
    fs::write(pages.unwrap(), "Pages").unwrap();
    age(pages.unwrap(), old + std::time::Duration::from_secs(5));
    let sent = send(&shelf, &out, &mut marks, &mut || true).unwrap();
    assert_eq!((sent.number, sent.uploaded), (first.number + 1, 1));
    // One that changed a moment ago is always read.
    fs::write(pages.unwrap(), "pAges").unwrap();
    let sent = send(&shelf, &out, &mut marks, &mut || true).unwrap();
    fs::write(pages.unwrap(), "paGes").unwrap();
    let again = send(&shelf, &out, &mut marks, &mut || true).unwrap();
    assert_eq!((sent.uploaded, again.uploaded), (1, 1));
}

#[test]
fn devices_and_other_peoples_files_are_left_alone() {
    let shelf = StandIn::default();
    let own = "projects/the-lamp/red/my own.txt";
    let mut mine = vec![own.to_string()];
    mine.push("projects/the-lamp/files/holiday.png".into());
    mine.push("projects/the-lamp/readme".into());
    mine.push("projects/another/red/book.wros".into());
    for at in &mine {
        let bytes = vec![b"mine".to_vec()];
        shelf.files.borrow_mut().insert(at.clone(), bytes);
    }
    copy(&shelf, &lamp(), "red", 1);
    copy(&shelf, &lamp(), "blue", 2);
    for n in 3..6 {
        let words = format!("Only words, {n}.");
        copy(&shelf, &files(&[(BOOK, &words)]), "red", n);
    }
    assert_eq!(newest(&shelf, "blue").unwrap(), lamp());
    let names = shelf.names();
    assert!(mine.iter().all(|at| names.contains(at)), "{names:?}");
}

/// Two laptops have the same project, and both make copies. While one is still
/// sending, the other finishes and tidies up.
#[test]
fn a_laptop_doesnt_delete_what_another_one_is_just_sending() {
    let shelf = StandIn::default();
    let dir = tempfile::tempdir().unwrap();
    let out = outgoing(dir.path(), &lamp(), "blue", 1);
    let mut asked = 0;
    let sent = send(&shelf, &out, &mut Marks::default(), &mut || {
        asked += 1;
        if asked == 2 {
            copy(&shelf, &files(&[(BOOK, "Wren slept.")]), "red", 2);
        }
        true
    })
    .unwrap();
    assert!(asked > 1 && sent.waiting.is_empty());
    let found = look(&shelf).unwrap().found;
    let blue = found.iter().find(|f| f.manifest.device.id == "blue");
    assert_eq!(blue.unwrap().missing, Vec::<String>::new());
}

/// The other way round: this one tidies up, and the other copy needs a file
/// that was there already.
#[test]
fn a_laptop_doesnt_delete_what_another_ones_new_copy_needs() {
    let shelf = StandIn::default();
    copy(&shelf, &files(&[("map.png", "a map")]), "red", 1);
    copy(&shelf, &files(&[("map.png", "a better map")]), "red", 2);
    let dir = tempfile::tempdir().unwrap();
    let out = outgoing(dir.path(), &files(&[("map.png", "the best map")]), "red", 3);
    let mut asked = false;
    send(&shelf, &out, &mut Marks::default(), &mut || {
        if !std::mem::replace(&mut asked, true) {
            copy(&shelf, &files(&[("map.png", "a map")]), "blue", 2);
        }
        true
    })
    .unwrap();
    assert!(asked);
    let found = look(&shelf).unwrap().found;
    let blue = found.iter().find(|f| f.manifest.device.id == "blue");
    assert_eq!(blue.unwrap().missing, Vec::<String>::new());
}

#[test]
fn a_copy_from_before_the_past_was_forgotten_goes() {
    let shelf = StandIn::default();
    copy(&shelf, &files(&[(BOOK, "Quillon.")]), "red", 1);
    let dir = tempfile::tempdir().unwrap();
    let mut out = outgoing(dir.path(), &lamp(), "red", 2);
    out.book = 1;
    let sent = send(&shelf, &out, &mut Marks::default(), &mut || true).unwrap();
    assert_eq!(sent.untidy, None);
    let files = shelf.files.borrow();
    let has = |b: &Vec<u8>| String::from_utf8_lossy(b).contains("Quillon");
    assert!(!files.values().flatten().any(has));
    drop(files);
    assert_eq!(newest(&shelf, "red").unwrap(), lamp());
}

#[test]
fn stopping_a_restore_leaves_what_was_there() {
    let shelf = StandIn::default();
    copy(&shelf, &lamp(), "red", 1);
    let one = look(&shelf).unwrap().found.remove(0).manifest;
    let dir = tempfile::tempdir().unwrap();
    let mut left = 2;
    let got = fetch(&shelf, &one, &dir.path().join("new"), &mut |_| {
        left -= 1;
        left > 0
    });
    assert_eq!(got, Err(Trouble::Stopped));
    // Never into a folder that has something already.
    fs::write(dir.path().join("mine"), "mine").unwrap();
    assert!(fetch(&shelf, &one, dir.path(), &mut |_| true).is_err());
    assert_eq!(fs::read(dir.path().join("mine")).unwrap(), b"mine");
    // Offline halfway is no damage.
    shelf.break_at(2, Break::Before(Trouble::Offline));
    let got = fetch(&shelf, &one, &dir.path().join("two"), &mut |_| true);
    assert_eq!(got, Err(Trouble::Offline));
}

#[test]
fn a_device_keeps_its_id() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let one = Device::here(&data, "Desk").unwrap();
    assert_eq!(Device::here(&data, "Another name").unwrap(), one);
    assert_eq!(one.id.len(), 32);
    let other = Device::here(&dir.path().join("other"), "Desk").unwrap();
    assert_ne!(other.id, one.id);
}

#[test]
fn the_first_line_says_that_it_isnt_encrypted() {
    let shelf = StandIn::default();
    explain(&shelf).unwrap();
    let text = shelf.files.borrow()["Read me.txt"][0].clone();
    let text = String::from_utf8(text).unwrap();
    assert!(text.contains("aren't encrypted"), "{text}");
}

struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % n as u64) as usize
    }
}

/// Play this many, or `WROS_COPY_RUNS`. `WROS_COPY_FROM` leaves out so many of
/// the first ones.
fn rounds(few: u64, play: fn(u64)) {
    use std::sync::atomic::{AtomicU64, Ordering};
    let number = |name: &str| std::env::var(name).ok()?.parse().ok();
    let runs = number("WROS_COPY_RUNS").unwrap_or(few);
    let next = AtomicU64::new(number("WROS_COPY_FROM").unwrap_or(0));
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                loop {
                    let seed = next.fetch_add(1, Ordering::Relaxed);
                    if seed >= runs {
                        return;
                    }
                    play(seed);
                }
            });
        }
    });
}

/// Weeks of writing on up to three devices, with a place that is slow to say
/// what it has and breaks off. At any time the newest copy of each device is
/// one of the states it sent, and no older than the last that went well.
#[test]
fn random_weeks_never_lose_a_copy() {
    rounds(60, |seed| weeks(seed, false));
}

/// The same with clocks that are a day early or late, and get put right.
#[test]
fn random_weeks_with_wrong_clocks_never_lose_a_copy() {
    rounds(60, |seed| weeks(seed, true));
}

/// A laptop's clock was a day ahead, and then somebody put it right.
#[test]
fn after_a_wrong_clock_the_newest_copy_still_comes_first() {
    let shelf = StandIn::default();
    let dir = tempfile::tempdir().unwrap();
    for (day, project) in [("26", lamp()), ("25", lamp_later())] {
        let mut out = outgoing(dir.path(), &project, "red", 1);
        out.time = format!("2026-12-{day}T10:00:00Z");
        send(&shelf, &out, &mut Marks::default(), &mut || true).unwrap();
    }
    assert_eq!(newest(&shelf, "red").unwrap(), lamp_later());
}

/// The one this device made last, whatever its clock said.
fn newest_by_number(shelf: &StandIn, from: &str) -> Option<Files> {
    let mut all = look(shelf).unwrap().found;
    all.retain(|f| f.manifest.device.id == from && f.missing.is_empty());
    all.sort_by_key(|f| std::cmp::Reverse(f.manifest.number));
    all.iter().find_map(|f| {
        let (files, bad) = bring(shelf, &f.manifest);
        bad.is_empty().then_some(files)
    })
}

fn weeks(seed: u64, clocks: bool) {
    let mut dice = Dice(seed);
    let shelf = StandIn::default();
    shelf.sums.set(seed.is_multiple_of(2));
    shelf.slow.set(seed.is_multiple_of(3));
    let devices = ["red", "blue", "green"];
    // For each device: what it has, all it tried to send, and the last
    // that went well.
    let mut have: Vec<(Files, Vec<Files>, usize, u64)> =
        vec![(lamp(), Vec::new(), 0, 0); 1 + dice.below(3)];
    let mut days = [0; 3];
    for time in 1..40 {
        let who = dice.below(have.len());
        let (project, tried, good, last) = &mut have[who];
        for _ in 0..1 + dice.below(3) {
            let at = format!("notes/{}.png", dice.below(5));
            match dice.below(4) {
                0 => drop(project.remove(&at)),
                // The same few pictures, on every device.
                1 | 2 => drop(project.insert(at, vec![b'x'; dice.below(4)])),
                _ => {
                    let words = format!("Words of {who} at {time}.");
                    project.insert(BOOK.into(), words.into_bytes());
                }
            }
        }
        tried.push(project.clone());
        if dice.below(2) == 0 {
            let how = [Break::Before, Break::After][dice.below(2)];
            shelf.break_at(1 + dice.below(12), how(Trouble::Offline));
        }
        let dir = tempfile::tempdir().unwrap();
        let mut out = outgoing(dir.path(), project, devices[who], time);
        out.last = *last;
        if clocks {
            if dice.below(6) == 0 {
                days[who] = dice.below(3);
            }
            let day = format!("2026-12-{}T", 24 + days[who]);
            out.time = out.time.replace("2026-12-25T", &day);
        }
        match send(&shelf, &out, &mut Marks::default(), &mut || true) {
            Ok(sent) => (*good, *last) = (tried.len(), sent.number),
            Err(e) => assert_eq!(e, Trouble::Offline),
        }
        shelf.mend();
        // Twice, for a place that is slow.
        look(&shelf).unwrap();
        for (device, (_, tried, good, _)) in devices.iter().zip(&have) {
            let now = if clocks {
                newest_by_number(&shelf, device)
            } else {
                newest(&shelf, device)
            };
            let Some(now) = now else {
                assert_eq!(*good, 0, "seed {seed}, {time}: {device} has no copy");
                continue;
            };
            let since = &tried[good.saturating_sub(1)..];
            assert!(
                since.contains(&now),
                "seed {seed}, {time}: {device}: {now:?}"
            );
        }
    }
}

#[test]
fn a_good_file_goes_only_after_the_new_one_is_there() {
    for n in 1.. {
        let shelf = StandIn::default();
        shelf.sums.set(true);
        copy(&shelf, &lamp(), "red", 1);
        // Drive has a second file with the name of the words, and it's wrong.
        let name = shelf.names().into_iter().find(|n| n.contains("/book-"));
        let bad = b"Wren lit the damp.".to_vec();
        let mut files = shelf.files.borrow_mut();
        files.get_mut(&name.unwrap()).unwrap().push(bad);
        drop(files);
        shelf.break_at(n, Break::Before(Trouble::Offline));
        let _ = try_copy(&shelf, &lamp(), "red", 2);
        if !shelf.mend() {
            assert!(n > 3, "only {} requests", n - 1);
            break;
        }
        assert_eq!(newest(&shelf, "red"), Some(lamp()), "request {n}");
    }
}

#[test]
fn a_list_that_is_bigger_than_drive_said_is_refused() {
    let shelf = StandIn::default();
    copy(&shelf, &lamp(), "red", 1);
    let mut huge = list_of(&shelf);
    huge["title"] = "x".repeat(33 * 1024 * 1024).into();
    plant(&shelf, "red", 2, &huge);
    // Two files with one name: Drive tells the size of one, and sends the other.
    let name = shelf.names().into_iter().rfind(|n| n.contains("/copy-"));
    let mut files = shelf.files.borrow_mut();
    files.get_mut(&name.unwrap()).unwrap().push(b"{}".to_vec());
    drop(files);
    let all = look(&shelf).unwrap();
    assert_eq!(all.found.len(), 1);
    assert!(matches!(&all.refused[..], [(_, Trouble::Damaged(_))]));
}

#[test]
fn r2_a_manifest_must_fit_before_publication() {
    let shelf = StandIn::default();
    let dir = tempfile::tempdir().unwrap();
    let mut out = outgoing(dir.path(), &lamp(), "red", 1);
    out.title = "x".repeat(32 * 1024 * 1024);
    assert!(send(&shelf, &out, &mut Marks::default(), &mut || true).is_err());
    assert!(look(&shelf).unwrap().refused.is_empty());
}

#[test]
fn r2_a_changed_requirement_checks_the_cached_file() {
    let shelf = StandIn::default();
    let dir = tempfile::tempdir().unwrap();
    let mut out = outgoing(dir.path(), &lamp(), "red", 1);
    let mut marks = Marks::default();
    let n = out
        .files
        .iter()
        .position(|f| f.name == "notes/map.png")
        .unwrap();
    let What::File(path) = &out.files[n].what else {
        unreachable!()
    };
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH)
        .unwrap();
    send(&shelf, &out, &mut marks, &mut || true).unwrap();
    out.files[n].must = Some(("a".repeat(64), None));
    let sent = send(&shelf, &out, &mut marks, &mut || true).unwrap();
    assert_eq!(sent.waiting.len(), 1);
}

#[test]
fn r4_restore_uses_the_sound_duplicate() {
    let shelf = StandIn::default();
    copy(&shelf, &lamp(), "red", 1);
    let one = look(&shelf).unwrap().found.remove(0).manifest;
    let book = one.files.iter().find(|f| f.name == BOOK).unwrap();
    let at = format!("projects/the-lamp/{}", book.at);
    shelf
        .files
        .borrow_mut()
        .get_mut(&at)
        .unwrap()
        .insert(0, vec![0; book.size as usize]);
    assert_eq!(bring(&shelf, &one).0, lamp());
}

#[test]
fn r2_a_duplicate_does_not_hide_a_good_file() {
    let shelf = StandIn::default();
    copy(&shelf, &lamp(), "red", 1);
    let one = look(&shelf).unwrap().found.remove(0).manifest;
    let book = one.files.iter().find(|f| f.name == BOOK).unwrap();
    let at = format!("projects/the-lamp/{}", book.at);
    shelf
        .files
        .borrow_mut()
        .get_mut(&at)
        .unwrap()
        .push(Vec::new());
    assert!(look(&shelf).unwrap().found[0].missing.is_empty());
    assert_eq!(bring(&shelf, &one).0, lamp());
}

/// Drive can hold two files with the name of a copy's list. Its listing says
/// which is the good one.
#[test]
fn a_broken_double_of_a_list_does_not_hide_its_copy() {
    for broken in [Vec::new(), b"{}".to_vec()] {
        for first in [true, false] {
            let shelf = StandIn::default();
            shelf.sums.set(true);
            copy(&shelf, &lamp(), "red", 1);
            let is_list = |name: &String| name.contains("/red/copy-");
            let at = shelf.names().into_iter().find(is_list).unwrap();
            let place = usize::from(!first);
            (shelf.files.borrow_mut().get_mut(&at).unwrap()).insert(place, broken.clone());
            let looked = look(&shelf).unwrap();
            assert!(looked.refused.is_empty(), "{first}: {:?}", looked.refused);
            assert_eq!(bring(&shelf, &looked.found[0].manifest).0, lamp());
            // The next copy from this laptop reads it too.
            copy(&shelf, &lamp_later(), "red", 2);
            let newest = look(&shelf).unwrap().found.remove(0).manifest;
            assert_eq!(bring(&shelf, &newest).0, lamp_later());
        }
    }
}

/// The listing doesn't always say checksums. The list's name has the beginning
/// of its own.
#[test]
fn a_broken_double_is_told_from_the_list_without_checksums() {
    for broken in ["empty", "other", "same size", "too big"] {
        for first in [true, false] {
            let shelf = StandIn::default();
            copy(&shelf, &lamp(), "red", 1);
            let is_list = |name: &String| name.contains("/red/copy-");
            let at = shelf.names().into_iter().find(is_list).unwrap();
            let good = shelf.files.borrow()[&at][0].clone();
            let double = match broken {
                "empty" => Vec::new(),
                "other" => b"{}".to_vec(),
                "same size" => vec![b' '; good.len()],
                _ => vec![b' '; crate::manifest::MOST as usize + 1],
            };
            let place = usize::from(!first);
            (shelf.files.borrow_mut().get_mut(&at).unwrap()).insert(place, double);
            let looked = look(&shelf).unwrap();
            let refused = &looked.refused;
            assert!(refused.is_empty(), "{broken}, {first}: {refused:?}");
            assert_eq!(bring(&shelf, &looked.found[0].manifest).0, lamp());
        }
    }
}

/// A picture is damaged, and the next copy sends it again. Then the copy before
/// is whole too, and it stays.
#[test]
fn a_file_sent_again_makes_the_copy_before_whole() {
    for sums in [true, false] {
        let shelf = StandIn::default();
        shelf.sums.set(sums);
        let with = |words: &str| files(&[(BOOK, words), ("map.png", "a map")]);
        copy(&shelf, &files(&[(BOOK, "One.")]), "red", 1);
        copy(&shelf, &with("Two."), "red", 2);
        let picture = format!(
            "projects/the-lamp/files/{}",
            Mark::of_bytes(b"a map").sha256
        );
        let mut damaged = b"a map".to_vec();
        damaged[0] ^= 1;
        shelf.files.borrow_mut().insert(picture, vec![damaged]);
        // The first copy has no picture, so it's whole either way.
        copy(&shelf, &with("Three."), "red", 3);
        let found = look(&shelf).unwrap().found;
        let mut numbers: Vec<_> = found.iter().map(|c| c.manifest.number).collect();
        numbers.sort();
        assert_eq!(numbers, [2, 3], "{sums}");
    }
}

#[test]
fn r2_docs_partial_copies_keep_the_last_complete_one_and_the_one_before() {
    let shelf = StandIn::default();
    copy(&shelf, &lamp(), "red", 1);
    let dir = tempfile::tempdir().unwrap();
    for time in 2..=4 {
        let mut out = outgoing(dir.path(), &lamp_later(), "red", time);
        out.title = format!("Lamp {time}");
        let map = out.files.iter_mut().find(|f| f.name == "notes/map.png");
        map.unwrap().what = What::File(dir.path().join("gone"));
        let sent = send(&shelf, &out, &mut Marks::default(), &mut || true).unwrap();
        assert_eq!(sent.waiting.len(), 1);
        assert_eq!(sent.number, time as u64);
    }
    let copies = look(&shelf).unwrap().found;
    let numbers: Vec<_> = copies.iter().map(|c| c.manifest.number).collect();
    assert_eq!(numbers, [4, 3, 1]);
    let book = |at: usize| bring(&shelf, &copies[at].manifest).0[BOOK].clone();
    assert_eq!(book(1), lamp_later()[BOOK], "the words of an hour ago");
    let complete = copies
        .iter()
        .find(|c| c.manifest.waiting.is_empty())
        .unwrap();
    assert_eq!(bring(&shelf, &complete.manifest).0, lamp());
}

#[test]
fn r3_a_list_cannot_overflow_its_total() {
    let shelf = StandIn::default();
    copy(&shelf, &lamp(), "red", 1);
    let mut one = look(&shelf).unwrap().found.remove(0).manifest;
    one.files[0].size = u64::MAX;
    let bytes = serde_json::to_vec(&one).unwrap();
    assert!(Manifest::read(&bytes, "projects/the-lamp", "red").is_err());
    assert_eq!(one.size(), u64::MAX);
}

#[test]
fn r3_an_older_generation_never_goes_up() {
    let shelf = StandIn::default();
    let dir = tempfile::tempdir().unwrap();
    let mut out = outgoing(dir.path(), &lamp(), "red", 1);
    out.book = 1;
    send(&shelf, &out, &mut Marks::default(), &mut || true).unwrap();
    let before = shelf.files.borrow().clone();
    assert!(try_copy(&shelf, &lamp_later(), "red", 2).is_err());
    assert_eq!(*shelf.files.borrow(), before);
}

#[test]
fn r3_a_partial_copy_keeps_a_fallback_with_files() {
    let shelf = StandIn::default();
    copy(&shelf, &lamp(), "red", 1);
    copy(&shelf, &lamp_later(), "red", 2);
    let latest = look(&shelf).unwrap().found.remove(0).manifest;
    let book = latest.files.iter().find(|f| f.name == BOOK).unwrap();
    shelf
        .files
        .borrow_mut()
        .remove(&format!("projects/the-lamp/{}", book.at));
    let dir = tempfile::tempdir().unwrap();
    let mut out = outgoing(dir.path(), &lamp_later(), "red", 3);
    for f in &mut out.files {
        if f.name == BOOK {
            fs::write(dir.path().join("third"), "Dawn").unwrap();
            f.what = What::File(dir.path().join("third"));
        } else if f.name == "notes/map.png" {
            f.what = What::File(dir.path().join("gone"));
        }
    }
    let sent = send(&shelf, &out, &mut Marks::default(), &mut || true).unwrap();
    assert_eq!(sent.waiting.len(), 1);
    let copies = look(&shelf).unwrap().found;
    let first = copies.iter().find(|c| c.manifest.number == 1).unwrap();
    assert_eq!(bring(&shelf, &first.manifest).0, lamp());
}

#[test]
fn r5_complete_copy_keeps_a_complete_fallback() {
    for next_generation in [false, true] {
        let shelf = StandIn::default();
        copy(&shelf, &lamp(), "red", 1);
        let dir = tempfile::tempdir().unwrap();
        let mut out = outgoing(dir.path(), &lamp_later(), "red", 2);
        out.files.iter_mut().find(|f| f.own.is_none()).unwrap().what =
            What::File(dir.path().join("missing"));
        let sent = send(&shelf, &out, &mut Marks::default(), &mut || true).unwrap();
        assert_eq!(sent.waiting.len(), 1);
        let mut out = outgoing(dir.path(), &lamp_later(), "red", 3);
        out.book = u64::from(next_generation);
        let sent = send(&shelf, &out, &mut Marks::default(), &mut || true).unwrap();
        assert!(sent.waiting.is_empty());
        assert!(sent.untidy.is_none());
        let copies = look(&shelf).unwrap().found;
        assert_eq!(copies[0].manifest.number, 3);
        if next_generation {
            assert_eq!(copies.len(), 1, "forgotten words must not stay");
        } else {
            assert_eq!(copies[1].manifest.number, 2);
            assert_eq!(copies[2].manifest.number, 1);
            assert_eq!(bring(&shelf, &copies[2].manifest), (lamp(), Vec::new()));
        }
    }
}

#[test]
fn r5_a_pack_uses_its_current_member_names() {
    let shelf = StandIn::default();
    let dir = tempfile::tempdir().unwrap();
    let mut out = outgoing(dir.path(), &files(&[(BOOK, "Dawn.")]), "red", 1);
    let path = dir.path().join("place.json");
    fs::write(&path, "{}").unwrap();
    fs::File::open(&path)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(60))
        .unwrap();
    out.files.push(Source {
        name: "places.zip".into(),
        what: What::Pack {
            members: vec![PackMember {
                name: "first/place.json".into(),
                root: dir.path().to_path_buf(),
                relative: "place.json".into(),
            }],
            limit: Some(1024 * 1024),
        },
        own: None,
        must: None,
    });
    let mut marks = Marks::default();
    send(&shelf, &out, &mut marks, &mut || true).unwrap();
    let What::Pack { members, .. } = &mut out.files[1].what else {
        unreachable!();
    };
    members[0].name = "second/place.json".into();
    send(&shelf, &out, &mut marks, &mut || true).unwrap();
    let current = look(&shelf).unwrap().found.remove(0).manifest;
    let (got, bad) = bring(&shelf, &current);
    assert!(bad.is_empty());
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&got["places.zip"])).unwrap();
    assert_eq!(
        zip.by_index(0).unwrap().name().unwrap(),
        "second/place.json"
    );
}

#[test]
fn r3_a_renamed_project_shows_the_latest_copy_first() {
    let shelf = StandIn::default();
    copy(&shelf, &lamp(), "red", 1);
    let dir = tempfile::tempdir().unwrap();
    let mut out = outgoing(dir.path(), &lamp_later(), "red", 2);
    out.title = "Winter".into();
    send(&shelf, &out, &mut Marks::default(), &mut || true).unwrap();
    assert_eq!(look(&shelf).unwrap().found[0].manifest.number, 2);
}

#[test]
fn r5_a_damaged_device_record_is_never_replaced() {
    let data = tempfile::tempdir().unwrap();
    let file = data.path().join("copy-device.json");
    for contents in ["unfinished", r#"{"id":"","name":"Desk"}"#] {
        fs::write(&file, contents).unwrap();
        assert!(Device::here(data.path(), "Desk").is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), contents);
        assert!(Device::existing(data.path()).is_err());
    }
}

#[test]
fn r5_concurrent_first_copies_use_the_one_retained_device() {
    let data = tempfile::tempdir().unwrap();
    let gate = std::sync::Barrier::new(16);
    let ids = std::thread::scope(|scope| {
        let work: Vec<_> = (0..16)
            .map(|_| {
                scope.spawn(|| {
                    gate.wait();
                    Device::here(data.path(), "Desk").unwrap()
                })
            })
            .collect();
        work.into_iter()
            .map(|worker| worker.join().unwrap())
            .collect::<Vec<_>>()
    });
    let saved = Device::existing(data.path()).unwrap();
    assert!(ids.iter().all(|id| id == &saved));
}

#[test]
fn r7_fetch_checks_even_a_manifest_built_by_the_caller() {
    let shelf = StandIn::default();
    copy(&shelf, &lamp(), "red", 1);
    let mut one = look(&shelf).unwrap().found.remove(0).manifest;
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside");
    for name in ["../outside", outside.to_str().unwrap()] {
        one.files[0].name = name.into();
        let got = fetch(&shelf, &one, &dir.path().join("new"), &mut |_| true);
        assert!(matches!(got, Err(Trouble::Damaged(_))));
        assert!(!outside.exists());
    }
}

#[test]
fn r7_replaced_files_invalidate_loose_and_packed_marks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("leaf");
    let put = |words| {
        fs::write(&path, words).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH)
            .unwrap();
    };
    put("Rain.");
    let pack = What::Pack {
        members: vec![PackMember {
            name: "leaf".into(),
            root: dir.path().into(),
            relative: "leaf".into(),
        }],
        limit: None,
    };
    let mut marks = Marks::default();
    let sources = [What::File(path.clone()), pack].map(|what| Source {
        name: if matches!(what, What::File(_)) {
            "leaf".into()
        } else {
            "pack".into()
        },
        what,
        own: None,
        must: None,
    });
    for source in &sources {
        marks.ready(source, dir.path()).unwrap();
        assert!(marks.known(source).is_some());
    }
    fs::rename(&path, dir.path().join("before")).unwrap();
    put("Wind.");
    for source in &sources {
        assert!(marks.known(source).is_none());
    }
}
