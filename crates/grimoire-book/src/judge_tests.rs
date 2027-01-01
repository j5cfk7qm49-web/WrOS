use super::sim::{first_book, page};
use super::*;
use crate::Working;

fn two() -> (Book, Book) {
    let mut a = Book::new();
    a.take_in(&first_book(), true).unwrap();
    let b = Book::read(&a.bytes().unwrap()).unwrap();
    (a, b)
}

/// Change the folder of a book.
fn edit(b: &mut Book, f: impl FnOnce(&mut Working)) {
    let mut w = b.working();
    f(&mut w);
    b.take_in(&w, true).unwrap();
}

fn say(w: &mut Working, f: usize, s: usize, from: &str, to: &str) {
    let t = &mut w.folders[f].scenes[s].typst;
    assert!(t.contains(from), "{t}");
    *t = t.replace(from, to);
}

fn fits(a: &mut Book, b: &Book) {
    match a.judge(&b.bytes().unwrap()).unwrap() {
        Judged::Fits(t) => a.accept(t).unwrap(),
        Judged::Asks(t) => panic!("asked about {:?}", t.ask),
        Judged::Old => panic!("old"),
    }
}

fn asks(a: &Book, b: &Book) -> Trial {
    match a.judge(&b.bytes().unwrap()).unwrap() {
        Judged::Asks(t) => t,
        Judged::Fits(_) => panic!("took it without asking"),
        Judged::Old => panic!("old"),
    }
}

#[test]
fn different_paragraphs_of_one_scene_merge_without_a_question() {
    let (mut a, mut b) = two();
    edit(&mut a, |w| say(w, 0, 0, "b1x1", "mine"));
    edit(&mut b, |w| say(w, 0, 0, "b3x1", "theirs"));
    fits(&mut a, &b);
    let now = a.working();
    let t = &now.folders[0].scenes[0].typst;
    assert!(t.contains("mine") && t.contains("theirs"), "{t}");
    fits(&mut b, &a);
    assert_eq!(a.state(), b.state());
}

#[test]
fn the_same_correction_on_both_isnt_doubled() {
    let (mut a, mut b) = two();
    edit(&mut a, |w| say(w, 0, 0, "b1x1", "right"));
    edit(&mut b, |w| say(w, 0, 0, "b1x1", "right"));
    fits(&mut a, &b);
    let now = a.working();
    assert_eq!(now.folders[0].scenes[0].typst.matches("right").count(), 1);
    fits(&mut b, &a);
    assert_eq!(a.state(), b.state());
}

#[test]
fn a_renumbered_chapter_and_words_in_it_need_no_question() {
    let (mut a, mut b) = two();
    edit(&mut a, |w| w.folders[1].place = "manuscript/05-C2".into());
    edit(&mut b, |w| say(w, 1, 0, "b7x0", "new"));
    fits(&mut a, &b);
    let now = a.working();
    assert_eq!(now.folders[2].place, "manuscript/05-C2");
    assert!(now.folders[2].scenes[0].typst.starts_with("new"));
}

#[test]
fn a_new_page_of_the_same_name_on_both_steps_aside() {
    let (mut a, mut b) = two();
    let add = |w: &mut Working, words: &str| {
        w.pages
            .insert("notes/Lamp.md".into(), page("Lamp.md", words));
    };
    edit(&mut a, |w| add(w, "mine"));
    edit(&mut b, |w| add(w, "theirs"));
    fits(&mut a, &b);
    let now = a.working();
    let both = [&now.pages["notes/Lamp.md"], &now.pages["notes/Lamp-2.md"]];
    assert_ne!(both[0].typst, both[1].typst);
    fits(&mut b, &a);
    assert_eq!(a.state(), b.state());
}

/// The chapter or page in this place, and how many there are.
fn live(b: &Book, place: &str) -> (String, usize) {
    let s = b.state();
    let there = s.texts.iter().filter(|(_, t)| !t.gone && t.place == place);
    let ids: Vec<&String> = there.map(|(id, _)| id).collect();
    (ids.first().unwrap().to_string(), ids.len())
}

