#![cfg(test)]
#![cfg(all(feature = "runtime", target_os = "linux"))]

//! Brain data written by earlier versions of `loro`, `rusqlite` and `fsrs` must keep opening.
//!
//! `tests/fixtures/old-stores/` holds an invented library that they saved (see its
//! README). These tests open a copy, check every part of it, add to it, close it and open
//! it again. A store cut off in the middle of a save must open too.
//!
//! To make the fixtures again with the code checked out:
//!
//! ```sh
//! WROS_WRITE_OLD_STORES=1 cargo test -p grimoire-brain --features runtime --locked \
//!     --test old_stores -- --ignored write_old_store_fixtures
//! ```
//!
//! To see whether going back works, write with the new code and read with the old one. Every
//! test here reads the folder in `WROS_OLD_STORES` instead of the fixtures, if it's set:
//!
//! ```sh
//! # With the new code: go on with the fixtures as an updated laptop does.
//! WROS_CARRY_ON=/tmp/updated cargo test -p grimoire-brain --features runtime --locked \
//!     --test old_stores -- --ignored carry_on_with_old_stores
//! # With the code of the version to go back to:
//! # (If it has no such test yet, copy this file, `tests/fixtures/old-stores/` and what
//! # `Cargo.toml` says for it there first.)
//! WROS_OLD_STORES=/tmp/updated cargo test -p grimoire-brain --features runtime --locked \
//!     --test old_stores
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, FixedOffset, NaiveDate};
use grimoire_brain::bounded_store::{Direction, PagedBrain};
use grimoire_brain::epub_reference::{
    EpubLocator, EpubPlace, EpubSourceDisplay, EpubSourceReference, EpubSourceTarget, EpubSpan,
    LOCATOR_VERSION, RECORD_VERSION as EPUB_RECORD_VERSION,
};
use grimoire_brain::graph::fields::ValueKind;
use grimoire_brain::graph::items::ItemStatus;
use grimoire_brain::graph::study::StudyFilter;
use grimoire_brain::library::{Edition, EditionKey, Filter, bibliography_for_work};
use grimoire_brain::model::{Builtin, FieldId, NodeId, Place};
use grimoire_brain::pdf_reference::{
    ANCHOR_VERSION, CharSpan, PdfHighlightAnchor, PdfRect, PdfSourceDisplay, PdfSourceReference,
    PdfSourceTarget, RECORD_VERSION as PDF_RECORD_VERSION, TEXT_LAYER_VERSION,
};
use grimoire_brain::review::CardKey;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The library as that code saved it: the journal under `store/` and the device ID. The
/// plain-text `readable/` copies are made again on every open, so they are left out.
const FIXTURE: &str = "library";
/// The SQLite read model that version kept in the machine's cache for that library. It can be
/// rebuilt from the journal, but a new `rusqlite` must still open it or rebuild it.
const CACHE: &str = "cache";
const SUMS: &str = "SHA256SUMS";
const EXPECTED: &str = "expected.json";
const DEVICE: &str = "4242";

const PDF_HASH: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const EPUB_HASH: &str = "2222222222222222222222222222222222222222222222222222222222222222";

const BOOK_TITLE: &str = "The Salt Marsh Year";
const PAGE_A: &str = "Field notes";
const PAGE_B: &str = "Essay draft";
const TAG_PAGE: &str = "Tidal";
const SHARED: &str = "Herons wait longest at the turn of the tide";
const SHARED_EDITED: &str = "Herons wait longest at the slack of the tide";
const CLAIM: &str = "Marsh grass slows the flood";
const SOURCE: &str = "Survey of twelve creeks";
const DELETED: &str = "A line I took back";
const CARD_ONE: &str = "Brackish water :: part salt, part fresh";
const CARD_TWO: &str = "Spartina :: a cordgrass of salt marshes";
const PDF_NOTE: &str = "The flood comes in twice a day.";
const PDF_QUOTE: &str = "The tide turns without a sound.";
const EPUB_NOTE: &str = "Remember the egret.";
const EPUB_QUOTE: &str = "An egret stood in the shallows.";
const TYPE: &str = "Observation";
const FIELD: &str = "Seen on";
const FIELD_VALUE: &str = "2026-11-28";
const RELATIONSHIP: &str = "cites";
const AFTER_CHECKPOINT: &str = "Written after the checkpoint";
const ADDED: &str = "Added after the upgrade";
const UPDATED_PAGE: &str = "After the update";
const UPDATED_NOTE: &str = "Caf\u{e9} \u{1f30a} \u{76d0}\u{8def}, written by the newer version";

