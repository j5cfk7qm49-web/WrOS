#![cfg(test)]
//! Three laptops move one paragraph and its scene, and the writer answers "both". The
//! paragraph is on both sides of the question, and in no text afterwards.
//!
//! Copy to `crates/grimoire-book/tests/` and run
//! `cargo test -p grimoire-book --locked --test both_keeps_what_both_had`.

use grimoire_book::working::{Folder, Page, Working};
use grimoire_book::{Book, Judged, Pick, Trial};

const MOVED: &str = "The last boat had no name on it at all.";

fn page(file: &str, typst: String) -> Page {
    let mut out = Page {
        typst,
        ..Page::default()
    };
    out.details.file = file.into();
    out
}

fn first() -> Working {
    let scene = |n: usize| {
        let words = ["quiet", "narrow", "cold"]
            .map(|w| format!("Scene {n} is a {w} one, and long enough."));
        page(&format!("0{n}-Scene.md"), words.join("\n\n"))
    };
    let mut out = Working::default();
    for c in 1..=3 {
        out.folders.push(Folder {
            place: format!("manuscript/0{c}-Chapter"),
            scenes: vec![scene(c * 2 - 1), scene(c * 2)],
        });
    }
    out.folders[2].scenes[1]
        .typst
        .push_str(&format!("\n\n{MOVED}"));
    out
}

fn asked(book: &Book, file: &[u8]) -> Trial {
    match book.judge(file).unwrap() {
        Judged::Asks(trial) => trial,
        _ => panic!("not asked"),
    }
}

fn answer(book: &mut Book, file: &[u8], pick: Pick) {
    let trial = asked(book, file);
    assert!(book.answer_with(&trial, pick).unwrap());
}

/// How often the paragraph is there when everything was answered.
fn there_after_both() -> usize {
    let mut start = Book::new();
    start.take_in(&first(), true).unwrap();
    let file = start.bytes().unwrap();
    let [mut zero, mut one, mut two] = [(); 3].map(|()| Book::read(&file).unwrap());

    // The second laptop moves the scene to the first chapter.
    let mut w = one.working();
    let scene = w.folders[2].scenes.remove(1);
    w.folders[0].scenes.push(scene);
    one.take_in(&w, true).unwrap();
    let from_one = one.bytes().unwrap();
    // The third takes a word out of that scene.
    let mut w = two.working();
    let scene = &mut w.folders[2].scenes[1];
    scene.typst = scene.typst.replacen("quiet ", "", 1);
    two.take_in(&w, true).unwrap();
    let from_two = two.bytes().unwrap();
    // The first carries its last paragraph to the second chapter.
    let mut w = zero.working();
    let scene = &mut w.folders[2].scenes[1];
    scene.typst = scene.typst.replace(&format!("\n\n{MOVED}"), "");
    w.folders[1].scenes[1]
        .typst
        .push_str(&format!("\n\n{MOVED}"));
    zero.take_in(&w, true).unwrap();
    let from_zero = zero.bytes().unwrap();

    answer(&mut one, &from_two, Pick::Mine);
    answer(&mut one, &from_zero, Pick::Theirs);
    answer(&mut two, &from_one, Pick::Theirs);
    answer(&mut two, &from_zero, Pick::Both);
    let last = one.bytes().unwrap();
    let trial = asked(&two, &last);
    let holds = |s: &grimoire_book::State| {
        s.texts
            .values()
            .filter(|t| !t.gone)
            .map(|t| t.typst.matches(MOVED).count())
            .sum::<usize>()
    };
    assert!(
        holds(&trial.mine) > 0 && holds(&trial.theirs) > 0,
        "both have it"
    );
    assert!(two.answer_with(&trial, Pick::Both).unwrap());
    holds(&two.state())
}

#[test]
fn both_keeps_what_both_had() {
    // The IDs are random, and some of them go well.
    let gone = (0..40).filter(|_| there_after_both() == 0).count();
    assert_eq!(gone, 0, "the paragraph was gone in {gone} of 40 tries");
}