#[test]
fn what_both_put_back_is_one_text_again() {
    const PAGE: &str = "characters/Wren.md";
    const CHAPTER: &str = "manuscript/02-C2";
    let (mut a, mut b) = two();
    let was = a.working();
    let ids = [PAGE, CHAPTER].map(|at| live(&a, at).0);
    let texts = a.state().texts.len();
    edit(&mut a, |w| {
        w.pages.remove(PAGE);
        w.folders.remove(1);
    });
    fits(&mut b, &a);
    let back = |w: &mut Working, words: &str| {
        let mut wren = was.pages[PAGE].clone();
        wren.typst = format!("keeper lamp {words}");
        w.pages.insert(PAGE.into(), wren);
        w.folders.insert(1, was.folders[1].clone());
        say(w, 1, 0, "b7x1", words);
    };
    edit(&mut a, |w| back(w, "mine"));
    edit(&mut b, |w| back(w, "theirs"));
    let t = asks(&a, &b);
    assert!(a.answer_with(&t, Pick::Both).unwrap());
    fits(&mut b, &a);
    assert_eq!(a.state(), b.state());
    assert_eq!(a.state().texts.len(), texts);
    for (at, id) in [PAGE, CHAPTER].into_iter().zip(ids) {
        assert_eq!(live(&a, at), (id, 1), "{at}");
    }
    let now = a.working().words();
    for word in ["mine", "theirs"] {
        let n = now.iter().filter(|w| *w == word).count();
        assert_eq!(n, 2, "{word}: {now:?}");
    }
}

/// The book may change between the judging and the taking.
#[test]
fn what_was_changed_since_it_was_judged_stays() {
    let (mut a, mut b) = two();
    edit(&mut b, |w| say(w, 1, 0, "b7x0", "theirs"));
    let Judged::Fits(t) = a.judge(&b.bytes().unwrap()).unwrap() else {
        panic!("not a quiet change");
    };
    edit(&mut a, |w| w.folders[1].place = "manuscript/02-Mine".into());
    a.accept(t).unwrap();
    let now = a.working();
    assert_eq!(now.folders[1].place, "manuscript/02-Mine");
    assert!(now.folders[1].scenes[0].typst.starts_with("theirs"));
    // And what fitted then may need the writer now.
    edit(&mut b, |w| say(w, 0, 0, "b1x1", "theirs"));
    let Judged::Fits(t) = a.judge(&b.bytes().unwrap()).unwrap() else {
        panic!("not a quiet change");
    };
    edit(&mut a, |w| say(w, 0, 0, "b1x1", "mine"));
    assert!(a.accept(t).is_err());
    assert!(a.working().folders[0].scenes[0].typst.contains("mine"));
}

#[test]
fn settings_merge_by_line_and_ask_when_they_differ() {
    let (mut a, mut b) = two();
    let set = |w: &mut Working, t: &str| {
        w.files.insert("project.toml".into(), t.into());
    };
    edit(&mut a, |w| set(w, "title = 2\n\nauthor = 1\n"));
    edit(&mut b, |w| set(w, "title = 1\n\nauthor = 2\n"));
    fits(&mut a, &b);
    let now = a.state().files["project.toml"].clone();
    assert_eq!(now, "title = 2\n\nauthor = 2\n");
    fits(&mut b, &a);
    edit(&mut a, |w| set(w, "title = 3\n\nauthor = 2\n"));
    edit(&mut b, |w| set(w, "title = 4\n\nauthor = 2\n"));
    let t = asks(&a, &b);
    assert_eq!(t.ask, BTreeSet::from(["project.toml".to_string()]));
    assert!(a.answer_with(&t, Pick::Theirs).unwrap());
    let now = a.state().files["project.toml"].clone();
    assert_eq!(now, "title = 4\n\nauthor = 2\n");
    fits(&mut b, &a);
    assert_eq!(a.state(), b.state());
}

/// Typst that reaches past its paragraph can hide what the other one wrote.
#[test]
fn source_written_by_hand_always_asks() {
    let (mut a, mut b) = two();
    edit(&mut a, |w| {
        say(w, 0, 0, "b1x0 b1x1 b1x2 b1x3", "#let words = 1");
    });
    edit(&mut b, |w| say(w, 0, 0, "b3x1", "theirs"));
    assert_eq!(asks(&a, &b).ask.len(), 1);
}

