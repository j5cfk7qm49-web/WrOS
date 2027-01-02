//! Brain session 14 UI tests at 80x24: StudyDesk on the graph StudySession API,
//! conflict resolution before grading, query filter validation, Make card… in
//! Outline (Shift-C, Edit menu, Ctrl-K), and F1 help routing in Study.

use super::*;
use crate::app::outline::DeskView;
use std::collections::BTreeSet;

use chrono::NaiveDate;
use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::graph::query::{Cell, ColumnKind};
use grimoire_brain::graph::study::{CardDraft, QueryFilterResult, StudyFilter};
use grimoire_brain::library::{Edition, bibliography_for_work};
use grimoire_brain::model::{Builtin, Change, Edit, NodeId, OpId, Place};
use grimoire_brain::pdf_reference::{
    ANCHOR_VERSION, CharSpan, PdfHighlightAnchor, PdfRect, PdfSourceDisplay, PdfSourceReference,
    PdfSourceTarget, RECORD_VERSION, TEXT_LAYER_VERSION,
};
use grimoire_brain::review::{Card, CardId};

struct StudyHarness {
    d: Desk,
    _data: tempfile::TempDir,
}

fn harness(tag: &str) -> StudyHarness {
    let data = tempfile::tempdir().unwrap();
    let library = data.path().join("Commonplace");
    let mut d = Desk::open(book(&format!("study-{tag}"), true), 80, 24);
    d.app
        .commonplace
        .set_paths(library, data.path().join("cache"));
    d.press(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::SUPER));
    StudyHarness { d, _data: data }
}

fn store(d: &mut Desk) -> &mut PagedBrain {
    d.app.outline_store_for_test().expect("the Outline's store")
}

fn today() -> NodeId {
    NodeId::Today(chrono::Local::now().date_naive())
}

fn sample_pdf_ref(edition: grimoire_brain::library::EditionKey, quote: &str) -> PdfSourceReference {
    let crop = PdfRect {
        left: 36.0,
        bottom: 36.0,
        right: 576.0,
        top: 756.0,
    };
    PdfSourceReference {
        version: RECORD_VERSION,
        target: PdfSourceTarget {
            edition,
            media_sha256: "b".repeat(64),
            page_index: 0,
        },
        display: PdfSourceDisplay {
            title: "Estuary Notes".into(),
            credits: "Mira Rao".into(),
            page_label: Some("7".into()),
            page_count: Some(64),
            quote: Some(quote.to_owned()),
        },
        anchor: Some(PdfHighlightAnchor {
            anchor_version: ANCHOR_VERSION,
            text_layer_version: TEXT_LAYER_VERSION,
            crop,
            rotation: 0,
            rects: vec![PdfRect {
                left: 10.0,
                bottom: 200.0,
                right: 140.0,
                top: 212.0,
            }],
            char_span: Some(CharSpan {
                start: 0,
                end: quote.len() as u32,
            }),
            char_spans: Vec::new(),
            exact_quote: quote.to_owned(),
            prefix: String::new(),
            suffix: String::new(),
        }),
    }
}

#[test]
fn a_failed_tidy_waits_and_never_holds_up_the_backup() {
    use std::time::{Duration, Instant};
    let mut h = harness("tidy-failed");
    store(&mut h.d)
        .create_note_with_text(Place::default(), "Saved")
        .unwrap();
    let app = &mut h.d.app;
    app.deck.shell.backup.status.configured = true;
    app.commonplace.fail_checkpoint = true;
    app.last_edit = None;
    let ago = |minutes: u64| Instant::now().checked_sub(Duration::from_secs(minutes * 60));
    app.tick_commonplace_backup(); // sees this version for the first time
    let rest = |app: &mut crate::app::App| {
        app.commonplace.backup_observed.as_mut().unwrap().1 = ago(11).unwrap();
        app.commonplace.backup_attempted = None;
        app.msg.clear();
        app.tick_commonplace_backup();
    };

    // Typing in a note's draft counts, though nothing is saved yet.
    app.note_input();
    rest(app);
    assert!(!app.msg.contains("tidy"), "{}", app.msg);
    assert!(app.commonplace.backup_attempted.is_some());

    // It fails once everything is quiet. The backup goes ahead all the same.
    app.deck.shell.backup.job = None;
    app.commonplace.last_input = ago(2);
    rest(app);
    assert!(app.msg.contains("tidy"), "{}", app.msg);
    assert!(app.commonplace.backup_attempted.is_some());

    // The next try waits an hour.
    app.deck.shell.backup.job = None;
    rest(app);
    assert!(!app.msg.contains("tidy"), "{}", app.msg);
    app.deck.shell.backup.job = None;
    app.commonplace.checkpoint_failed = ago(61);
    rest(app);
    assert!(app.msg.contains("tidy"), "{}", app.msg);

    // If the library couldn't be opened again either, that is tried again too.
    app.deck.shell.backup.job = None;
    app.commonplace.close_store_for_test();
    app.commonplace.backup_observed = None;
    app.tick_commonplace_backup();
    assert!(app.commonplace.backup_observed.is_none());
    app.commonplace.checkpoint_failed = ago(61);
    app.note_input();
    app.tick_commonplace_backup();
    assert!(
        app.commonplace.backup_observed.is_none(),
        "not while typing"
    );
    app.commonplace.last_input = ago(2);
    app.tick_commonplace_backup();
    assert!(app.commonplace.backup_observed.is_some());
}

#[test]
fn boxes_and_drafts_still_answer_when_commonplace_was_closed_under_them() {
    let mut h = harness("prompt-closed");
    h.d.key(KeyCode::Char('/'));
    assert_eq!(h.d.app.commonplace.prompt_for_test().as_deref(), Some(""));
    // It opens again by itself, and the key goes where it was meant to.
    h.d.app.commonplace.close_store_for_test();
    h.d.key(KeyCode::Char('a'));
    assert!(h.d.app.commonplace.is_open_for_test());
    assert_eq!(h.d.app.commonplace.prompt_for_test().as_deref(), Some("a"));

    // If it can't open, Esc still closes the prompt.
    let library = h.d.app.commonplace.commonplace_path();
    let away = library.with_file_name("Away");
    let lose = |h: &mut StudyHarness| {
        h.d.app.commonplace.close_store_for_test();
        std::fs::rename(&library, &away).unwrap();
        std::fs::write(&library, "in the way").unwrap();
    };
    lose(&mut h);
    h.d.key(KeyCode::Char('b'));
    assert_eq!(h.d.app.commonplace.prompt_for_test().as_deref(), Some("a"));
    assert!(h.d.app.msg.contains("Could not open"), "{}", h.d.app.msg);
    h.d.key(KeyCode::Esc);
    assert_eq!(h.d.app.commonplace.prompt_for_test(), None);
    std::fs::remove_file(&library).unwrap();
    std::fs::rename(&away, &library).unwrap();

    // A note being written takes every key, and can be left.
    h.d.key(KeyCode::Char('n'));
    h.d.key(KeyCode::Char('a'));
    assert_eq!(h.d.app.commonplace.draft_for_test().as_deref(), Some("a"));
    lose(&mut h);
    h.d.key(KeyCode::Char('b'));
    assert_eq!(h.d.app.commonplace.draft_for_test().as_deref(), Some("ab"));
    h.d.key(KeyCode::Esc);
    assert_eq!(h.d.app.commonplace.draft_for_test(), None);
    std::fs::remove_file(&library).unwrap();
    std::fs::rename(&away, &library).unwrap();

    // In Study and Read the next key opens it again, and Esc leaves a question while it can't.
    for (view, ask) in [(DeskView::Study, 'f'), (DeskView::Read, '/')] {
        h.d.app.switch_desk_view(view);
        h.d.app.commonplace.close_store_for_test();
        h.d.key(KeyCode::Char(ask));
        assert!(h.d.app.commonplace.is_open_for_test());
        assert!(h.d.app.commonplace.asking_for_test());
        lose(&mut h);
        h.d.key(KeyCode::Char('x'));
        assert!(h.d.app.commonplace.asking_for_test());
        assert!(h.d.app.msg.contains("Could not open"), "{}", h.d.app.msg);
        h.d.key(KeyCode::Esc);
        assert!(!h.d.app.commonplace.asking_for_test());
        std::fs::remove_file(&library).unwrap();
        std::fs::rename(&away, &library).unwrap();
    }
}

#[test]
fn the_date_question_remembers_the_last_session_when_commonplace_reopens() {
    let mut h = harness("date-reopen");
    let note = |h: &mut StudyHarness, text: &str| {
        h.d.app
            .commonplace
            .store_for_test()
            .create_note_with_text(Place::default(), text)
            .unwrap();
    };
    note(&mut h, "Last session");
    h.d.app.commonplace.new_session_for_test();
    let past = std::time::SystemTime::now() - std::time::Duration::from_secs(90 * 86_400);
    let mut folders = vec![h.d.app.commonplace.commonplace_path()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let file = std::fs::File::options().write(true).open(path).unwrap();
                file.set_modified(past).unwrap();
            }
        }
    }
    let last = |h: &mut StudyHarness| {
        h.d.app
            .commonplace
            .store_for_test()
            .last_studied()
            .unwrap()
            .unwrap()
            .0
    };
    let before = last(&mut h);
    assert!(before < (chrono::Local::now() - chrono::Duration::days(89)).timestamp());
    note(&mut h, "This session");
    h.d.app.commonplace.close_store_for_test();
    assert_eq!(last(&mut h), before);
    // Nor does switching to another project, which starts with a new Commonplace view.
    let (library, cache) = (
        h.d.app.commonplace.commonplace_path(),
        h._data.path().join("cache"),
    );
    h.d.app.commonplace = Default::default();
    h.d.app.commonplace.set_paths(library, cache);
    assert_eq!(last(&mut h), before);
}

#[test]
fn a_far_off_date_is_questioned_before_a_grade_is_saved() {
    let mut h = harness("date-jump");
    store(&mut h.d)
        .create_note_with_text(Place::default(), "Largest ocean :: Pacific")
        .unwrap();
    let today = chrono::Local::now();
    let reviews = |h: &mut StudyHarness| {
        store(&mut h.d)
            .study_session(i64::MAX / 2, StudyFilter::All)
            .unwrap()
            .due_count()
    };
    assert_eq!(reviews(&mut h), 1);

    // The clock is ten years ahead. Saying no saves nothing.
    h.d.app
        .commonplace
        .set_study_clock(Some(today + chrono::Duration::days(3650)));
    h.d.app.switch_desk_view(DeskView::Study);
    h.d.key(KeyCode::Enter);
    h.d.key(KeyCode::Char('4'));
    h.d.draw();
    assert!(h.d.shows("Is today really"));
    assert!(h.d.shows("You last saved a note on"));
    // It can be scrolled where it doesn't fit, and stays until it is answered.
    h.d.key(KeyCode::Down);
    h.d.key(KeyCode::Up);
    h.d.draw();
    assert!(h.d.shows("Is today really"));
    h.d.key(KeyCode::Char('5'));
    h.d.key(KeyCode::Char('n'));
    h.d.draw();
    assert!(!h.d.shows("Is today really"));
    assert!(h.d.app.msg.contains("Grade not saved"));
    h.d.draw();
    assert!(h.d.info().contains("1 due"), "info: {}", h.d.info());

    // The date moves again while the question is up: yes was for the other date.
    h.d.key(KeyCode::Char('4'));
    h.d.app
        .commonplace
        .set_study_clock(Some(today + chrono::Duration::days(7300)));
    h.d.key(KeyCode::Char('y'));
    assert!(h.d.app.msg.contains("check it again"));
    h.d.draw();
    assert!(h.d.info().contains("1 due"), "info: {}", h.d.info());

    // The card changes elsewhere: the grade was not for this one.
    let other = store(&mut h.d)
        .due_cards(i64::MAX / 2, None)
        .unwrap()
        .next
        .unwrap()
        .key
        .node;
    store(&mut h.d)
        .set_note(other, "Smallest ocean :: Arctic")
        .unwrap();
    h.d.app.switch_desk_view(DeskView::Outline);
    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(!h.d.shows("Is today really"));
    assert!(h.d.shows("Smallest ocean"));
    h.d.key(KeyCode::Char('y'));
    assert!(h.d.info().contains("1 due"), "info: {}", h.d.info());
    h.d.key(KeyCode::Enter);

    // With the date put right, grading asks nothing.
    h.d.app.commonplace.set_study_clock(None);
    h.d.key(KeyCode::Char('4'));
    assert!(h.d.app.msg.contains("Grade 4 saved"));
    h.d.draw();
    assert!(h.d.info().contains("0 due"), "info: {}", h.d.info());

    // Back after a long break: yes saves it, and the next grade doesn't ask.
    h.d.app
        .commonplace
        .set_study_clock(Some(today + chrono::Duration::days(400)));
    store(&mut h.d)
        .create_note_with_text(Place::default(), "Longest river :: Nile")
        .unwrap();
    h.d.app.switch_desk_view(DeskView::Outline);
    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(h.d.info().contains("2 due"), "info: {}", h.d.info());
    h.d.key(KeyCode::Enter);
    h.d.key(KeyCode::Char('4'));
    h.d.key(KeyCode::Char('y'));
    assert!(h.d.app.msg.contains("Grade 4 saved"));
    h.d.key(KeyCode::Enter);
    h.d.key(KeyCode::Char('4'));
    assert!(h.d.app.msg.contains("Grade 4 saved"));
    h.d.draw();
    assert!(h.d.info().contains("0 due"), "info: {}", h.d.info());
}