/// What the fixture holds, by stored ID. Written beside the fixture when it is made.
#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct Expected {
    made_with: BTreeMap<String, String>,
    today: NodeId,
    page_a: NodeId,
    page_b: NodeId,
    tag_page: NodeId,
    shared: NodeId,
    claim: NodeId,
    source: NodeId,
    deleted: NodeId,
    after_checkpoint: NodeId,
    book: EditionKey,
    pdf_note: NodeId,
    epub_note: NodeId,
    card_one: NodeId,
    card_two: NodeId,
    field: FieldId,
    /// Each card, its reviews' times in seconds, and the first second it is due again.
    reviews: Vec<CardReviews>,
    /// What a newer version put in, when it went on with the fixture.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    added: Vec<(NodeId, String)>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct CardReviews {
    card: CardKey,
    graded_at: Vec<i64>,
    due_from: i64,
}

fn fixtures() -> PathBuf {
    std::env::var_os("WROS_OLD_STORES").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/old-stores"),
        PathBuf::from,
    )
}

/// The versions of the libraries that write what's stored, from `Cargo.lock`.
fn versions() -> BTreeMap<String, String> {
    let lock = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock");
    let lock = fs::read_to_string(lock).unwrap();
    let version = |name: &str| {
        let line = format!("name = \"{name}\"\nversion = \"");
        let (_, rest) = lock.split_once(&line).unwrap();
        rest.split('"').next().unwrap().to_owned()
    };
    ["loro", "rusqlite", "fsrs"]
        .map(|name| (name.to_owned(), version(name)))
        .into()
}

fn time(seconds: i64) -> DateTime<FixedOffset> {
    DateTime::from_timestamp(seconds, 0)
        .unwrap_or_else(|| panic!("time {seconds}"))
        .fixed_offset()
}

fn under(parent: NodeId) -> Place {
    Place {
        parent: Some(parent),
        after: None,
    }
}

fn pdf_reference(edition: EditionKey) -> PdfSourceReference {
    PdfSourceReference {
        version: PDF_RECORD_VERSION,
        target: PdfSourceTarget {
            edition,
            media_sha256: PDF_HASH.into(),
            page_index: 4,
        },
        display: PdfSourceDisplay {
            title: BOOK_TITLE.into(),
            credits: "Ada Fenwick".into(),
            page_label: Some("5".into()),
            page_count: Some(40),
            quote: Some(PDF_QUOTE.into()),
        },
        anchor: Some(PdfHighlightAnchor {
            anchor_version: ANCHOR_VERSION,
            text_layer_version: TEXT_LAYER_VERSION,
            crop: PdfRect {
                left: 0.0,
                bottom: 0.0,
                right: 612.0,
                top: 792.0,
            },
            rotation: 0,
            rects: vec![PdfRect {
                left: 72.0,
                bottom: 400.0,
                right: 300.0,
                top: 412.0,
            }],
            char_span: Some(CharSpan { start: 7, end: 38 }),
            char_spans: Vec::new(),
            exact_quote: PDF_QUOTE.into(),
            prefix: "Dusk. ".into(),
            suffix: " Then".into(),
        }),
    }
}

fn epub_place(grapheme: u64, excerpt: &str) -> EpubPlace {
    EpubPlace {
        href: "OEBPS/chapter2.xhtml".into(),
        version: 1,
        block: 3,
        grapheme,
        element: vec![1, 2, 4],
        cfi: None,
        before: String::new(),
        excerpt: excerpt.into(),
        after: String::new(),
    }
}

fn epub_reference(edition: EditionKey) -> EpubSourceReference {
    EpubSourceReference {
        version: EPUB_RECORD_VERSION,
        target: EpubSourceTarget {
            edition,
            media_sha256: EPUB_HASH.into(),
        },
        display: EpubSourceDisplay {
            title: BOOK_TITLE.into(),
            credits: "Ada Fenwick".into(),
            section: Some("Two".into()),
            quote: Some(EPUB_QUOTE.into()),
        },
        locator: EpubLocator {
            locator_version: LOCATOR_VERSION,
            start: epub_place(0, EPUB_QUOTE),
            span: Some(EpubSpan {
                end: epub_place(EPUB_QUOTE.chars().count() as u64 - 1, "."),
                exact_quote: EPUB_QUOTE.into(),
                prefix: String::new(),
                suffix: String::new(),
            }),
        },
        capture: String::new(),
    }
}

