#![cfg(feature = "runtime")]

use std::collections::BTreeSet;

use chrono::{DateTime, FixedOffset, NaiveDate};
use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::graph::LibraryId;
use grimoire_brain::graph::items::PlacementId;
use grimoire_brain::graph::projection::{GRAPH_PROJECTION_SCHEMA, Revision};
use grimoire_brain::graph::query::{Cell, ColumnKind};
use grimoire_brain::graph::study::{CardDraft, QueryFilterResult, StudyFilter};
use grimoire_brain::library::{Edition, bibliography_for_work};
use grimoire_brain::model::{Builtin, NodeId, OpId, Place};
use grimoire_brain::pdf_reference::{
    ANCHOR_VERSION, CharSpan, PdfHighlightAnchor, PdfRect, PdfSourceDisplay, PdfSourceReference,
    PdfSourceTarget, RECORD_VERSION, TEXT_LAYER_VERSION,
};
use grimoire_brain::schema::SavedQuery;

fn setup_brain(device: u64) -> (tempfile::TempDir, PagedBrain) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let brain = PagedBrain::open(dir.path(), device).unwrap_or_else(|e| panic!("open: {e}"));
    (dir, brain)
}

fn sample_reference(
    edition: grimoire_brain::library::EditionKey,
    quote: &str,
) -> PdfSourceReference {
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
            media_sha256: "a".repeat(64),
            page_index: 0,
        },
        display: PdfSourceDisplay {
            title: "Along the Estuary".into(),
            credits: "Mira Rao".into(),
            page_label: Some("12".into()),
            page_count: Some(96),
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

fn time(ts: i64) -> DateTime<FixedOffset> {
    DateTime::from_timestamp(ts, 0)
        .unwrap_or_else(|| panic!("timestamp {ts}"))
        .fixed_offset()
}

#[test]
fn pdf_capture_and_update_suppress_accidental_cards() {
    let (_dir, mut brain) = setup_brain(1);
    let edition = brain
        .create_work(
            Place::default(),
            Edition::new(
                bibliography_for_work(Builtin::Book, "Along the Estuary", &[]),
                1_700_000_000,
            ),
        )
        .expect("bounded_study test");
    let today = brain
        .ensure_today(NaiveDate::from_ymd_opt(2026, 12, 14).expect("bounded_study test"))
        .expect("bounded_study test");

    let tricky_quote = "Term :: Definition and Both ::: Ways with {{hidden cloze}}";
    let reference = sample_reference(edition, tricky_quote);
    let capture = brain
        .save_pdf_capture(
            Place {
                parent: Some(today),
                after: None,
            },
            "Note :: not a card either",
            &reference,
        )
        .expect("bounded_study test");

    let session = brain
        .study_session(1_700_000_000, StudyFilter::All)
        .expect("bounded_study test");
    assert_eq!(session.due_count(), 0);
    assert!(session.conflicted().is_empty());

    let updated_quote = "Updated :: still not ::: a {{cloze}} card";
    let updated_ref = sample_reference(edition, updated_quote);
    brain
        .update_pdf_capture(capture, "Updated note :: no card", &updated_ref)
        .expect("bounded_study test");

    let session = brain
        .study_session(1_700_000_000, StudyFilter::All)
        .expect("bounded_study test");
    assert_eq!(session.due_count(), 0);
}

#[test]
fn multi_placed_card_deduplicated_and_graded_once() {
    let (_dir, mut brain) = setup_brain(1);
    let page_a = brain
        .create_note_with_text(Place::default(), "Outline A")
        .expect("bounded_study test");
    let page_b = brain
        .create_note_with_text(Place::default(), "Outline B")
        .expect("bounded_study test");
    let card_note = brain
        .create_note_with_text(
            Place {
                parent: Some(page_a),
                after: None,
            },
            "Capital of France :: Paris",
        )
        .expect("bounded_study test");
    brain
        .place_existing(card_note, Some(page_b), None)
        .expect("bounded_study test");

    let now = 1_700_000_000;
    let session = brain
        .study_session(now, StudyFilter::All)
        .expect("bounded_study test");
    assert_eq!(session.due_count(), 1);
    let due = session.next_due().expect("bounded_study test");
    assert_eq!(due.key.node, card_note);

    brain
        .grade_card(due.key, 4, time(now))
        .expect("bounded_study test");

    let after = brain
        .study_session(now, StudyFilter::All)
        .expect("bounded_study test");
    assert_eq!(after.due_count(), 0);
}

#[test]
fn child_supplied_answer_updates_on_edit_and_reorder() {
    let (_dir, mut brain) = setup_brain(1);
    let today = brain
        .ensure_today(NaiveDate::from_ymd_opt(2026, 12, 14).expect("bounded_study test"))
        .expect("bounded_study test");
    let parent = brain
        .create_note_with_text(
            Place {
                parent: Some(today),
                after: None,
            },
            "Primary colours ::",
        )
        .expect("bounded_study test");
    let first = brain
        .create_note_with_text(
            Place {
                parent: Some(parent),
                after: None,
            },
            "Red",
        )
        .expect("bounded_study test");
    let second = brain
        .create_note_with_text(
            Place {
                parent: Some(parent),
                after: Some(first),
            },
            "Blue",
        )
        .expect("bounded_study test");

    let now = 1_700_000_000;
    let session = brain
        .study_session(now, StudyFilter::All)
        .expect("bounded_study test");
    assert_eq!(session.due_count(), 1);
    assert_eq!(
        session.next_due().expect("bounded_study test").answer,
        "• Red\n• Blue"
    );

    brain
        .set_note(first, "Crimson")
        .expect("bounded_study test");
    brain
        .move_placement(PlacementId::Legacy(second), Some(parent), None)
        .expect("bounded_study test");

    let updated = brain
        .study_session(now, StudyFilter::All)
        .expect("bounded_study test");
    assert_eq!(updated.due_count(), 1);
    assert_eq!(
        updated.next_due().expect("bounded_study test").answer,
        "• Blue\n• Crimson"
    );
}

#[test]
fn conflicted_card_blocked_until_resolved_preserving_reviews() {
    let d1 = tempfile::tempdir().expect("bounded_study test");
    let d2 = tempfile::tempdir().expect("bounded_study test");
    let mut b1 = PagedBrain::open(d1.path(), 1).expect("bounded_study test");
    let mut b2 = PagedBrain::open(d2.path(), 2).expect("bounded_study test");

    let today = NodeId::Today(NaiveDate::from_ymd_opt(2026, 12, 14).expect("bounded_study test"));
    let base_today = b1
        .append(grimoire_brain::model::Edit {
            id: OpId {
                clock: 1,
                device: 1,
            },
            dependencies: BTreeSet::new(),
            change: grimoire_brain::model::Change::Create {
                node: today,
                place: Place::default(),
            },
        })
        .expect("bounded_study test");
    b2.import(&base_today).expect("bounded_study test");

    let note_id = NodeId::Note(OpId {
        clock: 2,
        device: 1,
    });
    let create_edit = grimoire_brain::model::Edit {
        id: OpId {
            clock: 2,
            device: 1,
        },
        dependencies: BTreeSet::from([OpId {
            clock: 1,
            device: 1,
        }]),
        change: grimoire_brain::model::Change::CreateWithText {
            place: Place {
                parent: Some(today),
                after: None,
            },
            text: "River :: Thames".into(),
            tag: None,
        },
    };
    let u_create = b1.append(create_edit).expect("bounded_study test");
    b2.import(&u_create).expect("bounded_study test");

    let now = 1_700_000_000;
    let k = b1
        .study_session(now, StudyFilter::All)
        .expect("bounded_study test")
        .next_due()
        .expect("bounded_study test")
        .key;
    b1.grade_card(k, 4, time(now)).expect("bounded_study test");

    let token = OpId {
        clock: 2,
        device: 1,
    };
    let e1 = grimoire_brain::model::Edit {
        id: OpId {
            clock: 10,
            device: 1,
        },
        dependencies: BTreeSet::from([token]),
        change: grimoire_brain::model::Change::EditText {
            token,
            text: "River :: River Thames".into(),
        },
    };
    let e2 = grimoire_brain::model::Edit {
        id: OpId {
            clock: 10,
            device: 2,
        },
        dependencies: BTreeSet::from([token]),
        change: grimoire_brain::model::Change::EditText {
            token,
            text: "River :: The Thames".into(),
        },
    };
    b1.append(e1).expect("bounded_study test");
    let u2 = b2.append(e2).expect("bounded_study test");
    b1.import(&u2).expect("bounded_study test");

    let future = now + 86_400 * 365;
    let conflicted = b1
        .study_session(future, StudyFilter::All)
        .expect("bounded_study test");
    assert_eq!(conflicted.conflicted().len(), 1);
    assert_eq!(conflicted.due_count(), 0);
    assert!(b1.grade_card(k, 4, time(future)).is_err());

    b1.resolve_card_conflict(note_id, "River :: River Thames", None)
        .expect("bounded_study test");

    let resolved = b1
        .study_session(future, StudyFilter::All)
        .expect("bounded_study test");
    assert!(resolved.conflicted().is_empty());
    assert_eq!(resolved.due_count(), 1);
    assert_eq!(resolved.next_due().expect("bounded_study test").reviews, 1);
}

#[test]
fn create_card_note_from_capture_links_without_mutating_capture() {
    let (_dir, mut brain) = setup_brain(1);
    let edition = brain
        .create_work(
            Place::default(),
            Edition::new(
                bibliography_for_work(Builtin::Book, "Along the Estuary", &[]),
                1_700_000_000,
            ),
        )
        .expect("bounded_study test");
    let today = brain
        .ensure_today(NaiveDate::from_ymd_opt(2026, 12, 14).expect("bounded_study test"))
        .expect("bounded_study test");
    let reference = sample_reference(edition, "The tide :: turns quietly.");
    let capture = brain
        .save_pdf_capture(
            Place {
                parent: Some(today),
                after: None,
            },
            "Captured passage",
            &reference,
        )
        .expect("bounded_study test");
    let capture_body_before = brain
        .note(capture)
        .expect("bounded_study test")
        .expect("bounded_study test");

    let draft = CardDraft::from_capture(
        capture,
        "How does the tide turn? :: Quietly",
        None,
        OpId {
            clock: 0,
            device: 0,
        },
    );
    let (card_node, cards) = brain
        .create_placed_card_note(Some(today), Some(PlacementId::Legacy(capture)), &draft)
        .expect("bounded_study test");
    assert_eq!(cards.len(), 1);
    assert_eq!(
        brain
            .note(capture)
            .expect("bounded_study test")
            .expect("bounded_study test"),
        capture_body_before
    );
    assert!(
        brain
            .details(card_node)
            .expect("bounded_study test")
            .links
            .contains(&capture)
    );

    let session = brain
        .study_session(1_700_000_000, StudyFilter::All)
        .expect("bounded_study test");
    assert_eq!(session.due_count(), 1);
    assert_eq!(
        session.next_due().expect("bounded_study test").key.node,
        card_node
    );
}

#[test]
fn deleted_card_hidden_and_restore_brings_back_history() {
    let (_dir, mut brain) = setup_brain(1);
    let today = brain
        .ensure_today(NaiveDate::from_ymd_opt(2026, 12, 14).expect("bounded_study test"))
        .expect("bounded_study test");
    let card_note = brain
        .create_note_with_text(
            Place {
                parent: Some(today),
                after: None,
            },
            "Mercury :: First planet",
        )
        .expect("bounded_study test");

    let now = 1_700_000_000;
    let key = brain
        .study_session(now, StudyFilter::All)
        .expect("bounded_study test")
        .next_due()
        .expect("bounded_study test")
        .key;
    brain
        .grade_card(key, 4, time(now))
        .expect("bounded_study test");

    let future = now + 86_400 * 365;
    let deletion = brain.delete_note(card_note).expect("bounded_study test");
    let hidden = brain
        .study_session(future, StudyFilter::All)
        .expect("bounded_study test");
    assert_eq!(hidden.due_count(), 0);

    brain
        .restore_deletion(deletion)
        .expect("bounded_study test");
    let restored = brain
        .study_session(future, StudyFilter::All)
        .expect("bounded_study test");
    assert_eq!(restored.due_count(), 1);
    assert_eq!(restored.next_due().expect("bounded_study test").key, key);
    assert_eq!(restored.next_due().expect("bounded_study test").reviews, 1);
}

#[test]
fn cancelled_incomplete_truncated_stale_query_filters_rejected() {
    let (_dir, mut brain) = setup_brain(1);
    let today = brain
        .ensure_today(NaiveDate::from_ymd_opt(2026, 12, 14).expect("bounded_study test"))
        .expect("bounded_study test");
    let card_note = brain
        .create_note_with_text(
            Place {
                parent: Some(today),
                after: None,
            },
            "Moon :: Earth's satellite",
        )
        .expect("bounded_study test");

    let revision = brain.study_revision().expect("bounded_study test");
    let base = QueryFilterResult {
        revision: revision.clone(),
        columns: vec![ColumnKind::Item],
        rows: vec![vec![Cell::Item(card_note)]],
        complete: true,
        cancelled: false,
        truncated: false,
    };

    let ok = brain
        .study_session(
            1_700_000_000,
            StudyFilter::Query {
                result: base.clone(),
                item_column: None,
            },
        )
        .expect("bounded_study test");
    assert_eq!(ok.due_count(), 1);

    let mut cancelled = base.clone();
    cancelled.cancelled = true;
    assert!(
        brain
            .study_session(
                1_700_000_000,
                StudyFilter::Query {
                    result: cancelled,
                    item_column: None,
                },
            )
            .is_err()
    );

    let mut incomplete = base.clone();
    incomplete.complete = false;
    assert!(
        brain
            .study_session(
                1_700_000_000,
                StudyFilter::Query {
                    result: incomplete,
                    item_column: None,
                },
            )
            .is_err()
    );

    let mut truncated = base.clone();
    truncated.truncated = true;
    assert!(
        brain
            .study_session(
                1_700_000_000,
                StudyFilter::Query {
                    result: truncated,
                    item_column: None,
                },
            )
            .is_err()
    );

    let mut stale = base;
    stale.revision = Revision {
        library: LibraryId(999),
        frontier: BTreeSet::new(),
        schema: GRAPH_PROJECTION_SCHEMA,
    };
    assert!(
        brain
            .study_session(
                1_700_000_000,
                StudyFilter::Query {
                    result: stale,
                    item_column: None,
                },
            )
            .is_err()
    );
}

/// Findings 4938259779 and 4938259765 on PR #252: a saved text search kept
/// at most 128 candidates and 120 rows a page, and a tag filter stopped after
/// the first 120 tagged notes. Both then reported the result complete, so
/// Study missed due cards on the later matching notes.
#[test]
fn filtered_study_reaches_cards_past_the_first_page() {
    type Setup = fn(&mut PagedBrain, usize) -> SavedQuery;
    let cases: [(&str, usize, Setup); 2] = [
        ("saved text search", 130, |brain, count| {
            for n in 0..count {
                brain
                    .create_note_with_text(Place::default(), &format!("Estuary {n} :: tide {n}"))
                    .expect("bounded_study test");
            }
            SavedQuery::Text("estuary".into())
        }),
        ("tag", 121, |brain, count| {
            let tag = brain
                .create_note_with_text(Place::default(), "Reef")
                .expect("bounded_study test");
            for n in 0..count {
                let note = brain
                    .create_note_with_text(Place::default(), &format!("Coral {n} :: polyp {n}"))
                    .expect("bounded_study test");
                brain.set_tag(note, tag, true).expect("bounded_study test");
            }
            SavedQuery::Tagged(tag)
        }),
    ];
    for (name, count, setup) in cases {
        let (_dir, mut brain) = setup_brain(1);
        let filter = setup(&mut brain, count);
        let session = brain
            .study_session_for_saved_query(1_700_000_000, Some(&filter))
            .expect("bounded_study test");
        assert_eq!(session.due_count(), count, "{name}");
    }
}

/// Finding 4941105781 on PR #253: a saved filter (such as a tag) matching more
/// than 10,000 live notes must still start Study when a card is due, rather
/// than capping matching notes at 10,000 and rejecting the truncated result.
#[test]
fn tag_study_handles_over_ten_thousand_matching_notes() {
    use grimoire_brain::loro_store::PagedLoroStore;
    use grimoire_brain::model::{Change, Edit};
    use grimoire_brain::replica::Replica;

    let (_dir, mut brain) = setup_brain(2);
    let mut replica = PagedLoroStore::new(1).expect("replica");

    let tag_op = OpId {
        clock: 1,
        device: 1,
    };
    let tag = NodeId::Note(tag_op);
    replica
        .append(Edit {
            id: tag_op,
            dependencies: BTreeSet::new(),
            change: Change::CreateWithText {
                place: Place::default(),
                text: "BigTag".into(),
                tag: None,
            },
        })
        .expect("tag edit");

    // Create 10,000 plain notes + 1 due card note = 10,001 notes tagged with `tag`.
    for clock in 2..=10_001u64 {
        replica
            .append(Edit {
                id: OpId { clock, device: 1 },
                dependencies: BTreeSet::new(),
                change: Change::CreateWithText {
                    place: Place::default(),
                    text: format!("Note {clock}"),
                    tag: Some(tag),
                },
            })
            .expect("plain note");
    }
    let card_op = OpId {
        clock: 10_002,
        device: 1,
    };
    replica
        .append(Edit {
            id: card_op,
            dependencies: BTreeSet::new(),
            change: Change::CreateWithText {
                place: Place::default(),
                text: "Deep sea :: Mariana".into(),
                tag: Some(tag),
            },
        })
        .expect("card note");

    let checkpoint = replica.checkpoint().expect("checkpoint");
    brain.import(&checkpoint.snapshot).expect("import");

    let session = brain
        .study_session_for_saved_query(1_700_000_000, Some(&SavedQuery::Tagged(tag)))
        .expect("saved tag filter past 10,000 notes should start Study");
    assert_eq!(
        session.filter_items().expect("saved filter items").len(),
        10_001
    );
    assert_eq!(session.due_count(), 1);
    assert_eq!(session.next_due().expect("due card").prompt, "Deep sea");
}

#[test]
fn saved_query_study_matching_zero_notes_is_empty() {
    let (_dir, mut brain) = setup_brain(1);
    let tag = brain
        .create_note_with_text(Place::default(), "EmptyTag")
        .expect("tag");
    brain
        .create_note_with_text(Place::default(), "Unrelated :: card")
        .expect("card");

    let session = brain
        .study_session_for_saved_query(1_700_000_000, Some(&SavedQuery::Tagged(tag)))
        .expect("zero-match tag filter should succeed");
    assert_eq!(session.due_count(), 0);
    assert!(session.conflicted().is_empty());

    let text_session = brain
        .study_session_for_saved_query(
            1_700_000_000,
            Some(&SavedQuery::Text("no_such_phrase_xyz".into())),
        )
        .expect("zero-match text filter should succeed");
    assert_eq!(text_session.due_count(), 0);
    assert!(text_session.conflicted().is_empty());
}

/// Finding 4941728259 on PR #253: conflict resolution must refuse to overwrite
/// versions that arrived after the picker loaded (or after the conflict already
/// resolved).
#[test]
fn resolve_and_pick_conflict_refuse_stale_versions() {
    use grimoire_brain::graph::study::StudyError;
    use grimoire_brain::model::{Change, Edit};

    let (_d1, mut b1) = setup_brain(1);
    let (_d2, mut b2) = setup_brain(2);
    let (_d3, mut b3) = setup_brain(3);

    let today = NodeId::Today(NaiveDate::from_ymd_opt(2026, 12, 16).expect("date"));
    let u_today = b1
        .append(Edit {
            id: OpId {
                clock: 1,
                device: 1,
            },
            dependencies: BTreeSet::new(),
            change: Change::Create {
                node: today,
                place: Place::default(),
            },
        })
        .expect("today");
    b2.import(&u_today).expect("import");
    b3.import(&u_today).expect("import");

    let token = OpId {
        clock: 2,
        device: 1,
    };
    let item = NodeId::Note(token);
    let u_create = b1
        .append(Edit {
            id: token,
            dependencies: BTreeSet::from([OpId {
                clock: 1,
                device: 1,
            }]),
            change: Change::CreateWithText {
                place: Place {
                    parent: Some(today),
                    after: None,
                },
                text: "Peak :: K2".into(),
                tag: None,
            },
        })
        .expect("create");
    b2.import(&u_create).expect("import");
    b3.import(&u_create).expect("import");

    let u1 = b1
        .append(Edit {
            id: OpId {
                clock: 3,
                device: 1,
            },
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "Peak :: Chogori".into(),
            },
        })
        .expect("v1");
    let u2 = b2
        .append(Edit {
            id: OpId {
                clock: 3,
                device: 2,
            },
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "Peak :: Godwin-Austen".into(),
            },
        })
        .expect("v2");
    b1.import(&u2).expect("import");
    let _ = u1;

    let shown = b1.study_conflicts().expect("conflicts")[0].versions();

    // A 3rd competing version arrives before save.
    let u3 = b3
        .append(Edit {
            id: OpId {
                clock: 3,
                device: 3,
            },
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: "Peak :: Mount Godwin-Austen".into(),
            },
        })
        .expect("v3");
    b1.import(&u3).expect("import");

    let err = b1
        .resolve_card_conflict_for_versions(item, "Peak :: Chogori", None, &shown)
        .expect_err("stale resolve must be refused");
    assert!(matches!(
        err.downcast_ref::<StudyError>(),
        Some(StudyError::ConflictVersionsChanged(n)) if *n == item
    ));

    let err2 = b1
        .pick_card_set_version_for_versions(item, "Peak :: Chogori", &[], &shown)
        .expect_err("stale pick must be refused");
    assert!(matches!(
        err2.downcast_ref::<StudyError>(),
        Some(StudyError::ConflictVersionsChanged(n)) if *n == item
    ));

    // With the fresh versions, saving succeeds.
    let fresh = b1.study_conflicts().expect("fresh conflicts")[0].versions();
    b1.resolve_card_conflict_for_versions(item, "Peak :: Mount Godwin-Austen", None, &fresh)
        .expect("fresh resolve should succeed");
    assert!(b1.study_conflicts().expect("resolved").is_empty());

    // Saving again against the now-resolved conflict is also refused.
    let err3 = b1
        .resolve_card_conflict_for_versions(item, "Peak :: Chogori", None, &fresh)
        .expect_err("resolved conflict must refuse stale save");
    assert!(matches!(
        err3.downcast_ref::<StudyError>(),
        Some(StudyError::ConflictVersionsChanged(n)) if *n == item
    ));
}