#[test]
fn multi_placed_card_appears_once_in_study_and_grades_once() {
    let mut h = harness("multi");
    {
        let s = store(&mut h.d);
        let page_a = s
            .create_note_with_text(Place::default(), "Outline A")
            .unwrap();
        let page_b = s
            .create_note_with_text(Place::default(), "Outline B")
            .unwrap();
        let card = s
            .create_note_with_text(
                Place {
                    parent: Some(page_a),
                    after: None,
                },
                "Largest ocean :: Pacific",
            )
            .unwrap();
        s.place_existing(card, Some(page_b), None).unwrap();
    }

    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(h.d.info().contains("1 due"), "info: {}", h.d.info());
    assert!(h.d.shows("Largest ocean"));

    h.d.key(KeyCode::Enter);
    assert!(h.d.shows("Pacific"));

    h.d.key(KeyCode::Char('4'));
    assert!(h.d.info().contains("0 due"), "info: {}", h.d.info());
    assert!(h.d.shows("No cards due."));
}

#[test]
fn conflicted_card_blocked_from_grading_until_resolved_keeps_reviews() {
    let mut h = harness("conflict");
    let peer1_dir = tempfile::tempdir().unwrap();
    let peer2_dir = tempfile::tempdir().unwrap();
    let mut peer1 = PagedBrain::open(peer1_dir.path(), 1).unwrap();
    let mut peer2 = PagedBrain::open(peer2_dir.path(), 2).unwrap();

    let day = NodeId::Today(NaiveDate::from_ymd_opt(2026, 12, 14).unwrap());
    let note_id = NodeId::Note(OpId {
        clock: 2,
        device: 1,
    });
    let token = OpId {
        clock: 2,
        device: 1,
    };

    let u1 = peer1
        .append(Edit {
            id: OpId {
                clock: 1,
                device: 1,
            },
            dependencies: BTreeSet::new(),
            change: Change::Create {
                node: day,
                place: Place::default(),
            },
        })
        .unwrap();
    peer2.import(&u1).unwrap();

    let u2 = peer1
        .append(Edit {
            id: token,
            dependencies: BTreeSet::from([OpId {
                clock: 1,
                device: 1,
            }]),
            change: Change::CreateWithText {
                place: Place {
                    parent: Some(day),
                    after: None,
                },
                text: "Capital of Japan :: Tokyo".into(),
                tag: None,
            },
        })
        .unwrap();
    peer2.import(&u2).unwrap();

    let u_e1 = peer1
        .append(Edit {
            id: OpId {
                clock: 10,
                device: 1,
            },
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "Capital of Japan :: Tokyo (Edo)".into(),
            },
        })
        .unwrap();
    let u_e2 = peer2
        .append(Edit {
            id: OpId {
                clock: 10,
                device: 2,
            },
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "Capital of Japan :: Tokyo".into(),
            },
        })
        .unwrap();

    {
        let s = store(&mut h.d);
        s.import(&u1).unwrap();
        s.import(&u2).unwrap();

        let key = s
            .study_session(chrono::Local::now().timestamp(), StudyFilter::All)
            .unwrap()
            .next_due()
            .unwrap()
            .key;
        // Grade far in the past so the card is due again right now after conflict resolution.
        let past = chrono::DateTime::from_timestamp(1_600_000_000, 0)
            .unwrap()
            .fixed_offset();
        s.grade_card(key, 4, past).unwrap();

        s.import(&u_e1).unwrap();
        s.import(&u_e2).unwrap();
    }

    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(h.d.shows("1."));
    assert!(h.d.shows("2."));
    assert!(h.d.shows("device 1"));
    assert!(h.d.shows("device 2"));

    // Pressing '4' while conflicted must not grade the card.
    h.d.key(KeyCode::Char('4'));
    let still_conflicted = store(&mut h.d).study_conflicts().unwrap();
    assert_eq!(still_conflicted.len(), 1);

    // Press '1' to pick version 1 into the draft editor, then Enter to save.
    h.d.key(KeyCode::Char('1'));
    h.d.key(KeyCode::Enter);

    let after_conflicts = store(&mut h.d).study_conflicts().unwrap();
    assert!(after_conflicts.is_empty(), "conflict should be resolved");

    let session = store(&mut h.d)
        .study_session(chrono::Local::now().timestamp(), StudyFilter::All)
        .unwrap();
    assert_eq!(session.due_count(), 1);
    let due = session.next_due().unwrap();
    assert_eq!(due.key.node, note_id);
    assert_eq!(due.reviews, 1, "prior review count must be preserved");
}

/// Two devices save different card sets for one note at the same time, and a
/// plain text edit then settles the text but not the card sets. Returns the
/// note and each version's cards, in the order the conflict list shows them.
fn card_set_conflict(tag: &str) -> (StudyHarness, NodeId, Vec<Card>, Vec<Card>) {
    card_set_conflict_between(tag, REVERSE, false, CLOZE)
}

/// Like [`card_set_conflict`], with each version's text chosen by the test.
/// `first_empty` saves the first version with no cards, as a reader capture
/// does, whatever its text says. The text settles on the first version's.
fn card_set_conflict_between(
    tag: &str,
    first: &str,
    first_empty: bool,
    second: &str,
) -> (StudyHarness, NodeId, Vec<Card>, Vec<Card>) {
    competing_card_sets(tag, first, first_empty, second, 2)
}

fn competing_card_sets(
    tag: &str,
    first: &str,
    first_empty: bool,
    second: &str,
    devices: u64,
) -> (StudyHarness, NodeId, Vec<Card>, Vec<Card>) {
    let mut h = harness(tag);
    let peer1_dir = tempfile::tempdir().unwrap();
    let peer2_dir = tempfile::tempdir().unwrap();
    let mut peer1 = PagedBrain::open(peer1_dir.path(), 1).unwrap();
    let mut peer2 = PagedBrain::open(peer2_dir.path(), 2).unwrap();

    let day = NodeId::Today(NaiveDate::from_ymd_opt(2026, 12, 14).unwrap());
    let created = OpId {
        clock: 1,
        device: 1,
    };
    let token = OpId {
        clock: 2,
        device: 1,
    };
    let note = NodeId::Note(token);

    let u1 = peer1
        .append(Edit {
            id: created,
            dependencies: BTreeSet::new(),
            change: Change::Create {
                node: day,
                place: Place::default(),
            },
        })
        .unwrap();
    peer2.import(&u1).unwrap();
    let u2 = peer1
        .append(Edit {
            id: token,
            dependencies: BTreeSet::from([created]),
            change: Change::CreateWithText {
                place: Place {
                    parent: Some(day),
                    after: None,
                },
                text: "mistletoe :: gui".into(),
                tag: None,
            },
        })
        .unwrap();
    peer2.import(&u2).unwrap();

    // Two devices save different card text at the same time, each with its
    // own card set.
    let card_edit = |id: OpId, text: &str, cards: Vec<Card>| Edit {
        id,
        dependencies: BTreeSet::from([token]),
        change: Change::NoteCards {
            node: note,
            content: Box::new(Change::EditText {
                token,
                text: text.into(),
            }),
            cards,
            added_links: BTreeSet::new(),
        },
    };
    let a = OpId {
        clock: 10,
        device: 1,
    };
    let b = OpId {
        clock: 10,
        device: 2,
    };
    let first_cards = if first_empty {
        Vec::new()
    } else {
        grimoire_brain::review::cards_for_text(first, &[], a)
    };
    let second_cards = grimoire_brain::review::cards_for_text(second, &[], b);
    let u_a = peer1
        .append(card_edit(a, first, first_cards.clone()))
        .unwrap();
    let u_b = peer2
        .append(card_edit(b, second, second_cards.clone()))
        .unwrap();
    let mut dependencies = BTreeSet::from([a, b]);
    store(&mut h.d).import(&u1).unwrap();
    store(&mut h.d).import(&u2).unwrap();
    for device in 3..=devices {
        let dir = tempfile::tempdir().unwrap();
        let mut peer = PagedBrain::open(dir.path(), device).unwrap();
        peer.import(&u1).unwrap();
        peer.import(&u2).unwrap();
        let id = OpId { clock: 10, device };
        let text = format!("question :: answer {device}");
        let cards = grimoire_brain::review::cards_for_text(&text, &[], id);
        let update = peer.append(card_edit(id, &text, cards)).unwrap();
        peer1.import(&update).unwrap();
        store(&mut h.d).import(&update).unwrap();
        dependencies.insert(id);
    }
    // A plain text edit then settles the text, but not the card sets.
    let settle = OpId {
        clock: 20,
        device: 1,
    };
    peer1.import(&u_b).unwrap();
    let u_settle = peer1
        .append(Edit {
            id: settle,
            dependencies,
            change: Change::EditText {
                token,
                text: first.into(),
            },
        })
        .unwrap();

    {
        let s = store(&mut h.d);
        for update in [&u_a, &u_b, &u_settle] {
            s.import(update).unwrap();
        }
        let conflicts = s.study_conflicts().unwrap();
        assert_eq!(conflicts.len(), 1, "two card sets compete");
        assert!(
            conflicts[0].text_alternatives.is_empty(),
            "only the card sets compete"
        );
    }
    (h, note, first_cards, second_cards)
}

const REVERSE: &str = "mistletoe ::: gui";
const CLOZE: &str = "{{mistletoe}} grows on oak";

fn due_card_ids(h: &mut StudyHarness, note: NodeId) -> BTreeSet<CardId> {
    store(&mut h.d)
        .study_session(chrono::Local::now().timestamp(), StudyFilter::All)
        .unwrap()
        .due_cards()
        .iter()
        .filter(|card| card.key.node == note)
        .map(|card| card.key.id)
        .collect()
}

#[test]
fn picking_a_card_set_version_keeps_the_card_kinds() {
    let (mut h, note, reverse_cards, _) = card_set_conflict("card-set-conflict");
    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    h.d.key(KeyCode::Char('1'));
    h.d.key(KeyCode::Enter);

    assert!(store(&mut h.d).study_conflicts().unwrap().is_empty());
    assert_eq!(
        due_card_ids(&mut h, note),
        reverse_cards.iter().map(|card| card.id).collect(),
        "the reverse pair is kept, with its card identities"
    );
}

#[test]
fn rc36_cr253_024_pick_a_tenth_card_version() {
    let (mut h, _, _, _) = competing_card_sets("ten-card-versions", REVERSE, false, CLOZE, 10);
    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    h.d.key(KeyCode::Char(']'));
    h.d.draw();
    assert!(h.d.shows("Versions 10"));
    h.d.key(KeyCode::Char('['));
    h.d.draw();
    assert!(h.d.shows("Versions 1"));
    h.d.key(KeyCode::Char(']'));
    h.d.key(KeyCode::Char('1'));
    assert!(h.d.app.msg.contains("Picked version 10"));
}