fn card_for(brain: &mut PagedBrain, node: NodeId) -> CardKey {
    let session = brain
        .study_session(4_102_444_800, StudyFilter::All)
        .unwrap_or_else(|e| panic!("study session: {e}"));
    let mut keys = session
        .due_cards()
        .iter()
        .filter(|due| due.key.node == node)
        .map(|due| due.key);
    let key = keys
        .next()
        .unwrap_or_else(|| panic!("no card for {node:?}"));
    assert!(keys.next().is_none(), "one card per note");
    key
}

fn is_due(brain: &mut PagedBrain, card: CardKey, now: i64) -> bool {
    brain
        .study_session(now, StudyFilter::All)
        .unwrap_or_else(|e| panic!("study session at {now}: {e}"))
        .contains_due(card)
}

/// The first second a reviewed card is due again, found by halving.
fn due_from(brain: &mut PagedBrain, card: CardKey, last_review: i64) -> i64 {
    let (mut not_due, mut due) = (last_review, 4_102_444_800);
    assert!(!is_due(brain, card, not_due));
    assert!(is_due(brain, card, due));
    while due - not_due > 1 {
        let middle = not_due + (due - not_due) / 2;
        if is_due(brain, card, middle) {
            due = middle;
        } else {
            not_due = middle;
        }
    }
    due
}

/// Writes the invented library with today's code and says what is in it.
fn write_library(library: &Path, cache: &Path) -> Expected {
    fs::create_dir_all(library).unwrap();
    fs::write(library.join("device-id"), format!("{DEVICE}\n")).unwrap();
    let mut brain = PagedBrain::open_library(library, cache).unwrap();

    let today = brain
        .ensure_today(NaiveDate::from_ymd_opt(2026, 11, 30).unwrap())
        .unwrap();
    let page_a = brain
        .create_note_with_text(Place::default(), PAGE_A)
        .unwrap();
    let page_b = brain
        .create_note_with_text(
            Place {
                parent: None,
                after: Some(page_a),
            },
            PAGE_B,
        )
        .unwrap();
    let tag_page = brain
        .create_note_with_text(
            Place {
                parent: None,
                after: Some(page_b),
            },
            TAG_PAGE,
        )
        .unwrap();

    let shared = brain.create_note_with_text(under(page_a), SHARED).unwrap();
    let claim = brain.create_note_with_text(under(today), CLAIM).unwrap();
    let source = brain.create_note_with_text(under(today), SOURCE).unwrap();
    let deleted = brain.create_note_with_text(under(page_b), DELETED).unwrap();

    // The book, with a highlight from its PDF and one from its EPUB.
    let book = brain
        .create_work(
            Place::default(),
            Edition::new(
                bibliography_for_work(Builtin::Book, BOOK_TITLE, &[]),
                1_764_000_000,
            ),
        )
        .unwrap();
    let pdf_note = brain
        .save_pdf_capture(under(today), PDF_NOTE, &pdf_reference(book))
        .unwrap();
    let epub_note = brain
        .save_epub_capture(under(today), EPUB_NOTE, &epub_reference(book))
        .unwrap();

    // Tags, then the graph: one item in two places, connections, a type with a field.
    brain.set_tag(claim, tag_page, true).unwrap();
    brain.set_tag(shared, tag_page, true).unwrap();
    brain.place_existing(shared, Some(page_b), None).unwrap();
    brain.add_link(claim, source).unwrap();
    brain
        .add_relationship(
            source,
            claim,
            Direction::Outgoing,
            RELATIONSHIP,
            Some("p. 9"),
        )
        .unwrap();
    brain.add_type(source, TYPE).unwrap();
    let field = brain
        .add_field_to_type(TYPE, FIELD, ValueKind::Date, true, true)
        .unwrap();
    brain.set_field_text(source, field, FIELD_VALUE).unwrap();

    // Two cards, reviewed several times. A grade of 1 is a lapse.
    let card_one = brain
        .create_note_with_text(under(page_a), CARD_ONE)
        .unwrap();
    let card_two = brain
        .create_note_with_text(under(page_a), CARD_TWO)
        .unwrap();
    let mut reviews = Vec::new();
    for (node, grades) in [
        (
            card_one,
            [(1_764_500_000, 3), (1_764_700_000, 3), (1_765_300_000, 4)],
        ),
        (
            card_two,
            [(1_764_500_100, 3), (1_764_600_100, 1), (1_764_650_100, 3)],
        ),
    ] {
        let card = card_for(&mut brain, node);
        for (at, grade) in grades {
            brain.grade_card(card, grade, time(at)).unwrap();
        }
        let graded_at = grades.iter().map(|(at, _)| *at).collect::<Vec<_>>();
        let last = *graded_at.last().unwrap();
        reviews.push(CardReviews {
            card,
            graded_at,
            due_from: due_from(&mut brain, card, last),
        });
    }

    // Something deleted, and an edit to an item that has two places.
    brain.delete_everywhere(deleted).unwrap();
    brain.set_note(shared, SHARED_EDITED).unwrap();

    // A checkpoint, then more saves on top of it, as a library left open for a while has.
    brain.checkpoint().unwrap();
    let after_checkpoint = brain
        .create_note_with_text(under(page_b), AFTER_CHECKPOINT)
        .unwrap();
    drop(brain);

    Expected {
        made_with: versions(),
        today,
        page_a,
        page_b,
        tag_page,
        shared,
        claim,
        source,
        deleted,
        after_checkpoint,
        book,
        pdf_note,
        epub_note,
        card_one,
        card_two,
        field,
        reviews,
        added: Vec::new(),
    }
}