#[test]
fn the_screen_is_shown_again_when_its_out_of_date() {
    let (mut a, mut b) = two();
    edit(&mut a, |w| say(w, 0, 0, "b1x1", "mine"));
    edit(&mut b, |w| say(w, 0, 0, "b1x1", "theirs"));
    let t = asks(&a, &b);
    edit(&mut a, |w| say(w, 0, 0, "b2x1", "later"));
    assert!(!a.answer_with(&t, Pick::Theirs).unwrap());
    assert!(a.working().folders[0].scenes[0].typst.contains("later"));
}

#[test]
fn a_draft_of_both_has_both_versions_of_a_paragraph() {
    let (mut a, mut b) = two();
    edit(&mut a, |w| say(w, 0, 0, "b1x1", "mine"));
    edit(&mut b, |w| {
        say(w, 0, 0, "b1x1", "theirs");
        say(w, 0, 1, "b6x3", "b6x3\n\nadded there");
    });
    let t = asks(&a, &b);
    assert!(a.answer_with(&t, Pick::Both).unwrap());
    let now = a.working();
    let scenes = &now.folders[0].scenes;
    let first = "b1x0 mine b1x2 b1x3\n\nb1x0 theirs b1x2 b1x3\n\nb2x0";
    assert!(scenes[0].typst.starts_with(first), "{scenes:?}");
    assert!(scenes[1].typst.ends_with("b6x3\n\nadded there"));
}

#[test]
fn another_project_is_never_merged() {
    let ((a, _), (b, _)) = (two(), two());
    assert!(a.judge(&b.bytes().unwrap()).is_err());
}

/// The forgotten words are nowhere in the new book.
#[test]
fn nothing_of_the_past_is_in_a_book_that_forgot() {
    let (mut a, _) = two();
    edit(&mut a, |w| say(w, 0, 0, "b1x1", "secretword"));
    edit(&mut a, |w| say(w, 0, 0, "secretword", "plain"));
    edit(&mut a, |w| {
        w.folders.remove(1);
    });
    let new = a.without_past().unwrap();
    // Not packed, so that the words can be looked for.
    let all = |b: &Book| {
        let to = b.version();
        let json = b.doc.try_export_json_updates(&VersionVector::new(), &to);
        let json = json.unwrap();
        serde_json::to_string(&json).unwrap()
    };
    let (old, now) = (all(&a), all(&new));
    assert!(old.contains("secretword") && old.contains("b7x0"));
    assert!(!now.contains("secretword") && !now.contains("b7x0"));
    assert_eq!(new.working(), a.working());
}

/// Sources are told apart by their keys, wherever they stand in the list.
#[test]
fn sources_added_on_both_are_all_there() {
    let (mut a, mut b) = two();
    let set = |w: &mut Working, all: &[(&str, &str)]| {
        let mut list = grimoire_core::sources::Sources::default();
        for (id, title) in all {
            let one = serde_json::json!({ "id": id, "type": "book", "title": title });
            list.add(one.as_object().unwrap().clone()).unwrap();
        }
        let list = list.to_json().unwrap();
        w.files.insert("sources.json".into(), list);
    };
    // The first ones of the project, on each device its own.
    edit(&mut a, |w| set(w, &[("lamp", "Lamps")]));
    edit(&mut b, |w| set(w, &[("tide", "Tides")]));
    fits(&mut a, &b);
    fits(&mut b, &a);
    assert_eq!(a.state(), b.state());
    let now = a.state().files["sources.json"].clone();
    assert!(now.contains("Lamps") && now.contains("Tides"), "{now}");
    // One taken out here, another changed there.
    edit(&mut a, |w| set(w, &[("tide", "Tides")]));
    edit(&mut b, |w| {
        set(w, &[("lamp", "Lamps"), ("tide", "High Tides")]);
    });
    fits(&mut a, &b);
    let now = a.state().files["sources.json"].clone();
    assert!(
        !now.contains("Lamps") && now.contains("High Tides"),
        "{now}"
    );
    // The same one changed on both is for the writer to say.
    fits(&mut b, &a);
    edit(&mut a, |w| set(w, &[("tide", "Low Tides")]));
    edit(&mut b, |w| set(w, &[("tide", "Spring Tides")]));
    let t = asks(&a, &b);
    assert_eq!(t.ask, BTreeSet::from(["sources.json".to_string()]));
}