#[test]
fn picking_the_other_card_set_version_saves_that_card_set() {
    let (mut h, note, _, cloze_cards) = card_set_conflict("card-set-conflict-other");
    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    h.d.key(KeyCode::Char('2'));
    h.d.key(KeyCode::Enter);

    assert!(store(&mut h.d).study_conflicts().unwrap().is_empty());
    assert_eq!(
        due_card_ids(&mut h, note),
        cloze_cards.iter().map(|card| card.id).collect(),
        "the picked cloze card is saved, with its card identity"
    );
    assert_eq!(
        store(&mut h.d).note(note).unwrap().unwrap(),
        CLOZE,
        "the note text matches the picked card set"
    );
}

#[test]
fn picking_a_capture_version_saved_without_cards_keeps_it_without_cards() {
    // A reader capture keeps its quote as text but saves no cards, even when
    // the quote happens to contain card syntax.
    let quote = "Estuary :: tidal {{mouth}}";
    let (mut h, note, _, _) =
        card_set_conflict_between("card-set-conflict-capture", quote, true, CLOZE);
    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    h.d.key(KeyCode::Char('1'));
    h.d.key(KeyCode::Enter);

    assert!(store(&mut h.d).study_conflicts().unwrap().is_empty());
    assert!(
        due_card_ids(&mut h, note).is_empty(),
        "the capture version had no cards, so picking it makes none"
    );
    assert_eq!(store(&mut h.d).note(note).unwrap().unwrap(), quote);
}

#[test]
fn make_card_from_capture_links_without_mutating_and_shows_due_in_study() {
    let mut h = harness("make-card");
    let capture = {
        let s = store(&mut h.d);
        let edition = s
            .create_work(
                Place::default(),
                Edition::new(
                    bibliography_for_work(Builtin::Book, "Estuary Notes", &[]),
                    1_700_000_000,
                ),
            )
            .unwrap();
        let day = s.ensure_today(chrono::Local::now().date_naive()).unwrap();
        let reference = sample_pdf_ref(edition, "Estuary :: tidal {{mouth}}");
        s.save_pdf_capture(
            Place {
                parent: Some(day),
                after: None,
            },
            "Captured passage",
            &reference,
        )
        .unwrap()
    };
    let capture_body_before = store(&mut h.d).note(capture).unwrap().unwrap();

    // Reload Today in Outline so the capture is selected.
    h.d.key(KeyCode::Char('t'));
    // Press Shift-C to open Make card…
    h.d.press(KeyEvent::new(KeyCode::Char('C'), KeyModifiers::SHIFT));
    // CR252-004: a quoted `::` is kept literal in the prefilled prompt.
    assert!(h.d.shows("Estuary : : tidal {{mouth}}"));
    assert!(h.d.shows("card"));

    // Type an answer and save with Enter.
    h.d.typed("Where river meets tide");
    h.d.key(KeyCode::Enter);

    // Capture itself is untouched.
    assert_eq!(
        store(&mut h.d).note(capture).unwrap().unwrap(),
        capture_body_before
    );

    // New card note is placed right after the capture in Today and linked back to it.
    let children = store(&mut h.d)
        .outline_children(Some(today()), 0, 16)
        .unwrap();
    assert_eq!(children.len(), 2, "expected capture + sibling card note");
    assert_eq!(children[0].row.id, capture);
    let card_node = children[1].row.id;
    assert!(
        store(&mut h.d)
            .details(card_node)
            .unwrap()
            .links
            .contains(&capture),
        "new card note must link back to capture"
    );

    // Study shows only the new card as due (and 0 accidental cards from the capture).
    let session = store(&mut h.d)
        .study_session(chrono::Local::now().timestamp(), StudyFilter::All)
        .unwrap();
    assert_eq!(
        session.due_cards().len(),
        1,
        "expected exactly 1 due card from the sibling card note, got {:?}",
        session.due_cards()
    );
    assert_eq!(
        session.due_cards()[0].key.node,
        card_node,
        "due card must belong to the new card note, not the capture"
    );
    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(
        h.d.info().contains("1 due"),
        "expected 1 due card in Study, got info: {}",
        h.d.info()
    );
}

#[test]
fn make_card_from_unfiled_places_under_today_with_link() {
    let mut h = harness("make-card-unfiled");
    // Create a note under Today, then remove its placement so it goes to Unfiled.
    h.d.key(KeyCode::Char('n'));
    h.d.typed("Loose source note");
    h.d.key(KeyCode::Enter);
    let source = store(&mut h.d)
        .outline_children(Some(today()), 0, 16)
        .unwrap()[0]
        .row
        .id;
    h.d.key(KeyCode::Delete);

    // Open Unfiled, select the source, and run Make card…
    h.d.app
        .run_outline_action(crate::app::outline::OutlineAction::Unfiled);
    h.d.press(KeyEvent::new(KeyCode::Char('C'), KeyModifiers::SHIFT));
    h.d.typed("Loose question :: Loose answer");
    h.d.key(KeyCode::Enter);

    // Card note is placed under Today with link back to the unfiled source.
    let today_children = store(&mut h.d)
        .outline_children(Some(today()), 0, 16)
        .unwrap();
    assert_eq!(today_children.len(), 1);
    let card_node = today_children[0].row.id;
    assert_ne!(card_node, source);
    assert!(
        store(&mut h.d)
            .details(card_node)
            .unwrap()
            .links
            .contains(&source)
    );
}

#[test]
fn cancelled_and_incomplete_query_filters_refused_in_study_desk() {
    let mut h = harness("query-refused");
    let card = {
        let s = store(&mut h.d);
        let day = s.ensure_today(chrono::Local::now().date_naive()).unwrap();
        s.create_note_with_text(
            Place {
                parent: Some(day),
                after: None,
            },
            "Sun :: Nearest star",
        )
        .unwrap()
    };
    let rev = store(&mut h.d).study_revision().unwrap();

    h.d.app.switch_desk_view(DeskView::Study);

    let cancelled = QueryFilterResult {
        revision: rev.clone(),
        columns: vec![ColumnKind::Item],
        rows: vec![vec![Cell::Item(card)]],
        complete: false,
        cancelled: true,
        truncated: false,
    };
    let err =
        h.d.app
            .set_study_query_filter("Cancelled search".into(), cancelled, None)
            .unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.to_lowercase().contains("cancelled"),
        "expected plain cancelled message, got: {msg}"
    );

    let incomplete = QueryFilterResult {
        revision: rev,
        columns: vec![ColumnKind::Item],
        rows: vec![vec![Cell::Item(card)]],
        complete: false,
        cancelled: false,
        truncated: true,
    };
    let err =
        h.d.app
            .set_study_query_filter("Incomplete search".into(), incomplete, None)
            .unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.to_lowercase().contains("incomplete") || msg.to_lowercase().contains("truncated"),
        "expected plain incomplete message, got: {msg}"
    );
}

#[test]
fn f1_in_study_opens_outline_notes_help_with_study_cards() {
    let mut h = harness("study-help");
    h.d.app.switch_desk_view(DeskView::Study);
    assert_eq!(h.d.app.help_context(), "outline-notes");
    h.d.key(KeyCode::F(1));
    assert!(h.d.shows("Outline notes"));
}

#[test]
fn conflict_picker_reloads_and_refuses_save_when_newer_version_arrives() {
    let mut h = harness("conflict-stale-save");
    let dir1 = tempfile::tempdir().unwrap();
    let dir2 = tempfile::tempdir().unwrap();
    let dir3 = tempfile::tempdir().unwrap();
    let dir4 = tempfile::tempdir().unwrap();
    let mut peer1 = PagedBrain::open(dir1.path(), 101).unwrap();
    let mut peer2 = PagedBrain::open(dir2.path(), 202).unwrap();
    let mut peer3 = PagedBrain::open(dir3.path(), 303).unwrap();
    let mut peer4 = PagedBrain::open(dir4.path(), 404).unwrap();

    let today_id = today();
    let base_today = peer1
        .append(Edit {
            id: OpId {
                clock: 1,
                device: 101,
            },
            dependencies: BTreeSet::new(),
            change: Change::Create {
                node: today_id,
                place: Place::default(),
            },
        })
        .unwrap();
    for p in [&mut peer2, &mut peer3, &mut peer4] {
        p.import(&base_today).unwrap();
    }
    store(&mut h.d).import(&base_today).unwrap();

    let token = OpId {
        clock: 2,
        device: 101,
    };
    let u_create = peer1
        .append(Edit {
            id: token,
            dependencies: BTreeSet::from([OpId {
                clock: 1,
                device: 101,
            }]),
            change: Change::CreateWithText {
                place: Place {
                    parent: Some(today_id),
                    after: None,
                },
                text: "River :: Thames".into(),
                tag: None,
            },
        })
        .unwrap();
    for p in [&mut peer2, &mut peer3, &mut peer4] {
        p.import(&u_create).unwrap();
    }
    store(&mut h.d).import(&u_create).unwrap();

    let u_v1 = peer1
        .append(Edit {
            id: OpId {
                clock: 3,
                device: 101,
            },
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "River :: The Thames".into(),
            },
        })
        .unwrap();
    let u_v2 = peer2
        .append(Edit {
            id: OpId {
                clock: 3,
                device: 202,
            },
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "River :: River Thames".into(),
            },
        })
        .unwrap();
    store(&mut h.d).import(&u_v1).unwrap();
    store(&mut h.d).import(&u_v2).unwrap();

    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(h.d.shows("The Thames"));
    assert!(h.d.shows("River Thames"));
    assert!(!h.d.shows("Tidal Thames"));

    h.d.key(KeyCode::Char('1'));

    let u_v3 = peer3
        .append(Edit {
            id: OpId {
                clock: 3,
                device: 303,
            },
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "River :: Tidal Thames".into(),
            },
        })
        .unwrap();
    store(&mut h.d).import(&u_v3).unwrap();

    h.d.key(KeyCode::Enter);
    assert_eq!(
        store(&mut h.d).study_conflicts().unwrap().len(),
        1,
        "stale pick must not resolve over an unseen newer version"
    );
    assert!(
        h.d.shows("Tidal Thames"),
        "picker must reload to show the new version; msg: {}",
        h.d.app.msg
    );

    let u_v4 = peer4
        .append(Edit {
            id: OpId {
                clock: 3,
                device: 404,
            },
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "River :: Estuary Thames".into(),
            },
        })
        .unwrap();
    store(&mut h.d).import(&u_v4).unwrap();

    h.d.key(KeyCode::Char('r'));
    assert!(
        h.d.shows("Estuary Thames"),
        "refresh must rebuild the picker when versions change on the same item; msg: {}",
        h.d.app.msg
    );
}

#[test]
fn conflict_picker_offers_unmatched_saved_card_set_including_empty_set() {
    let mut h = harness("conflict-unmatched-empty-set");
    let dir1 = tempfile::tempdir().unwrap();
    let dir2 = tempfile::tempdir().unwrap();
    let dir3 = tempfile::tempdir().unwrap();
    let mut peer1 = PagedBrain::open(dir1.path(), 101).unwrap();
    let mut peer2 = PagedBrain::open(dir2.path(), 202).unwrap();
    let mut peer3 = PagedBrain::open(dir3.path(), 303).unwrap();

    let today_id = today();
    let base_today = peer1
        .append(Edit {
            id: OpId {
                clock: 1,
                device: 101,
            },
            dependencies: BTreeSet::new(),
            change: Change::Create {
                node: today_id,
                place: Place::default(),
            },
        })
        .unwrap();
    peer2.import(&base_today).unwrap();
    peer3.import(&base_today).unwrap();
    store(&mut h.d).import(&base_today).unwrap();

    let token = OpId {
        clock: 2,
        device: 101,
    };
    let note = NodeId::Note(token);
    let u_create = peer1
        .append(Edit {
            id: token,
            dependencies: BTreeSet::from([OpId {
                clock: 1,
                device: 101,
            }]),
            change: Change::NoteCards {
                node: note,
                content: Box::new(Change::CreateWithText {
                    place: Place {
                        parent: Some(today_id),
                        after: None,
                    },
                    text: "Quote :: Original".into(),
                    tag: None,
                }),
                cards: Vec::new(),
                added_links: BTreeSet::new(),
            },
        })
        .unwrap();
    peer2.import(&u_create).unwrap();
    peer3.import(&u_create).unwrap();
    store(&mut h.d).import(&u_create).unwrap();

    let u_v2 = peer2
        .append(Edit {
            id: OpId {
                clock: 3,
                device: 202,
            },
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "Quote :: Variant A".into(),
            },
        })
        .unwrap();
    let u_v3 = peer3
        .append(Edit {
            id: OpId {
                clock: 3,
                device: 303,
            },
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "Quote :: Variant B".into(),
            },
        })
        .unwrap();
    store(&mut h.d).import(&u_v2).unwrap();
    store(&mut h.d).import(&u_v3).unwrap();

    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(h.d.shows("Variant A"));
    assert!(h.d.shows("Variant B"));
    assert!(
        h.d.shows("(no cards)"),
        "unmatched empty card set must be offered in the picker"
    );

    h.d.key(KeyCode::Char('3'));
    assert!(
        h.d.app.msg.contains("Picked version 3"),
        "expected option 3 to be pickable, got: {}",
        h.d.app.msg
    );
    h.d.key(KeyCode::Enter);
    assert!(store(&mut h.d).study_conflicts().unwrap().is_empty());
    let session = store(&mut h.d)
        .study_session(chrono::Local::now().timestamp(), StudyFilter::All)
        .unwrap();
    assert_eq!(
        session.due_count(),
        0,
        "picked empty card set must stay empty"
    );
}