fn files_under(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            let kind = fs::symlink_metadata(&path).unwrap().file_type();
            assert!(
                !kind.is_symlink(),
                "no links in a fixture: {}",
                path.display()
            );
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

fn digests(root: &Path) -> BTreeMap<String, String> {
    files_under(root)
        .into_iter()
        .map(|path| {
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let sum = Sha256::digest(fs::read(&path).unwrap());
            let hex = sum.iter().map(|b| format!("{b:02x}")).collect::<String>();
            (name, hex)
        })
        .collect()
}

fn recorded_sums(folder: &Path) -> BTreeMap<String, String> {
    fs::read_to_string(folder.join(SUMS))
        .unwrap_or_else(|e| panic!("{SUMS} in {}: {e}", folder.display()))
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let (sum, name) = line
                .split_once("  ")
                .unwrap_or_else(|| panic!("bad {SUMS} line: {line}"));
            (name.to_owned(), sum.to_owned())
        })
        .collect()
}

/// Every file of the fixture, and its expectations, byte for byte as recorded.
fn fixture_sums(folder: &Path) -> BTreeMap<String, String> {
    [FIXTURE, CACHE]
        .into_iter()
        .flat_map(|part| {
            digests(&folder.join(part))
                .into_iter()
                .map(move |(name, sum)| (format!("{part}/{name}"), sum))
        })
        .collect()
}

fn check_unchanged(folder: &Path) -> Result<(), String> {
    let mut found = fixture_sums(folder);
    found.extend(
        digests(folder)
            .into_iter()
            .filter(|(name, _)| name == EXPECTED),
    );
    let recorded = recorded_sums(folder);
    if found == recorded {
        Ok(())
    } else {
        let changed = found
            .keys()
            .chain(recorded.keys())
            .filter(|name| found.get(*name) != recorded.get(*name))
            .collect::<BTreeSet<_>>();
        Err(format!("fixture files differ from {SUMS}: {changed:?}"))
    }
}

fn expected() -> Expected {
    let text =
        fs::read_to_string(fixtures().join(EXPECTED)).unwrap_or_else(|e| panic!("{EXPECTED}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{EXPECTED}: {e}"))
}

fn copy_tree(from: &Path, to: &Path) {
    for path in files_under(from) {
        let target = to.join(path.strip_prefix(from).unwrap());
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::copy(&path, &target).unwrap();
    }
}

/// A fresh copy of the fixture library, checked against its recorded sums first. The cache
/// starts empty, as on a machine that never opened the library.
fn copy_fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
    check_unchanged(&fixtures()).unwrap_or_else(|e| panic!("{e}"));
    let dir = tempfile::tempdir().unwrap();
    let library = dir.path().join("Commonplace");
    copy_tree(&fixtures().join(FIXTURE), &library);
    let cache = dir.path().join("cache");
    (dir, library, cache)
}

