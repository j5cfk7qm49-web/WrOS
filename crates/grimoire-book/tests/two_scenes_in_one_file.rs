#![cfg(test)]
//! Two laptops, two answers of "both". Two pieces of a chapter want the same file, so the
//! project's folder gets only one of them.
//!
//! Copy to `crates/grimoire-book/tests/` and run
//! `cargo test -p grimoire-book --locked --test two_scenes_in_one_file`.

use grimoire_book::working::{Folder, Page, Working};
use grimoire_book::{Book, Judged, Pick};
use std::collections::BTreeSet;

fn page(file: &str, first: usize) -> Page {
    let words = [0, 1, 2].map(|i| format!("b{0}x0 b{0}x1 b{0}x2 b{0}x3", first + i));
    let mut out = Page {
        typst: words.join("\n\n"),
        ..Page::default()
    };
    out.details.file = file.into();
    out
}

fn first() -> Working {
    let folder = |c: usize| Folder {
        place: format!("manuscript/0{c}-Chapter"),
        scenes: vec![page("01-One.md", c * 6 - 5), page("02-Two.md", c * 6 - 2)],
    };
    Working {
        folders: (1..=3).map(folder).collect(),
        ..Working::default()
    }
}

fn change(book: &mut Book, how: impl FnOnce(&mut Working)) {
    let mut w = book.working();
    how(&mut w);
    for f in &mut w.folders {
        f.scenes.sort_by(|a, b| a.details.file.cmp(&b.details.file));
    }
    book.take_in(&w, true).unwrap();
}

fn both(book: &mut Book, file: &[u8]) {
    match book.judge(file).unwrap() {
        Judged::Asks(trial) => assert!(book.answer_with(&trial, Pick::Both).unwrap()),
        _ => panic!("not asked"),
    }
}

fn move_scene(w: &mut Working, from: usize, scene: usize, to: usize, name: &str) {
    let mut one = w.folders[from].scenes.remove(scene);
    one.details.file = name.into();
    w.folders[to].scenes.push(one);
}

#[test]
fn the_folder_gets_every_word_of_the_book() {
    let mut start = Book::new();
    start.take_in(&first(), true).unwrap();
    let file = start.bytes().unwrap();
    let [mut zero, mut one] = [(); 2].map(|()| Book::read(&file).unwrap());

    change(&mut one, |w| move_scene(w, 1, 1, 2, "00-Moved.md"));
    change(&mut zero, |w| move_scene(w, 2, 0, 1, "00-Moved.md"));
    change(&mut zero, |w| {
        // A paragraph of the scene that moved goes back to the third chapter.
        let from = &mut w.folders[1].scenes[0].typst;
        *from = from.replace("\n\nb14x0 b14x1 b14x2 b14x3", "");
        w.folders[2].scenes[0]
            .typst
            .push_str("\n\nb14x0 b14x1 b14x2 b14x3");
    });
    let early = zero.bytes().unwrap();
    change(&mut zero, |w| drop(w.folders.remove(0)));
    change(&mut zero, |w| drop(w.folders[1].scenes.remove(0)));
    let late = zero.bytes().unwrap();

    change(&mut one, |w| {
        let text = &mut w.folders[2].scenes[2].typst;
        *text = text.replace("\n\nb18x0", "\n\nnew one here\n\nb18x0");
    });
    change(&mut one, |w| move_scene(w, 2, 0, 1, "01-Back.md"));
    both(&mut one, &early);
    // A paragraph stands before the first scene now. It gets a file of its own, and
    // with the next word somebody types, a scene of its own.
    let mut typed = 0;
    change(&mut one, |w| {
        let found = w.folders.iter_mut().flat_map(|f| &mut f.scenes);
        for page in found.filter(|p| p.details.file.starts_with("99-Found")) {
            page.typst.push_str(" typed");
            typed += 1;
        }
    });
    assert!(typed > 0, "no scene of its own");
    both(&mut one, &late);

    let state = one.state();
    let texts = state.texts.values().filter(|t| !t.gone);
    let lines = texts
        .flat_map(|t| t.typst.lines())
        .filter(|l| !l.starts_with('#'));
    let book: BTreeSet<&str> = lines.flat_map(str::split_whitespace).collect();
    let working = one.working();
    let files = working.prose();
    let folder: BTreeSet<&str> = files
        .values()
        .flat_map(|p| p.typst.split_whitespace())
        .collect();
    let missing: Vec<_> = book.difference(&folder).collect();
    assert!(
        missing.is_empty(),
        "in the book and not in the folder: {missing:?}\n{:?}",
        files.keys()
    );
}