#[test]
fn conflict_picker_distinguishes_two_empty_saved_card_sets() {
    let mut h = harness("conflict-two-empty-sets");
    let dir1 = tempfile::tempdir().unwrap();
    let dir2 = tempfile::tempdir().unwrap();
    let dir3 = tempfile::tempdir().unwrap();
    let dir4 = tempfile::tempdir().unwrap();
    let mut peer1 = PagedBrain::open(dir1.path(), 101).unwrap();
    let mut peer2 = PagedBrain::open(dir2.path(), 202).unwrap();
    let mut peer3 = PagedBrain::open(dir3.path(), 303).unwrap();
    let mut peer4 = PagedBrain::open(dir4.path(), 404).unwrap();

    let today_id = today();
    let base_today = peer1
        .append(Edit {
            id: OpId {
                clock: 1,
                device: 101,
            },
            dependencies: BTreeSet::new(),
            change: Change::Create {
                node: today_id,
                place: Place::default(),
            },
        })
        .unwrap();
    for p in [&mut peer2, &mut peer3, &mut peer4] {
        p.import(&base_today).unwrap();
    }
    store(&mut h.d).import(&base_today).unwrap();

    let token = OpId {
        clock: 2,
        device: 101,
    };
    let note = NodeId::Note(token);
    let u_create = peer1
        .append(Edit {
            id: token,
            dependencies: BTreeSet::from([OpId {
                clock: 1,
                device: 101,
            }]),
            change: Change::CreateWithText {
                place: Place {
                    parent: Some(today_id),
                    after: None,
                },
                text: "Quote :: Initial".into(),
                tag: None,
            },
        })
        .unwrap();
    for p in [&mut peer2, &mut peer3, &mut peer4] {
        p.import(&u_create).unwrap();
    }
    store(&mut h.d).import(&u_create).unwrap();

    let op2 = OpId {
        clock: 3,
        device: 202,
    };
    let u_empty2 = peer2
        .append(Edit {
            id: op2,
            dependencies: BTreeSet::from([token]),
            change: Change::NoteCards {
                node: note,
                content: Box::new(Change::EditText {
                    token,
                    text: "Quote :: Draft A".into(),
                }),
                cards: Vec::new(),
                added_links: BTreeSet::new(),
            },
        })
        .unwrap();
    let op3 = OpId {
        clock: 3,
        device: 303,
    };
    let u_empty3 = peer3
        .append(Edit {
            id: op3,
            dependencies: BTreeSet::from([token]),
            change: Change::NoteCards {
                node: note,
                content: Box::new(Change::EditText {
                    token,
                    text: "Quote :: Draft B".into(),
                }),
                cards: Vec::new(),
                added_links: BTreeSet::new(),
            },
        })
        .unwrap();
    peer4.import(&u_empty2).unwrap();
    peer4.import(&u_empty3).unwrap();
    // Peer 4 settles the text without NoteCards, leaving two competing empty saved card sets.
    let u_settle = peer4
        .append(Edit {
            id: OpId {
                clock: 4,
                device: 404,
            },
            dependencies: BTreeSet::from([op2, op3]),
            change: Change::EditText {
                token,
                text: "Quote :: Settled text".into(),
            },
        })
        .unwrap();
    store(&mut h.d).import(&u_empty2).unwrap();
    store(&mut h.d).import(&u_empty3).unwrap();
    store(&mut h.d).import(&u_settle).unwrap();

    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(h.d.shows("device 202"));
    assert!(h.d.shows("device 303"));
    assert!(h.d.shows("Draft A (no cards)"));
    assert!(h.d.shows("Draft B (no cards)"));

    h.d.key(KeyCode::Char('1'));
    h.d.key(KeyCode::Enter);
    assert!(store(&mut h.d).study_conflicts().unwrap().is_empty());
    let session = store(&mut h.d)
        .study_session(chrono::Local::now().timestamp(), StudyFilter::All)
        .unwrap();
    assert_eq!(session.due_count(), 0);
}

#[test]
fn multi_token_conflict_can_be_set_aside_to_study_ready_cards() {
    let mut h = harness("multi-token-set-aside");
    let today_id = today();

    let dir1 = tempfile::tempdir().unwrap();
    let dir2 = tempfile::tempdir().unwrap();
    let dir3 = tempfile::tempdir().unwrap();
    let mut peer1 = PagedBrain::open(dir1.path(), 11).unwrap();
    let mut peer2 = PagedBrain::open(dir2.path(), 22).unwrap();
    let mut peer3 = PagedBrain::open(dir3.path(), 33).unwrap();

    let base_today = peer1
        .append(Edit {
            id: OpId {
                clock: 1,
                device: 11,
            },
            dependencies: BTreeSet::new(),
            change: Change::Create {
                node: today_id,
                place: Place::default(),
            },
        })
        .unwrap();
    for p in [&mut peer2, &mut peer3] {
        p.import(&base_today).unwrap();
    }
    store(&mut h.d).import(&base_today).unwrap();

    let token1 = OpId {
        clock: 2,
        device: 11,
    };
    let multi_node = NodeId::Note(token1);
    let init = peer1
        .append(Edit {
            id: token1,
            dependencies: BTreeSet::from([OpId {
                clock: 1,
                device: 11,
            }]),
            change: Change::CreateWithText {
                place: Place {
                    parent: Some(today_id),
                    after: None,
                },
                text: "Multi :: Origin".into(),
                tag: None,
            },
        })
        .unwrap();
    for p in [&mut peer2, &mut peer3] {
        p.import(&init).unwrap();
    }
    store(&mut h.d).import(&init).unwrap();

    // Add a second text token to the same note, making it multi-token.
    let extra_token = peer1
        .append(Edit {
            id: OpId {
                clock: 3,
                device: 11,
            },
            dependencies: BTreeSet::from([token1]),
            change: Change::InsertText {
                node: multi_node,
                after: Some(token1),
                text: " extra settled part".into(),
            },
        })
        .unwrap();
    let edit_a = peer2
        .append(Edit {
            id: OpId {
                clock: 3,
                device: 22,
            },
            dependencies: BTreeSet::from([token1]),
            change: Change::EditText {
                token: token1,
                text: "Multi :: Peer A".into(),
            },
        })
        .unwrap();
    let edit_b = peer3
        .append(Edit {
            id: OpId {
                clock: 3,
                device: 33,
            },
            dependencies: BTreeSet::from([token1]),
            change: Change::EditText {
                token: token1,
                text: "Multi :: Peer B".into(),
            },
        })
        .unwrap();
    store(&mut h.d).import(&extra_token).unwrap();
    store(&mut h.d).import(&edit_a).unwrap();
    store(&mut h.d).import(&edit_b).unwrap();

    // Also add an unrelated ready card.
    store(&mut h.d)
        .create_note_with_text(
            Place {
                parent: Some(today_id),
                after: None,
            },
            "Ready prompt :: Ready answer",
        )
        .unwrap();

    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(h.d.shows("Card conflict"));
    assert!(
        h.d.shows("more than one text part"),
        "multi-token conflict should explain why Study cannot save it"
    );

    // Attempting to save still fails in the store (does not silently overwrite).
    h.d.key(KeyCode::Char('1'));
    h.d.key(KeyCode::Enter);
    assert!(
        !store(&mut h.d).study_conflicts().unwrap().is_empty(),
        "store must still refuse saving a multi-token conflict"
    );
    h.d.key(KeyCode::Esc);

    // Press S to set the conflict aside for this session and study the ready card.
    h.d.key(KeyCode::Char('s'));
    h.d.draw();
    assert!(
        h.d.shows("Ready prompt"),
        "setting aside the conflict must let the writer study ready cards; msg: {}",
        h.d.app.msg
    );
    h.d.key(KeyCode::Enter);
    h.d.draw();
    assert!(h.d.shows("Ready answer"));
    h.d.key(KeyCode::Char('4'));
    assert!(h.d.app.msg.contains("Grade 4 saved"));
    // Multi-token conflict remains unresolved in the store.
    assert_eq!(store(&mut h.d).study_conflicts().unwrap().len(), 1);
}

#[test]
fn setting_aside_all_conflicts_with_no_ready_cards_and_restoring() {
    let mut h = harness("set-aside-all-conflicts");
    let today_id = today();

    let dir1 = tempfile::tempdir().unwrap();
    let dir2 = tempfile::tempdir().unwrap();
    let mut peer1 = PagedBrain::open(dir1.path(), 41).unwrap();
    let mut peer2 = PagedBrain::open(dir2.path(), 42).unwrap();

    let base_today = peer1
        .append(Edit {
            id: OpId {
                clock: 1,
                device: 41,
            },
            dependencies: BTreeSet::new(),
            change: Change::Create {
                node: today_id,
                place: Place::default(),
            },
        })
        .unwrap();
    peer2.import(&base_today).unwrap();
    store(&mut h.d).import(&base_today).unwrap();

    let token = OpId {
        clock: 2,
        device: 41,
    };
    let init = peer1
        .append(Edit {
            id: token,
            dependencies: BTreeSet::from([OpId {
                clock: 1,
                device: 41,
            }]),
            change: Change::CreateWithText {
                place: Place {
                    parent: Some(today_id),
                    after: None,
                },
                text: "Only card :: Origin".into(),
                tag: None,
            },
        })
        .unwrap();
    peer2.import(&init).unwrap();
    store(&mut h.d).import(&init).unwrap();

    let u1 = peer1
        .append(Edit {
            id: OpId {
                clock: 3,
                device: 41,
            },
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "Only card :: One".into(),
            },
        })
        .unwrap();
    let u2 = peer2
        .append(Edit {
            id: OpId {
                clock: 3,
                device: 42,
            },
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "Only card :: Two".into(),
            },
        })
        .unwrap();
    store(&mut h.d).import(&u1).unwrap();
    store(&mut h.d).import(&u2).unwrap();

    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(h.d.shows("Card conflict"));

    h.d.key(KeyCode::Char('s'));
    h.d.draw();
    assert!(h.d.shows("No ready cards due. 1 conflict set aside"));
    assert!(h.d.shows("S Review conflicts"));

    // Pressing S again brings the set-aside conflict back.
    h.d.key(KeyCode::Char('s'));
    h.d.draw();
    assert!(h.d.shows("Card conflict"));
    assert!(h.d.shows("Only card :: One"));
}