fn titles(brain: &mut PagedBrain, parent: Option<NodeId>) -> Vec<String> {
    brain
        .outline_children(parent, 0, 100)
        .unwrap_or_else(|e| panic!("children of {parent:?}: {e}"))
        .into_iter()
        .map(|entry| entry.row.body.lines().next().unwrap_or("").to_owned())
        .collect()
}

/// Everything written into the fixture is there, as written.
fn check_everything(brain: &mut PagedBrain, x: &Expected) {
    assert!(brain.graph_active(), "the fixture uses graph commands");

    // The outline: pages in order, and the item that has two places in both.
    let pages = titles(brain, None);
    let ours = [PAGE_A, PAGE_B, TAG_PAGE];
    let in_order: Vec<_> = pages
        .iter()
        .filter(|p| ours.contains(&p.as_str()))
        .collect();
    assert_eq!(in_order, ours, "{pages:?}");
    assert_eq!(
        titles(brain, Some(x.page_a)),
        [SHARED_EDITED, CARD_ONE, CARD_TWO].map(str::to_owned)
    );
    let page_b = titles(brain, Some(x.page_b));
    assert!(page_b.iter().any(|t| t == SHARED_EDITED), "{page_b:?}");
    assert!(page_b.iter().any(|t| t == AFTER_CHECKPOINT), "{page_b:?}");
    assert!(!page_b.iter().any(|t| t == DELETED), "{page_b:?}");
    let places = brain.locations(x.shared).unwrap();
    let parents = places.iter().map(|p| p.parent).collect::<BTreeSet<_>>();
    assert_eq!(parents, BTreeSet::from([Some(x.page_a), Some(x.page_b)]));
    let today = titles(brain, Some(x.today));
    for note in [CLAIM, SOURCE] {
        assert!(today.iter().any(|t| t == note), "{note} in {today:?}");
    }

    // Note text, including the edit and the save after the checkpoint.
    assert_eq!(
        brain.note(x.shared).unwrap().as_deref(),
        Some(SHARED_EDITED)
    );
    assert_eq!(
        brain.note(x.after_checkpoint).unwrap().as_deref(),
        Some(AFTER_CHECKPOINT)
    );

    // The deleted item stays deleted, and can still be told apart.
    assert_eq!(brain.item_status(x.deleted).unwrap(), ItemStatus::Deleted);
    assert_eq!(brain.item_status(x.shared).unwrap(), ItemStatus::Live);

    // Tags.
    for tagged in [x.claim, x.shared] {
        assert!(
            brain.details(tagged).unwrap().tags.contains(&x.tag_page),
            "{tagged:?} keeps its tag"
        );
    }

    // Connections: a plain link and a named relationship with its details.
    let out = brain.connections(x.claim, Direction::Outgoing).unwrap();
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!((out[0].kind.as_str(), out[0].other), ("link", x.source));
    let named = brain.connections(x.source, Direction::Outgoing).unwrap();
    assert_eq!(named.len(), 1, "{named:?}");
    assert!(named[0].named);
    assert_eq!(named[0].kind, RELATIONSHIP);
    assert_eq!(named[0].other, x.claim);
    assert_eq!(named[0].details.as_deref(), Some("p. 9"));
    assert!(!named[0].conflicted);

    // A type with an essential, shown date field, filled in.
    let schema = brain.item_schema(x.source).unwrap();
    assert_eq!(schema.types, [TYPE]);
    assert_eq!(schema.fields.len(), 1);
    let line = &schema.fields[0];
    assert_eq!(
        (line.field, line.name.as_str(), line.kind),
        (x.field, FIELD, ValueKind::Date)
    );
    assert!(line.essential && line.shown && !line.incomplete);
    assert_eq!(line.values, [FIELD_VALUE]);
    assert!(brain.incomplete_items().unwrap().is_empty());

    // The book and its highlights.
    let works = brain.library_works(&Filter::default(), 0, 10).unwrap();
    assert_eq!(works.len(), 1, "{works:?}");
    assert_eq!(
        (works[0].id, works[0].title.as_str()),
        (x.book.work, BOOK_TITLE)
    );
    let edition = brain.edition(x.book).unwrap().expect("the edition");
    assert_eq!(edition.added_at, 1_764_000_000);
    let pdf = brain.pdf_references_for_media(PDF_HASH).unwrap();
    assert_eq!(pdf.len(), 1);
    assert_eq!(pdf[0].node, x.pdf_note);
    assert_eq!(pdf[0].user_note, PDF_NOTE);
    assert_eq!(pdf[0].reference, pdf_reference(x.book));
    assert_eq!(brain.pdf_references_for_page(PDF_HASH, 4).unwrap().len(), 1);
    let epub = brain.epub_references_for_media(EPUB_HASH).unwrap();
    assert_eq!(epub.len(), 1);
    assert_eq!(epub[0].node, x.epub_note);
    assert_eq!(epub[0].user_note, EPUB_NOTE);
    assert_eq!(epub[0].reference, epub_reference(x.book));
    assert_eq!(brain.backlink_count(x.book.work).unwrap(), 2);

    // Cards: the same reviews give the same next due time, to the second.
    let last = x
        .reviews
        .iter()
        .flat_map(|r| r.graded_at.iter().copied())
        .max()
        .unwrap();
    assert_eq!(brain.last_studied().unwrap(), Some((last, true)));
    for (reviews, node) in x.reviews.iter().zip([x.card_one, x.card_two]) {
        assert_eq!(reviews.card.node, node);
        assert_eq!(card_for(brain, node), reviews.card);
        assert!(
            !is_due(brain, reviews.card, reviews.due_from - 1),
            "{node:?} is not due before {}",
            reviews.due_from
        );
        assert!(
            is_due(brain, reviews.card, reviews.due_from),
            "{node:?} is due from {}",
            reviews.due_from
        );
    }
    assert!(brain.study_conflicts().unwrap().is_empty());

    for (node, text) in &x.added {
        assert_eq!(brain.note(*node).unwrap().as_ref(), Some(text));
    }
    // Each carry adds a page followed by its tagged note linking back to it.
    for pair in x.added.chunks(2) {
        let [(page, _), (note, _)] = pair else {
            panic!("missing carried note");
        };
        assert!(brain.details(*note).unwrap().tags.contains(&x.tag_page));
        let out = brain.connections(*note, Direction::Outgoing).unwrap();
        assert!(
            out.iter()
                .any(|edge| edge.kind == "link" && edge.other == *page)
        );
    }
}