#[test]
fn a_draft_of_both_has_the_sources_of_both() {
    let (mut a, mut b) = two();
    let set = |w: &mut Working, all: &[(&str, &str)]| {
        let mut list = grimoire_core::sources::Sources::default();
        for (id, title) in all {
            let one = serde_json::json!({ "id": id, "type": "book", "title": title });
            list.add(one.as_object().unwrap().clone()).unwrap();
        }
        let list = list.to_json().unwrap();
        w.files.insert("sources.json".into(), list);
    };
    edit(&mut a, |w| {
        set(w, &[("tide", "Low Tides"), ("lamp", "Lamps")]);
    });
    edit(&mut b, |w| {
        set(w, &[("tide", "Spring Tides"), ("moor", "Moors")]);
    });
    let t = asks(&a, &b);
    assert!(a.answer_with(&t, Pick::Both).unwrap());
    let now = a.state().files["sources.json"].clone();
    for title in ["Low Tides", "Lamps", "Moors"] {
        assert!(now.contains(title), "{title}: {now}");
    }
}

#[test]
fn r2_take_a_setting_deleted_here() {
    let (mut a, mut b) = two();
    // Make the delete later in the document's logical clock.
    edit(&mut b, |w| {
        w.files.insert("project.toml".into(), "title = 9\n".into());
    });
    for i in 0..3 {
        edit(&mut a, |w| {
            w.files
                .insert("project.toml".into(), format!("title = {i}\n"));
        });
    }
    edit(&mut a, |w| {
        w.files.remove("project.toml");
    });
    let t = asks(&a, &b);
    assert!(a.answer_with(&t, Pick::Theirs).unwrap());
    assert_eq!(
        a.state().files.get("project.toml"),
        b.state().files.get("project.toml")
    );
}

#[test]
fn r3_unrelated_json_edits_must_still_make_json() {
    let base = " {\"x\":\n\n\"key\"\n\n}".to_string();
    let mine = " {\n\n\"key\"\n\n: 1}";
    let theirs = " {\"x\":\n\nnull\n\n}";
    let pieces = merge::three_way(&base, mine, theirs);
    assert_eq!(merge::clashes(&pieces), 0);
    let merged = merge::assemble(&pieces, &[]);
    assert!(serde_json::from_str::<serde_json::Value>(&merged).is_err());
    let name = ".grimoire/writingdeck/cards.json";
    assert!(small_file(name, Some(&base), mine, theirs).is_none());
}

#[test]
fn r4_two_subtitles_need_a_decision() {
    let mut a = Book::new();
    let mut w = first_book();
    let base = "title = 'Lamp'\n\nauthor = 'Cloud'\n\nyear = 1\n";
    w.files.insert("project.toml".into(), base.into());
    a.take_in(&w, true).unwrap();
    let mut b = Book::read(&a.bytes().unwrap()).unwrap();
    edit(&mut a, |w| {
        w.files
            .insert("project.toml".into(), format!("subtitle = 'Rain'\n{base}"));
    });
    edit(&mut b, |w| {
        w.files
            .insert("project.toml".into(), format!("{base}subtitle = 'Sun'\n"));
    });
    asks(&a, &b);
}

#[test]
fn r7_a_recovered_scene_keeps_leading_breaks() {
    let (mut a, mut b) = two();
    let state = b.state();
    let (id, chapter) = state
        .texts
        .iter()
        .find(|(_, text)| text.kind == Kind::Chapter)
        .unwrap();
    let copy = format!("\n\n\n\nFound.{}", chapter.typst);
    b.take_copy(id, &copy).unwrap();
    fits(&mut a, &b);
    let state = a.state();
    assert_eq!(state.texts[id].scenes().1[0].1, "\n\nFound.");
}