#[test]
fn deferred_conflict_resolving_or_changing_externally_updates_session() {
    let mut h = harness("deferred-conflict-sync-update");
    let today_id = today();

    let dir1 = tempfile::tempdir().unwrap();
    let dir2 = tempfile::tempdir().unwrap();
    let dir3 = tempfile::tempdir().unwrap();
    let mut peer1 = PagedBrain::open(dir1.path(), 51).unwrap();
    let mut peer2 = PagedBrain::open(dir2.path(), 52).unwrap();
    let mut peer3 = PagedBrain::open(dir3.path(), 53).unwrap();

    let base_today = peer1
        .append(Edit {
            id: OpId {
                clock: 1,
                device: 51,
            },
            dependencies: BTreeSet::new(),
            change: Change::Create {
                node: today_id,
                place: Place::default(),
            },
        })
        .unwrap();
    for p in [&mut peer2, &mut peer3] {
        p.import(&base_today).unwrap();
    }
    store(&mut h.d).import(&base_today).unwrap();

    let token = OpId {
        clock: 2,
        device: 51,
    };
    let init = peer1
        .append(Edit {
            id: token,
            dependencies: BTreeSet::from([OpId {
                clock: 1,
                device: 51,
            }]),
            change: Change::CreateWithText {
                place: Place {
                    parent: Some(today_id),
                    after: None,
                },
                text: "Sync card :: Origin".into(),
                tag: None,
            },
        })
        .unwrap();
    for p in [&mut peer2, &mut peer3] {
        p.import(&init).unwrap();
    }
    store(&mut h.d).import(&init).unwrap();

    let op1 = OpId {
        clock: 3,
        device: 51,
    };
    let u1 = peer1
        .append(Edit {
            id: op1,
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "Sync card :: Peer 1".into(),
            },
        })
        .unwrap();
    let op2 = OpId {
        clock: 3,
        device: 52,
    };
    let u2 = peer2
        .append(Edit {
            id: op2,
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "Sync card :: Peer 2".into(),
            },
        })
        .unwrap();
    store(&mut h.d).import(&u1).unwrap();
    store(&mut h.d).import(&u2).unwrap();

    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(h.d.shows("Card conflict"));

    // Set the conflict aside.
    h.d.key(KeyCode::Char('s'));
    h.d.draw();
    assert!(h.d.shows("No ready cards due. 1 conflict set aside"));

    // A third competing version arrives while the conflict is set aside -> it resurfaces.
    let op3 = OpId {
        clock: 3,
        device: 53,
    };
    let u3 = peer3
        .append(Edit {
            id: op3,
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "Sync card :: Peer 3".into(),
            },
        })
        .unwrap();
    store(&mut h.d).import(&u3).unwrap();
    h.d.key(KeyCode::Char('r'));
    h.d.draw();
    assert!(
        h.d.shows("Sync card :: Peer 3"),
        "newer competing version must resurface a set-aside conflict"
    );

    // Set it aside again, then resolve it externally via a synced edit.
    h.d.key(KeyCode::Char('s'));
    h.d.draw();
    assert!(h.d.shows("No ready cards due. 1 conflict set aside"));

    peer1.import(&u2).unwrap();
    peer1.import(&u3).unwrap();
    let u_resolve = peer1
        .append(Edit {
            id: OpId {
                clock: 4,
                device: 51,
            },
            dependencies: BTreeSet::from([op1, op2, op3]),
            change: Change::EditText {
                token,
                text: "Sync card :: Settled externally".into(),
            },
        })
        .unwrap();
    store(&mut h.d).import(&u_resolve).unwrap();
    h.d.key(KeyCode::Char('r'));
    h.d.draw();
    assert!(
        h.d.shows("Sync card"),
        "resolved conflict must surface as a ready card"
    );
    assert!(!h.d.shows("set aside"));
    h.d.key(KeyCode::Enter);
    h.d.draw();
    assert!(h.d.shows("Settled externally"));
}

#[cfg(unix)]
#[test]
fn rc36_cr252_002_a_card_saves_with_enter_after_a_save_that_failed() {
    use std::os::unix::fs::PermissionsExt;
    // Before anything reached the disk, and after the card did.
    for (tag, mode) in [
        ("card-draft-retry", 0o555),
        ("card-draft-retry-saved", 0o311),
    ] {
        let mut h = harness(tag);
        let today_id = today();
        store(&mut h.d)
            .create_note_with_text(
                Place {
                    parent: Some(today_id),
                    after: None,
                },
                "Source note for a retry",
            )
            .unwrap();
        h.d.key(KeyCode::Char('t'));
        h.d.press(KeyEvent::new(KeyCode::Char('C'), KeyModifiers::SHIFT));
        h.d.typed("Retry front :: Retry back");
        let journal = h.d.app.commonplace.commonplace_path().join("store/journal");
        let allow = |mode| {
            std::fs::set_permissions(&journal, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        allow(mode);
        h.d.key(KeyCode::Enter);
        allow(0o755);
        assert!(
            h.d.app.msg.contains("Could not save card"),
            "{}",
            h.d.app.msg
        );
        assert!(h.d.app.has_active_outline_draft());
        h.d.key(KeyCode::Enter);
        assert!(h.d.app.msg.contains("Card note saved"), "{}", h.d.app.msg);
        let session = store(&mut h.d)
            .study_session(chrono::Local::now().timestamp(), StudyFilter::All)
            .unwrap();
        assert_eq!(session.due_count(), 1, "once, not twice");
    }
}

#[cfg(unix)]
#[test]
fn a_card_tried_again_is_not_taken_for_one_from_another_note() {
    use std::os::unix::fs::PermissionsExt;
    let mut h = harness("card-draft-retry-other");
    let place = Place {
        parent: Some(today()),
        after: None,
    };
    store(&mut h.d)
        .create_note_with_text(place, "The first source")
        .unwrap();
    let other = store(&mut h.d)
        .create_note_with_text(place, "The other source")
        .unwrap();
    h.d.key(KeyCode::Char('t'));
    h.d.press(KeyEvent::new(KeyCode::Char('C'), KeyModifiers::SHIFT));
    h.d.draw();
    assert!(h.d.shows("linked to \"The first source\""));
    h.d.typed("Same front :: Same back");
    let journal = h.d.app.commonplace.commonplace_path().join("store/journal");
    let allow = |mode| {
        std::fs::set_permissions(&journal, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    allow(0o555);
    h.d.key(KeyCode::Enter);
    allow(0o755);
    assert!(
        h.d.app.msg.contains("Could not save card"),
        "{}",
        h.d.app.msg
    );
    // The same words, made into a card from the other note before the next try.
    h.d.app.commonplace.reopen_failed_store();
    h.d.app.commonplace.open_store().unwrap();
    let draft = CardDraft::from_capture(
        other,
        "Same front :: Same back",
        None,
        OpId {
            clock: 0,
            device: 0,
        },
    );
    store(&mut h.d)
        .create_placed_card_note(Some(today()), None, &draft)
        .unwrap();
    h.d.key(KeyCode::Enter);
    assert!(h.d.app.msg.contains("Card note saved"), "{}", h.d.app.msg);
    let session = store(&mut h.d)
        .study_session(chrono::Local::now().timestamp(), StudyFilter::All)
        .unwrap();
    assert_eq!(session.due_count(), 2, "one from each note");
}

#[test]
fn card_draft_saved_on_ctrl_q_quit() {
    let mut h = harness("card-draft-ctrl-q");
    let today_id = today();
    store(&mut h.d)
        .create_note_with_text(
            Place {
                parent: Some(today_id),
                after: None,
            },
            "Source note for quit test",
        )
        .unwrap();

    h.d.key(KeyCode::Char('t'));
    h.d.draw();
    assert!(h.d.shows("Source note for quit test"));

    // Open Make card… (Shift-C) and type a card.
    h.d.press(KeyEvent::new(KeyCode::Char('C'), KeyModifiers::SHIFT));
    h.d.draw();
    assert!(h.d.shows("Make card"));
    h.d.typed("Quit front :: Quit back");
    h.d.draw();
    assert!(h.d.shows("1 card ready"));

    // Quit via try_quit (the Ctrl-Q quit path); the card draft must be saved before exiting.
    assert!(h.d.app.has_active_outline_draft());
    assert!(
        h.d.app.try_quit(),
        "try_quit should succeed after saving card draft; msg: {}",
        h.d.app.msg
    );
    assert!(!h.d.app.has_active_outline_draft());
    let session = store(&mut h.d)
        .study_session(chrono::Local::now().timestamp(), StudyFilter::All)
        .unwrap();
    assert_eq!(session.due_count(), 1, "card draft must be saved on quit");
    assert_eq!(session.due_cards()[0].prompt, "Quit front");
    assert_eq!(session.due_cards()[0].answer, "Quit back");
}

#[test]
fn empty_card_draft_discarded_cleanly_on_quit() {
    let mut h = harness("empty-card-draft-quit");
    let today_id = today();
    store(&mut h.d)
        .create_note_with_text(
            Place {
                parent: Some(today_id),
                after: None,
            },
            "Source note for blank card draft",
        )
        .unwrap();

    h.d.key(KeyCode::Char('t'));
    h.d.draw();
    h.d.press(KeyEvent::new(KeyCode::Char('C'), KeyModifiers::SHIFT));
    h.d.draw();
    assert!(h.d.shows("Make card"));

    // Leave the card draft blank and quit; it must be discarded cleanly without saving an empty card.
    assert!(
        h.d.app.try_quit(),
        "try_quit with a blank card draft should exit cleanly; msg: {}",
        h.d.app.msg
    );
    assert!(!h.d.app.has_active_outline_draft());
    let session = store(&mut h.d)
        .study_session(chrono::Local::now().timestamp(), StudyFilter::All)
        .unwrap();
    assert_eq!(session.due_count(), 0);
}

#[test]
fn card_draft_stays_open_across_day_change_and_paired_view() {
    let mut h = harness("card-draft-day-and-paired");
    let today_id = today();
    store(&mut h.d)
        .create_note_with_text(
            Place {
                parent: Some(today_id),
                after: None,
            },
            "Source note for day change",
        )
        .unwrap();

    h.d.key(KeyCode::Char('t'));
    h.d.draw();
    h.d.press(KeyEvent::new(KeyCode::Char('C'), KeyModifiers::SHIFT));
    h.d.typed("Keep me :: Across day and pair");
    h.d.draw();
    assert!(h.d.shows("Make card"));
    assert!(h.d.shows("Keep me :: Across day and pair"));

    // Simulate a day change while the card draft is open.
    let tomorrow = chrono::Local::now().date_naive() + chrono::Duration::days(1);
    h.d.app.open_outline_for_date_for_test(tomorrow).unwrap();
    h.d.draw();
    assert!(
        h.d.shows("Make card") && h.d.shows("Keep me :: Across day and pair"),
        "card draft must stay open across a day change"
    );

    // Prepare Outline in paired view while the card draft is open.
    h.d.app.prepare_paired_view(DeskView::Outline).unwrap();
    h.d.draw();
    assert!(
        h.d.shows("Make card") && h.d.shows("Keep me :: Across day and pair"),
        "card draft must stay open when preparing paired view"
    );
}

#[test]
fn rc36_cr253_022_edit_and_save_first_option_without_pressing_1_preserves_cards() {
    let (mut h, note, first_cards, _second_cards) =
        card_set_conflict_between("rc36-cr253-022", "quote :: not a card", true, "Q :: A");
    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(h.d.shows("Card conflict"));

    // Press 'e' directly (without pressing '1') and immediately save unchanged option 1.
    h.d.key(KeyCode::Char('e'));
    h.d.key(KeyCode::Enter);
    h.d.draw();
    assert!(
        !h.d.shows("Card conflict"),
        "conflict should resolve, msg: {}",
        h.d.app.msg
    );

    let session = store(&mut h.d)
        .study_session(chrono::Local::now().timestamp(), StudyFilter::All)
        .unwrap();
    let due_for_note: Vec<_> = session
        .due_cards()
        .iter()
        .filter(|c| c.key.node == note)
        .collect();
    assert_eq!(
        due_for_note.len(),
        first_cards.len(),
        "saved card set should preserve option 1 card count"
    );
    let actual: Vec<_> = due_for_note
        .iter()
        .map(|c| (c.prompt.as_str(), c.answer.as_str()))
        .collect();
    let expected: Vec<_> = first_cards
        .iter()
        .map(|c| (c.prompt.as_str(), c.answer.as_str()))
        .collect();
    assert_eq!(
        actual, expected,
        "saving option 1 via e+Enter must preserve preferred_cards without rebuilding from plain text"
    );
}

#[test]
fn rc36_cr253_029_refresh_hides_answer_when_same_card_key_text_changes() {
    let mut h = harness("rc36-cr253-029");
    h.d.key(KeyCode::Char('n'));
    h.d.typed("Front A :: Back A");
    h.d.key(KeyCode::Enter);
    let node = store(&mut h.d)
        .outline_children(Some(today()), 0, 16)
        .unwrap()[0]
        .row
        .id;

    h.d.app.switch_desk_view(DeskView::Study);
    h.d.key(KeyCode::Char(' '));
    h.d.draw();
    assert!(h.d.shows("Back A"), "answer should be revealed after Space");

    // Edit the same note in place so CardKey stays identical while prompt/answer change.
    store(&mut h.d).set_note(node, "Front B :: Back B").unwrap();
    h.d.key(KeyCode::Char('r'));
    h.d.draw();
    assert!(
        h.d.shows("Front B"),
        "refreshed prompt should show updated text"
    );
    assert!(
        !h.d.shows("Back B"),
        "updated answer must start hidden after card text changes"
    );
}

#[test]
fn rc36_cr253_038_refresh_updates_attached_review_count_on_open_conflict() {
    let mut h = harness("rc36-cr253-038");
    let dir1 = tempfile::tempdir().unwrap();
    let dir2 = tempfile::tempdir().unwrap();
    let mut peer1 = PagedBrain::open(dir1.path(), 11).unwrap();
    let mut peer2 = PagedBrain::open(dir2.path(), 22).unwrap();

    let today_id = today();
    let base = peer1
        .append(Edit {
            id: OpId {
                clock: 1,
                device: 11,
            },
            dependencies: BTreeSet::new(),
            change: Change::Create {
                node: today_id,
                place: Place::default(),
            },
        })
        .unwrap();
    peer2.import(&base).unwrap();
    store(&mut h.d).import(&base).unwrap();

    let token = OpId {
        clock: 2,
        device: 11,
    };
    let create = peer1
        .append(Edit {
            id: token,
            dependencies: BTreeSet::from([OpId {
                clock: 1,
                device: 11,
            }]),
            change: Change::CreateWithText {
                place: Place {
                    parent: Some(today_id),
                    after: None,
                },
                text: "Capital :: Paris".into(),
                tag: None,
            },
        })
        .unwrap();
    peer2.import(&create).unwrap();
    store(&mut h.d).import(&create).unwrap();

    let v1 = peer1
        .append(Edit {
            id: OpId {
                clock: 3,
                device: 11,
            },
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "Capital :: Paris, France".into(),
            },
        })
        .unwrap();
    let v2 = peer2
        .append(Edit {
            id: OpId {
                clock: 3,
                device: 22,
            },
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "Capital :: City of Paris".into(),
            },
        })
        .unwrap();
    store(&mut h.d).import(&v1).unwrap();
    store(&mut h.d).import(&v2).unwrap();

    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(h.d.shows("Card conflict"));
    assert!(!h.d.shows("1 prior review kept"));

    // Import a review event for this conflicted item without changing conflict versions.
    let key = peer1
        .study_session(chrono::Local::now().timestamp(), StudyFilter::All)
        .unwrap()
        .next_due()
        .unwrap()
        .key;
    let past = chrono::DateTime::from_timestamp(1_600_000_000, 0)
        .unwrap()
        .fixed_offset();
    let review = grimoire_brain::review::Review::capture(key, 4, past, None).unwrap();
    let u_rev = peer1
        .append(Edit {
            id: OpId {
                clock: 4,
                device: 11,
            },
            dependencies: BTreeSet::from([OpId {
                clock: 3,
                device: 11,
            }]),
            change: Change::ReviewCard { review },
        })
        .unwrap();
    store(&mut h.d).import(&u_rev).unwrap();
    h.d.key(KeyCode::Char('r'));
    h.d.draw();
    assert!(
        h.d.shows("1 prior review kept"),
        "refresh must update attached_reviews on the open conflict"
    );
}

#[test]
fn rc36_cr253_023_conflict_paste_preserves_newlines() {
    let (mut h, note, _, _) = card_set_conflict("rc36-cr253-023");
    h.d.app.switch_desk_view(DeskView::Study);
    h.d.key(KeyCode::Char('e'));
    // Clear prefilled text and paste two card lines separated by a newline.
    for _ in 0..80 {
        h.d.key(KeyCode::Backspace);
        h.d.key(KeyCode::Delete);
    }
    h.d.app
        .paste_desk("First Q :: First A\nSecond Q :: Second A");
    h.d.key(KeyCode::Enter);
    h.d.draw();

    let session = store(&mut h.d)
        .study_session(chrono::Local::now().timestamp(), StudyFilter::All)
        .unwrap();
    let cards: Vec<_> = session
        .due_cards()
        .iter()
        .filter(|c| c.key.node == note)
        .collect();
    assert_eq!(cards.len(), 1);
    assert_eq!(
        cards[0].answer, "First A\nSecond Q :: Second A",
        "pasted multiline text must preserve newlines"
    );
}

/// The window goes while two versions of a card are being made into one.
#[test]
fn the_text_written_for_a_conflict_survives_the_window() {
    for typed in ["", "Whose lamp is it?"] {
        let tag = format!("conflict-window-{}", typed.len());
        let (mut h, _, _, _) = card_set_conflict(&tag);
        h.d.app.switch_desk_view(DeskView::Study);
        h.d.key(KeyCode::Char('1'));
        h.d.app.paste_desk(typed);
        assert!(h.d.app.prepare_sync_after_close(), "{}", h.d.app.msg);
        let project = project::Project::load(&h.d.root).unwrap();
        let found = grimoire_core::recovery::pending(&project);
        let kept = found
            .iter()
            .filter(|p| p.text.contains("Whose lamp is it?"));
        assert_eq!(kept.count(), usize::from(!typed.is_empty()));
        assert_eq!(found.len(), usize::from(!typed.is_empty()));
    }
}

#[test]
fn rc36_cr252_007_conflict_allows_saving_blank_empty_card_set_option() {
    let (mut h, note, _, _) = card_set_conflict_between("rc36-cr252-007", "", true, "Q :: A");
    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(h.d.shows("Card conflict"));

    h.d.key(KeyCode::Char('1'));
    h.d.key(KeyCode::Enter);
    h.d.draw();
    assert!(
        !h.d.app.msg.contains("cannot be blank"),
        "picking the blank no-cards option must not fail with blank error: {}",
        h.d.app.msg
    );
    assert!(
        !h.d.shows("Card conflict"),
        "conflict must resolve when saving blank no-cards option"
    );
    let session = store(&mut h.d)
        .study_session(chrono::Local::now().timestamp(), StudyFilter::All)
        .unwrap();
    assert!(
        session.due_cards().iter().all(|c| c.key.node != note),
        "blank no-cards option must leave 0 due cards for the note"
    );
}

#[test]
fn rc36_cr253_039_conflict_versions_changed_preserves_editor_draft() {
    let mut h = harness("rc36-cr253-039");
    let dir1 = tempfile::tempdir().unwrap();
    let dir2 = tempfile::tempdir().unwrap();
    let dir3 = tempfile::tempdir().unwrap();
    let mut peer1 = PagedBrain::open(dir1.path(), 101).unwrap();
    let mut peer2 = PagedBrain::open(dir2.path(), 202).unwrap();
    let mut peer3 = PagedBrain::open(dir3.path(), 303).unwrap();

    let today_id = today();
    let base = peer1
        .append(Edit {
            id: OpId {
                clock: 1,
                device: 101,
            },
            dependencies: BTreeSet::new(),
            change: Change::Create {
                node: today_id,
                place: Place::default(),
            },
        })
        .unwrap();
    for p in [&mut peer2, &mut peer3] {
        p.import(&base).unwrap();
    }
    store(&mut h.d).import(&base).unwrap();

    let token = OpId {
        clock: 2,
        device: 101,
    };
    let create = peer1
        .append(Edit {
            id: token,
            dependencies: BTreeSet::from([OpId {
                clock: 1,
                device: 101,
            }]),
            change: Change::CreateWithText {
                place: Place {
                    parent: Some(today_id),
                    after: None,
                },
                text: "River :: Thames".into(),
                tag: None,
            },
        })
        .unwrap();
    for p in [&mut peer2, &mut peer3] {
        p.import(&create).unwrap();
    }
    store(&mut h.d).import(&create).unwrap();

    let v1 = peer1
        .append(Edit {
            id: OpId {
                clock: 3,
                device: 101,
            },
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "River :: The Thames".into(),
            },
        })
        .unwrap();
    let v2 = peer2
        .append(Edit {
            id: OpId {
                clock: 3,
                device: 202,
            },
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "River :: River Thames".into(),
            },
        })
        .unwrap();
    store(&mut h.d).import(&v1).unwrap();
    store(&mut h.d).import(&v2).unwrap();

    h.d.app.switch_desk_view(DeskView::Study);
    h.d.key(KeyCode::Char('e'));
    for _ in 0..40 {
        h.d.key(KeyCode::Backspace);
        h.d.key(KeyCode::Delete);
    }
    h.d.typed("My careful draft :: Kept");

    // A third peer's edit arrives before Enter.
    let v3 = peer3
        .append(Edit {
            id: OpId {
                clock: 3,
                device: 303,
            },
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "River :: Thames Estuary".into(),
            },
        })
        .unwrap();
    store(&mut h.d).import(&v3).unwrap();

    h.d.key(KeyCode::Enter);
    h.d.draw();
    assert!(
        h.d.app.msg.contains("Newer versions arrived"),
        "expected newer versions error, got: {}",
        h.d.app.msg
    );
    // Picker shows the new version; pressing 'e' returns to the preserved draft.
    assert!(h.d.shows("Thames Estuary"));
    h.d.key(KeyCode::Char('e'));
    h.d.draw();
    assert!(
        h.d.shows("My careful draft :: Kept"),
        "writer's draft must be preserved when reopening editor after ConflictVersionsChanged"
    );
}