#[test]
fn r12_carried_notes_need_both_the_tag_and_the_link() {
    for missing_tag in [true, false] {
        let mut x = expected();
        let (_dir, library, cache) = copy_fixture();
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let page = brain
            .create_note_with_text(Place::default(), UPDATED_PAGE)
            .unwrap();
        let note = brain
            .create_note_with_text(under(page), UPDATED_NOTE)
            .unwrap();
        x.added.push((page, UPDATED_PAGE.to_owned()));
        x.added.push((note, UPDATED_NOTE.to_owned()));
        if missing_tag {
            brain.add_link(note, page).unwrap();
        } else {
            brain.set_tag(note, x.tag_page, true).unwrap();
        }
        let check = std::panic::AssertUnwindSafe(|| check_everything(&mut brain, &x));
        assert!(std::panic::catch_unwind(check).is_err());
        if missing_tag {
            brain.set_tag(note, x.tag_page, true).unwrap();
        } else {
            brain.add_link(note, page).unwrap();
        }
        check_everything(&mut brain, &x);
    }
}

#[test]
fn old_library_opens_with_everything_and_takes_new_saves() {
    let x = expected();
    let (_dir, library, cache) = copy_fixture();

    let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
    check_everything(&mut brain, &x);

    // Add to it: a new note, a restored item and a new review.
    let added = brain.create_note_with_text(under(x.page_b), ADDED).unwrap();
    brain.restore_item(x.deleted).unwrap();
    let card = x.reviews[0].card;
    let review = x.reviews[0].due_from + 60;
    brain.grade_card(card, 3, time(review)).unwrap();
    brain.checkpoint().unwrap();
    drop(brain);

    // Open it again with a cold cache.
    fs::remove_dir_all(&cache).unwrap();
    let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
    assert_eq!(brain.note(added).unwrap().as_deref(), Some(ADDED));
    assert_eq!(brain.note(x.deleted).unwrap().as_deref(), Some(DELETED));
    let page_b = titles(&mut brain, Some(x.page_b));
    for note in [ADDED, DELETED, SHARED_EDITED, AFTER_CHECKPOINT] {
        assert!(page_b.iter().any(|t| t == note), "{note} in {page_b:?}");
    }
    assert_eq!(brain.last_studied().unwrap(), Some((review, true)));
    assert!(!is_due(&mut brain, card, review + 1));
}