#[test]
fn rc36_cr253_040_repeat_s_key_does_not_defer_or_restore_conflict() {
    let (mut h, _, _, _) = card_set_conflict("rc36-cr253-040");
    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(h.d.shows("Card conflict"));

    let mut repeat_s = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE);
    repeat_s.kind = ratatui::crossterm::event::KeyEventKind::Repeat;
    h.d.press(repeat_s);
    h.d.draw();
    assert!(
        h.d.shows("Card conflict"),
        "key-repeat 's' must not defer the conflict"
    );

    // Real press defers it.
    h.d.key(KeyCode::Char('s'));
    h.d.draw();
    assert!(!h.d.shows("Card conflict"));

    // Repeat 's' must not restore it.
    h.d.press(repeat_s);
    h.d.draw();
    assert!(
        !h.d.shows("Card conflict"),
        "key-repeat 's' must not restore deferred conflicts"
    );
}

#[test]
fn rc36_cr253_041_restore_s_only_restores_conflicts_in_current_filter() {
    let mut h = harness("rc36-cr253-041");
    let dir1 = tempfile::tempdir().unwrap();
    let dir2 = tempfile::tempdir().unwrap();
    let mut peer1 = PagedBrain::open(dir1.path(), 101).unwrap();
    let mut peer2 = PagedBrain::open(dir2.path(), 202).unwrap();

    let today_id = today();
    let base = peer1
        .append(Edit {
            id: OpId {
                clock: 1,
                device: 101,
            },
            dependencies: BTreeSet::new(),
            change: Change::Create {
                node: today_id,
                place: Place::default(),
            },
        })
        .unwrap();
    peer2.import(&base).unwrap();
    store(&mut h.d).import(&base).unwrap();

    // Create a tag note #alpha.
    let tag_op = OpId {
        clock: 2,
        device: 101,
    };
    let tag_node = NodeId::Note(tag_op);
    let u_tag = peer1
        .append(Edit {
            id: tag_op,
            dependencies: BTreeSet::from([OpId {
                clock: 1,
                device: 101,
            }]),
            change: Change::CreateWithText {
                place: Place {
                    parent: Some(today_id),
                    after: None,
                },
                text: "alpha".into(),
                tag: None,
            },
        })
        .unwrap();
    peer2.import(&u_tag).unwrap();
    store(&mut h.d).import(&u_tag).unwrap();

    // Conflict A (tagged #alpha) and Conflict B (untagged).
    let tok_a = OpId {
        clock: 3,
        device: 101,
    };
    let u_a = peer1
        .append(Edit {
            id: tok_a,
            dependencies: BTreeSet::from([tag_op]),
            change: Change::CreateWithText {
                place: Place {
                    parent: Some(today_id),
                    after: None,
                },
                text: "AlphaQ :: A".into(),
                tag: Some(tag_node),
            },
        })
        .unwrap();
    let tok_b = OpId {
        clock: 4,
        device: 101,
    };
    let u_b = peer1
        .append(Edit {
            id: tok_b,
            dependencies: BTreeSet::from([tok_a]),
            change: Change::CreateWithText {
                place: Place {
                    parent: Some(today_id),
                    after: None,
                },
                text: "BetaQ :: B".into(),
                tag: None,
            },
        })
        .unwrap();
    for u in [&u_a, &u_b] {
        peer2.import(u).unwrap();
        store(&mut h.d).import(u).unwrap();
    }

    for (clock, tok, t1, t2) in [
        (5, tok_a, "AlphaQ :: A1", "AlphaQ :: A2"),
        (6, tok_b, "BetaQ :: B1", "BetaQ :: B2"),
    ] {
        let e1 = peer1
            .append(Edit {
                id: OpId { clock, device: 101 },
                dependencies: BTreeSet::from([tok]),
                change: Change::EditText {
                    token: tok,
                    text: t1.into(),
                },
            })
            .unwrap();
        let e2 = peer2
            .append(Edit {
                id: OpId { clock, device: 202 },
                dependencies: BTreeSet::from([tok]),
                change: Change::EditText {
                    token: tok,
                    text: t2.into(),
                },
            })
            .unwrap();
        store(&mut h.d).import(&e1).unwrap();
        store(&mut h.d).import(&e2).unwrap();
    }

    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(h.d.shows("Card conflict"));
    // Defer both conflicts.
    h.d.key(KeyCode::Char('s'));
    h.d.key(KeyCode::Char('s'));
    h.d.draw();
    assert!(!h.d.shows("Card conflict"));

    // Filter to #alpha and press 's' to restore only the #alpha conflict.
    h.d.key(KeyCode::Char('f'));
    h.d.typed("#alpha");
    h.d.key(KeyCode::Enter);
    h.d.key(KeyCode::Char('s'));
    h.d.draw();
    assert!(h.d.shows("AlphaQ"), "alpha conflict should be restored");

    // Defer #alpha again, then clear filter: Beta must STILL be deferred.
    h.d.key(KeyCode::Char('s'));
    h.d.key(KeyCode::Char('f'));
    h.d.key(KeyCode::End);
    for _ in 0..10 {
        h.d.key(KeyCode::Backspace);
    }
    h.d.key(KeyCode::Enter);
    h.d.draw();
    assert!(
        !h.d.shows("BetaQ"),
        "restoring inside #alpha filter must not clear deferred conflicts outside that filter"
    );
}

#[test]
fn rc36_cr258_4954421360_conflict_reload_preserves_empty_card_set_on_unchanged_draft() {
    let mut h = harness("rc36-cr258-4954421360");
    let dir1 = tempfile::tempdir().unwrap();
    let dir2 = tempfile::tempdir().unwrap();
    let dir3 = tempfile::tempdir().unwrap();
    let mut peer1 = PagedBrain::open(dir1.path(), 101).unwrap();
    let mut peer2 = PagedBrain::open(dir2.path(), 202).unwrap();
    let mut peer3 = PagedBrain::open(dir3.path(), 303).unwrap();

    let day = NodeId::Today(NaiveDate::from_ymd_opt(2026, 12, 14).unwrap());
    let created = OpId {
        clock: 1,
        device: 101,
    };
    let token = OpId {
        clock: 2,
        device: 101,
    };
    let note = NodeId::Note(token);

    let base = peer1
        .append(Edit {
            id: created,
            dependencies: BTreeSet::new(),
            change: Change::Create {
                node: day,
                place: Place::default(),
            },
        })
        .unwrap();
    for p in [&mut peer2, &mut peer3] {
        p.import(&base).unwrap();
    }
    store(&mut h.d).import(&base).unwrap();

    let quote = "Quote with :: separator";
    let create = peer1
        .append(Edit {
            id: token,
            dependencies: BTreeSet::from([created]),
            change: Change::CreateWithText {
                place: Place {
                    parent: Some(day),
                    after: None,
                },
                text: quote.into(),
                tag: None,
            },
        })
        .unwrap();
    for p in [&mut peer2, &mut peer3] {
        p.import(&create).unwrap();
    }
    store(&mut h.d).import(&create).unwrap();

    let card_edit = |id: OpId, text: &str, cards: Vec<Card>| Edit {
        id,
        dependencies: BTreeSet::from([token]),
        change: Change::NoteCards {
            node: note,
            content: Box::new(Change::EditText {
                token,
                text: text.into(),
            }),
            cards,
            added_links: BTreeSet::new(),
        },
    };
    let a = OpId {
        clock: 10,
        device: 101,
    };
    let b = OpId {
        clock: 10,
        device: 202,
    };
    let c = OpId {
        clock: 10,
        device: 303,
    };
    // Peer 1 saves an explicitly empty card set for the quote containing `::`.
    let e1 = peer1.append(card_edit(a, quote, Vec::new())).unwrap();
    // Peer 2 concurrently saves a parsed card on the same note, creating a conflict.
    let e2 = peer2
        .append(card_edit(
            b,
            CLOZE,
            grimoire_brain::review::cards_for_text(CLOZE, &[], b),
        ))
        .unwrap();
    store(&mut h.d).import(&e1).unwrap();
    store(&mut h.d).import(&e2).unwrap();

    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(h.d.shows("Card conflict"));
    assert!(h.d.shows("Quote with :: separator (no cards)"));
    // Option 1 is peer 1's empty card set ("Quote with :: separator (no cards)").
    h.d.key(KeyCode::Char('1'));

    // Before saving, peer 3 adds a third competing version so saving hits ConflictVersionsChanged.
    let third = "Other :: Version";
    let e3 = peer3
        .append(card_edit(
            c,
            third,
            grimoire_brain::review::cards_for_text(third, &[], c),
        ))
        .unwrap();
    store(&mut h.d).import(&e3).unwrap();

    // First save fails with ConflictVersionsChanged and reloads while retaining draft.
    h.d.key(KeyCode::Enter);
    assert!(
        h.d.app.msg.contains("Newer versions arrived"),
        "expected ConflictVersionsChanged notice, got: {}",
        h.d.app.msg
    );

    // Re-enter edit mode with the retained draft and save: it must keep the empty
    // card set instead of reparsing "Quote with :: separator" into a card.
    h.d.key(KeyCode::Char('e'));
    h.d.key(KeyCode::Enter);
    assert!(store(&mut h.d).study_conflicts().unwrap().is_empty());

    assert!(
        due_card_ids(&mut h, note).is_empty(),
        "retrying an unchanged no-cards option after ConflictVersionsChanged must keep the empty card set"
    );
    assert_eq!(store(&mut h.d).note(note).unwrap().unwrap(), quote);
}

#[test]
fn rc36_nrev_142_002_refresh_preserves_conflict_draft_across_view_switch() {
    let mut h = harness("rc36-nrev-142-002");
    let dir1 = tempfile::tempdir().unwrap();
    let dir2 = tempfile::tempdir().unwrap();
    let dir3 = tempfile::tempdir().unwrap();
    let mut peer1 = PagedBrain::open(dir1.path(), 101).unwrap();
    let mut peer2 = PagedBrain::open(dir2.path(), 202).unwrap();
    let mut peer3 = PagedBrain::open(dir3.path(), 303).unwrap();

    let day = NodeId::Today(NaiveDate::from_ymd_opt(2026, 12, 14).unwrap());
    let created = OpId {
        clock: 1,
        device: 101,
    };
    let token = OpId {
        clock: 2,
        device: 101,
    };
    let note = NodeId::Note(token);

    let base = peer1
        .append(Edit {
            id: created,
            dependencies: BTreeSet::new(),
            change: Change::Create {
                node: day,
                place: Place::default(),
            },
        })
        .unwrap();
    for p in [&mut peer2, &mut peer3] {
        p.import(&base).unwrap();
    }
    store(&mut h.d).import(&base).unwrap();

    let quote = "Quote with :: separator";
    let create = peer1
        .append(Edit {
            id: token,
            dependencies: BTreeSet::from([created]),
            change: Change::CreateWithText {
                place: Place {
                    parent: Some(day),
                    after: None,
                },
                text: quote.into(),
                tag: None,
            },
        })
        .unwrap();
    for p in [&mut peer2, &mut peer3] {
        p.import(&create).unwrap();
    }
    store(&mut h.d).import(&create).unwrap();

    let card_edit = |id: OpId, text: &str, cards: Vec<Card>| Edit {
        id,
        dependencies: BTreeSet::from([token]),
        change: Change::NoteCards {
            node: note,
            content: Box::new(Change::EditText {
                token,
                text: text.into(),
            }),
            cards,
            added_links: BTreeSet::new(),
        },
    };
    let a = OpId {
        clock: 10,
        device: 101,
    };
    let b = OpId {
        clock: 10,
        device: 202,
    };
    let c = OpId {
        clock: 10,
        device: 303,
    };
    // Peer 1 saves an explicitly empty card set for the quote containing `::`.
    let e1 = peer1.append(card_edit(a, quote, Vec::new())).unwrap();
    // Peer 2 concurrently saves a parsed card on the same note, creating a conflict.
    let e2 = peer2
        .append(card_edit(
            b,
            CLOZE,
            grimoire_brain::review::cards_for_text(CLOZE, &[], b),
        ))
        .unwrap();
    store(&mut h.d).import(&e1).unwrap();
    store(&mut h.d).import(&e2).unwrap();

    // Open Study in Solo, pick option 1 (empty card set), and start editing.
    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(h.d.shows("Card conflict"));
    assert!(h.d.shows("Quote with :: separator (no cards)"));
    h.d.key(KeyCode::Char('1'));
    // Add custom text so we verify exact draft text survives a view-switch refresh.
    h.d.key(KeyCode::End);
    h.d.typed(" draft");
    h.d.draw();
    assert!(h.d.shows("Quote with :: separator draft"));

    // Switch to Write without saving, import a third competing version, then switch back to Study.
    h.d.app.switch_desk_view(DeskView::Write);
    let third = "Other :: Version";
    let e3 = peer3
        .append(card_edit(
            c,
            third,
            grimoire_brain::review::cards_for_text(third, &[], c),
        ))
        .unwrap();
    store(&mut h.d).import(&e3).unwrap();

    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(
        h.d.shows("Other :: Version"),
        "switching back to Study must list the newly imported third version"
    );
    // Review must be required before saving against the changed versions.
    h.d.key(KeyCode::Enter);
    assert!(
        !store(&mut h.d).study_conflicts().unwrap().is_empty(),
        "refresh with changed versions must leave edit mode so Enter does not save before review"
    );

    // Pressing 'e' restores the exact draft typed before switching away.
    h.d.key(KeyCode::Char('e'));
    h.d.draw();
    assert!(
        h.d.shows("Quote with :: separator draft"),
        "pressing e after view-switch refresh must restore the exact draft"
    );
}