#[test]
fn old_library_opens_with_the_cache_that_version_left() {
    let x = expected();
    let (_dir, library, cache) = copy_fixture();
    copy_tree(&fixtures().join(CACHE), &cache);
    let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
    check_everything(&mut brain, &x);
    let added = brain.create_note_with_text(under(x.page_b), ADDED).unwrap();
    drop(brain);
    let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
    assert_eq!(brain.note(added).unwrap().as_deref(), Some(ADDED));
    check_everything(&mut brain, &x);
}

fn newest_update(library: &Path) -> PathBuf {
    files_under(&library.join("store/journal"))
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "update"))
        .max()
        .expect("the fixture has saves after its checkpoint")
}

#[test]
fn old_library_cut_off_while_writing_a_save_opens_without_it() {
    // The save was being written to its temporary file when the power went.
    let x = expected();
    let (_dir, library, cache) = copy_fixture();
    let newest = newest_update(&library);
    let number: u64 = newest
        .file_stem()
        .unwrap()
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    let next = newest.with_file_name(format!("{:020}.new", number + 1));
    let whole = fs::read(&newest).unwrap();
    fs::write(&next, &whole[..whole.len() / 2]).unwrap();

    let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
    check_everything(&mut brain, &x);
    let added = brain.create_note_with_text(under(x.page_b), ADDED).unwrap();
    drop(brain);
    let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
    assert_eq!(brain.note(added).unwrap().as_deref(), Some(ADDED));
    // And without the cache, from what was saved alone.
    drop(brain);
    fs::remove_dir_all(&cache).unwrap();
    let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
    assert_eq!(brain.note(added).unwrap().as_deref(), Some(ADDED));
    check_everything(&mut brain, &x);
}

#[test]
fn old_library_whose_newest_save_was_cut_short_opens_from_the_rest() {
    // The newest save reached its name but only half of it reached the disk.
    let x = expected();
    let (_dir, library, cache) = copy_fixture();
    let newest = newest_update(&library);
    let whole = fs::read(&newest).unwrap();
    fs::write(&newest, &whole[..whole.len() / 2]).unwrap();

    let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
    // Only the note saved after the checkpoint was in that file.
    assert_eq!(
        brain.item_status(x.after_checkpoint).unwrap(),
        ItemStatus::Missing
    );
    assert_eq!(
        brain.note(x.shared).unwrap().as_deref(),
        Some(SHARED_EDITED),
        "everything in the checkpoint is kept"
    );
    let page_b = titles(&mut brain, Some(x.page_b));
    assert!(!page_b.iter().any(|t| t == AFTER_CHECKPOINT), "{page_b:?}");

    let added = brain.create_note_with_text(under(x.page_b), ADDED).unwrap();
    drop(brain);
    let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
    assert_eq!(brain.note(added).unwrap().as_deref(), Some(ADDED));
    // And without the cache, from what was saved alone.
    drop(brain);
    fs::remove_dir_all(&cache).unwrap();
    let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
    assert_eq!(brain.note(added).unwrap().as_deref(), Some(ADDED));
    let schema = brain.item_schema(x.source).unwrap();
    assert_eq!(schema.fields[0].values, [FIELD_VALUE]);
}

#[test]
fn changing_any_byte_of_the_fixture_is_caught() {
    check_unchanged(&fixtures()).unwrap_or_else(|e| panic!("{e}"));
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&fixtures(), dir.path());
    let mut files = files_under(&dir.path().join(FIXTURE));
    files.extend(files_under(&dir.path().join(CACHE)));
    files.push(dir.path().join(EXPECTED));
    for path in files {
        let original = fs::read(&path).unwrap();
        for at in [0, original.len() / 2, original.len().saturating_sub(1)] {
            let mut changed = original.clone();
            if changed.is_empty() {
                changed.push(0);
            } else {
                changed[at] ^= 0x01;
            }
            fs::write(&path, &changed).unwrap();
            assert!(
                check_unchanged(dir.path()).is_err(),
                "a changed byte {at} in {} is caught",
                path.display()
            );
        }
        fs::write(&path, &original).unwrap();
    }
    check_unchanged(dir.path()).unwrap_or_else(|e| panic!("{e}"));
    // A file added to the library is a change too.
    fs::write(dir.path().join(FIXTURE).join("stray"), b"x").unwrap();
    assert!(check_unchanged(dir.path()).is_err());
}