#[test]
fn cr258_arch_1_superseded_pick_keeps_draft_and_refuses_silent_card_rebuild() {
    let mut h = harness("cr258-arch-1");
    let dir1 = tempfile::tempdir().unwrap();
    let dir2 = tempfile::tempdir().unwrap();
    let mut peer1 = PagedBrain::open(dir1.path(), 101).unwrap();
    let mut peer2 = PagedBrain::open(dir2.path(), 202).unwrap();

    let day = NodeId::Today(NaiveDate::from_ymd_opt(2026, 12, 14).unwrap());
    let created = OpId {
        clock: 1,
        device: 101,
    };
    let token = OpId {
        clock: 2,
        device: 101,
    };
    let note = NodeId::Note(token);

    let base = peer1
        .append(Edit {
            id: created,
            dependencies: BTreeSet::new(),
            change: Change::Create {
                node: day,
                place: Place::default(),
            },
        })
        .unwrap();
    peer2.import(&base).unwrap();
    store(&mut h.d).import(&base).unwrap();

    let created_note = peer1
        .append(Edit {
            id: token,
            dependencies: BTreeSet::from([created]),
            change: Change::Create {
                node: note,
                place: Place {
                    parent: Some(day),
                    after: None,
                },
            },
        })
        .unwrap();
    peer2.import(&created_note).unwrap();
    store(&mut h.d).import(&created_note).unwrap();

    let quote = "Quote with :: separator";
    let card_edit = |id: OpId, deps: BTreeSet<OpId>, text: &str, cards: Vec<Card>| Edit {
        id,
        dependencies: deps,
        change: Change::NoteCards {
            node: note,
            content: Box::new(Change::EditText {
                token,
                text: text.into(),
            }),
            cards,
            added_links: BTreeSet::new(),
        },
    };
    let a = OpId {
        clock: 10,
        device: 101,
    };
    let b = OpId {
        clock: 10,
        device: 202,
    };
    let a_next = OpId {
        clock: 11,
        device: 101,
    };
    // Peer 1 saves an explicitly empty card set for the quote containing `::`.
    let e1 = peer1
        .append(card_edit(a, BTreeSet::from([token]), quote, Vec::new()))
        .unwrap();
    // Peer 2 concurrently saves a parsed card on the same note, creating a conflict.
    let e2 = peer2
        .append(card_edit(
            b,
            BTreeSet::from([token]),
            CLOZE,
            grimoire_brain::review::cards_for_text(CLOZE, &[], b),
        ))
        .unwrap();
    store(&mut h.d).import(&e1).unwrap();
    store(&mut h.d).import(&e2).unwrap();

    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(h.d.shows("Card conflict"));
    assert!(h.d.shows("Quote with :: separator (no cards)"));
    // Pick option 1: peer 1's empty card set.
    h.d.key(KeyCode::Char('1'));

    // Peer 1 supersedes its own pick with a newer version while peer 2 still conflicts.
    let e1_superseded = peer1
        .append(card_edit(
            a_next,
            BTreeSet::from([a]),
            "Superseding :: Version",
            grimoire_brain::review::cards_for_text("Superseding :: Version", &[], a_next),
        ))
        .unwrap();
    store(&mut h.d).import(&e1_superseded).unwrap();

    // First save fails with ConflictVersionsChanged and keeps the recovered draft text.
    h.d.key(KeyCode::Enter);
    assert!(
        h.d.app.msg.contains("Newer versions arrived"),
        "expected ConflictVersionsChanged notice, got: {}",
        h.d.app.msg
    );

    // Reopening the retained draft with E and pressing Enter must NOT silently save and
    // derive cards from the superseded no-cards pick.
    h.d.key(KeyCode::Char('e'));
    h.d.key(KeyCode::Enter);
    assert!(
        !store(&mut h.d).study_conflicts().unwrap().is_empty(),
        "reopening a superseded pick with E and pressing Enter must not silently resolve and derive cards"
    );
    assert!(
        due_card_ids(&mut h, note).is_empty(),
        "superseded no-cards pick must not silently create study cards"
    );

    // Exit edit mode and explicitly press B to rebuild cards from the retained draft text.
    h.d.key(KeyCode::Esc);
    h.d.key(KeyCode::Char('b'));
    assert!(
        store(&mut h.d).study_conflicts().unwrap().is_empty(),
        "explicit B must resolve conflict using the retained draft text"
    );
    assert_eq!(
        store(&mut h.d).note(note).unwrap().unwrap(),
        quote,
        "retained draft text must never be lost"
    );
    assert!(
        !due_card_ids(&mut h, note).is_empty(),
        "explicit B must rebuild cards from the retained draft text"
    );
}

/// Three peers saving card versions of one note: returns the harness, the
/// note, its text token, and the three peers' brains (devices 101, 202, 303),
/// each holding the day and the note.
fn three_peer_note(
    tag: &str,
) -> (
    StudyHarness,
    NodeId,
    OpId,
    [(PagedBrain, tempfile::TempDir); 3],
) {
    let mut h = harness(tag);
    let mut peers = [101u64, 202, 303].map(|device| {
        let dir = tempfile::tempdir().unwrap();
        (PagedBrain::open(dir.path(), device).unwrap(), dir)
    });
    let day = NodeId::Today(NaiveDate::from_ymd_opt(2026, 12, 14).unwrap());
    let created = OpId {
        clock: 1,
        device: 101,
    };
    let token = OpId {
        clock: 2,
        device: 101,
    };
    let note = NodeId::Note(token);
    let base = peers[0]
        .0
        .append(Edit {
            id: created,
            dependencies: BTreeSet::new(),
            change: Change::Create {
                node: day,
                place: Place::default(),
            },
        })
        .unwrap();
    let created_note = peers[0]
        .0
        .append(Edit {
            id: token,
            dependencies: BTreeSet::from([created]),
            change: Change::Create {
                node: note,
                place: Place {
                    parent: Some(day),
                    after: None,
                },
            },
        })
        .unwrap();
    for edits in [&base, &created_note] {
        for (peer, _) in &mut peers[1..] {
            peer.import(edits).unwrap();
        }
        store(&mut h.d).import(edits).unwrap();
    }
    (h, note, token, peers)
}

fn note_cards_edit(
    note: NodeId,
    token: OpId,
    id: OpId,
    deps: BTreeSet<OpId>,
    text: &str,
    cards: Vec<Card>,
) -> Edit {
    Edit {
        id,
        dependencies: deps,
        change: Change::NoteCards {
            node: note,
            content: Box::new(Change::EditText {
                token,
                text: text.into(),
            }),
            cards,
            added_links: BTreeSet::new(),
        },
    }
}

fn press_version_from(h: &mut StudyHarness, device: u64) {
    let digit = (1..=9u8)
        .find(|i| h.d.shows(&format!("{i}. [device {device}")))
        .unwrap_or_else(|| panic!("no conflict version from device {device}"));
    h.d.key(KeyCode::Char(char::from(b'0' + digit)));
}

#[test]
fn cr261_4967621010_edited_draft_is_not_called_superseded_when_its_pick_remains() {
    let (mut h, note, token, mut peers) = three_peer_note("cr261-010");
    let a = OpId {
        clock: 10,
        device: 101,
    };
    let b = OpId {
        clock: 10,
        device: 202,
    };
    let c = OpId {
        clock: 10,
        device: 303,
    };
    let a_text = "Version A :: answer";
    let e1 = peers[0]
        .0
        .append(note_cards_edit(
            note,
            token,
            a,
            BTreeSet::from([token]),
            a_text,
            grimoire_brain::review::cards_for_text(a_text, &[], a),
        ))
        .unwrap();
    let e2 = peers[1]
        .0
        .append(note_cards_edit(
            note,
            token,
            b,
            BTreeSet::from([token]),
            CLOZE,
            grimoire_brain::review::cards_for_text(CLOZE, &[], b),
        ))
        .unwrap();
    store(&mut h.d).import(&e1).unwrap();
    store(&mut h.d).import(&e2).unwrap();

    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(h.d.shows("Card conflict"));
    // Pick version A, then edit the draft.
    press_version_from(&mut h, 101);
    h.d.key(KeyCode::End);
    h.d.typed(" edited");

    // An independent version C arrives; A is still one of the versions.
    let c_text = "Version C :: other";
    let e3 = peers[2]
        .0
        .append(note_cards_edit(
            note,
            token,
            c,
            BTreeSet::from([token]),
            c_text,
            grimoire_brain::review::cards_for_text(c_text, &[], c),
        ))
        .unwrap();
    store(&mut h.d).import(&e3).unwrap();

    h.d.key(KeyCode::Enter);
    assert!(
        h.d.app.msg.contains("Newer versions arrived"),
        "expected the newer-versions notice, got: {}",
        h.d.app.msg
    );
    assert!(
        !h.d.shows("pick was superseded"),
        "version A is still offered, so the edited draft's pick was not superseded"
    );

    // Saving the edited draft now works and keeps the writer's words.
    h.d.key(KeyCode::Char('e'));
    h.d.key(KeyCode::Enter);
    assert!(
        !h.d.app.msg.contains("superseded"),
        "saving the edited draft must not report a superseded pick, got: {}",
        h.d.app.msg
    );
    assert!(store(&mut h.d).study_conflicts().unwrap().is_empty());
    assert!(
        store(&mut h.d)
            .note(note)
            .unwrap()
            .unwrap()
            .contains("edited"),
        "the edited draft is what gets saved"
    );
}

#[test]
fn cr261_4967621023_b_rebuilds_a_kept_blank_no_cards_draft() {
    let (mut h, note, token, mut peers) = three_peer_note("cr261-023");
    let a = OpId {
        clock: 10,
        device: 101,
    };
    let b = OpId {
        clock: 10,
        device: 202,
    };
    let a_next = OpId {
        clock: 11,
        device: 101,
    };
    // Peer 1 saves a blank version with no cards; peer 2 saves a card.
    let e1 = peers[0]
        .0
        .append(note_cards_edit(
            note,
            token,
            a,
            BTreeSet::from([token]),
            "",
            Vec::new(),
        ))
        .unwrap();
    let e2 = peers[1]
        .0
        .append(note_cards_edit(
            note,
            token,
            b,
            BTreeSet::from([token]),
            CLOZE,
            grimoire_brain::review::cards_for_text(CLOZE, &[], b),
        ))
        .unwrap();
    store(&mut h.d).import(&e1).unwrap();
    store(&mut h.d).import(&e2).unwrap();

    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    assert!(h.d.shows("Card conflict"));
    press_version_from(&mut h, 101);

    // Peer 1 replaces the blank version with a nonblank one.
    let next_text = "Replacement :: text";
    let e1_next = peers[0]
        .0
        .append(note_cards_edit(
            note,
            token,
            a_next,
            BTreeSet::from([a]),
            next_text,
            grimoire_brain::review::cards_for_text(next_text, &[], a_next),
        ))
        .unwrap();
    store(&mut h.d).import(&e1_next).unwrap();

    h.d.key(KeyCode::Enter);
    assert!(
        h.d.app.msg.contains("Newer versions arrived"),
        "expected the newer-versions notice, got: {}",
        h.d.app.msg
    );
    assert!(h.d.shows("B Rebuild cards"));

    // B saves the kept blank draft: the note resolves to no cards.
    h.d.key(KeyCode::Char('b'));
    assert!(
        !h.d.app.msg.contains("cannot be blank"),
        "B on the kept blank draft must not be refused as blank, got: {}",
        h.d.app.msg
    );
    assert!(store(&mut h.d).study_conflicts().unwrap().is_empty());
    assert_eq!(store(&mut h.d).note(note).unwrap().unwrap(), "");
    assert!(due_card_ids(&mut h, note).is_empty());
}

#[test]
fn cr261_4967621023_b_still_refuses_a_draft_erased_after_the_pick_was_superseded() {
    let (mut h, note, token, mut peers) = three_peer_note("cr261-023-erased");
    let a = OpId {
        clock: 10,
        device: 101,
    };
    let b = OpId {
        clock: 10,
        device: 202,
    };
    let a_next = OpId {
        clock: 11,
        device: 101,
    };
    let a_text = "Short";
    let e1 = peers[0]
        .0
        .append(note_cards_edit(
            note,
            token,
            a,
            BTreeSet::from([token]),
            a_text,
            Vec::new(),
        ))
        .unwrap();
    let e2 = peers[1]
        .0
        .append(note_cards_edit(
            note,
            token,
            b,
            BTreeSet::from([token]),
            CLOZE,
            grimoire_brain::review::cards_for_text(CLOZE, &[], b),
        ))
        .unwrap();
    store(&mut h.d).import(&e1).unwrap();
    store(&mut h.d).import(&e2).unwrap();
    h.d.app.switch_desk_view(DeskView::Study);
    h.d.draw();
    press_version_from(&mut h, 101);
    let next_text = "Replacement :: text";
    let e1_next = peers[0]
        .0
        .append(note_cards_edit(
            note,
            token,
            a_next,
            BTreeSet::from([a]),
            next_text,
            grimoire_brain::review::cards_for_text(next_text, &[], a_next),
        ))
        .unwrap();
    store(&mut h.d).import(&e1_next).unwrap();
    h.d.key(KeyCode::Enter);
    assert!(h.d.app.msg.contains("Newer versions arrived"));

    // Erase the kept draft by hand, then press B: an accidental blank is refused.
    h.d.key(KeyCode::Char('e'));
    h.d.key(KeyCode::End);
    for _ in 0..a_text.len() {
        h.d.key(KeyCode::Backspace);
    }
    h.d.key(KeyCode::Esc);
    h.d.key(KeyCode::Char('b'));
    assert!(
        h.d.app.msg.contains("cannot be blank"),
        "an erased draft must still be refused, got: {}",
        h.d.app.msg
    );
    assert!(!store(&mut h.d).study_conflicts().unwrap().is_empty());
    assert!(
        h.d.shows("B Rebuild cards"),
        "B stays on offer after a refused save"
    );
}