/// Makes the fixtures again with the code checked out. Ignored, and does nothing unless
/// `WROS_WRITE_OLD_STORES=1`, so a plain `--ignored` run never replaces them.
#[test]
#[ignore = "writes the fixtures; see the module docs"]
fn write_old_store_fixtures() {
    if std::env::var_os("WROS_WRITE_OLD_STORES").is_none_or(|v| v != "1") {
        return;
    }
    let folder = fixtures();
    let library = folder.join(FIXTURE);
    let cache = folder.join(CACHE);
    for old in [&library, &cache] {
        if old.exists() {
            fs::remove_dir_all(old).unwrap();
        }
    }
    let expected = write_library(&library, &cache);
    record(&folder, &expected);
}

/// Writes what the fixture in `folder` holds, and its checksums.
fn record(folder: &Path, expected: &Expected) {
    // Plain-text copies of the notes, made again on every open: not store data.
    fs::remove_dir_all(folder.join(FIXTURE).join("readable")).unwrap();
    fs::write(
        folder.join(EXPECTED),
        serde_json::to_string_pretty(expected).unwrap() + "\n",
    )
    .unwrap();

    let mut sums = fixture_sums(folder)
        .into_iter()
        .map(|(name, sum)| format!("{sum}  {name}\n"))
        .collect::<Vec<_>>();
    let expected_sum = &digests(folder)[EXPECTED];
    sums.push(format!("{expected_sum}  {EXPECTED}\n"));
    sums.sort_by(|a, b| a[66..].cmp(&b[66..]));
    fs::write(folder.join(SUMS), sums.concat()).unwrap();
    check_unchanged(folder).unwrap_or_else(|e| panic!("{e}"));
}

/// Goes on with the fixture the way an updated laptop does, and keeps what comes of it in the
/// folder that `WROS_CARRY_ON` names. Everything the fixture is checked for stays true.
#[test]
#[ignore = "writes a folder for trying to go back; see the module docs"]
fn carry_on_with_old_stores() {
    let Some(folder) = std::env::var_os("WROS_CARRY_ON").map(PathBuf::from) else {
        return;
    };
    let mut x = expected();
    let (library, cache) = (folder.join(FIXTURE), folder.join(CACHE));
    // It could be the fixture itself.
    for new in [&library, &cache] {
        assert!(!new.exists(), "{} is there already", new.display());
    }
    copy_tree(&fixtures().join(FIXTURE), &library);
    copy_tree(&fixtures().join(CACHE), &cache);
    let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
    check_everything(&mut brain, &x);

    // New items with a tag and a link, an edit, something restored and deleted again.
    let page = brain
        .create_note_with_text(Place::default(), UPDATED_PAGE)
        .unwrap();
    let note = brain
        .create_note_with_text(under(page), UPDATED_NOTE)
        .unwrap();
    brain.set_tag(note, x.tag_page, true).unwrap();
    brain.add_link(note, page).unwrap();
    x.added.push((page, UPDATED_PAGE.to_owned()));
    x.added.push((note, UPDATED_NOTE.to_owned()));
    brain.set_note(x.shared, ADDED).unwrap();
    brain.set_note(x.shared, SHARED_EDITED).unwrap();
    brain.restore_item(x.deleted).unwrap();
    brain.delete_everywhere(x.deleted).unwrap();

    // One more review of each card.
    for reviews in &mut x.reviews {
        let at = reviews.due_from + 60;
        brain.grade_card(reviews.card, 3, time(at)).unwrap();
        reviews.graded_at.push(at);
        reviews.due_from = due_from(&mut brain, reviews.card, at);
    }

    // The newest save comes after a checkpoint again.
    brain.delete_everywhere(x.after_checkpoint).unwrap();
    brain.checkpoint().unwrap();
    x.after_checkpoint = brain
        .create_note_with_text(under(x.page_b), AFTER_CHECKPOINT)
        .unwrap();
    check_everything(&mut brain, &x);
    drop(brain);
    x.made_with = versions();
    record(&folder, &x);
}
