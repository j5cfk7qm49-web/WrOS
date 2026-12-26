#![cfg(test)]

use std::collections::BTreeSet;

use grimoire_brain::graph::items::{
    ItemStatus, Parent, PlacementId, delete_item_command, move_placement_command,
    place_existing_command, remove_placement_command, restore_item_command,
};
use grimoire_brain::graph::projection::{
    Delta, GRAPH_PROJECTION_SCHEMA, Projection, ReferenceProjection, Revision,
};
use grimoire_brain::graph::publication::History;
use grimoire_brain::graph::query::sql::{ReferenceItem, ReferencePlacement};
use grimoire_brain::graph::query::{
    Cell, ColumnKind, Limits, NameCatalog, QueryDefinition, ReferenceStore, SavedDefinition,
    check_definition, eval_reference, parse_and_bind,
};
use grimoire_brain::graph::study::{
    CardDraft, QueryFilterResult, StudyCardState, StudyError, StudyFilter, StudySession,
    StudyState, initial_identity, prepare_capture_note_edit, prepare_create_card_note_edit,
    prepare_edit_capture_note_edit, prepare_edit_card_note_edit, prepare_grade_edit,
    prepare_resolve_card_conflict_edit,
};
use grimoire_brain::graph::{LibraryId, OperationId};
use grimoire_brain::model::{Change, Edit, NodeId, OpId, Place};
use grimoire_brain::review::{CardKey, Schedule};

use crate::common::{Store, ts};

struct Writer {
    _dir: tempfile::TempDir,
    store: Store,
    device: u64,
}

impl Writer {
    fn new(device: u64) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), device).unwrap();
        Self {
            _dir: dir,
            store,
            device,
        }
    }

    fn history(&self) -> History {
        self.store.graph_history().unwrap()
    }

    fn study(&self) -> StudyState {
        StudyState::replay(&self.history()).unwrap()
    }

    fn append(&mut self, edit: Edit) -> Vec<u8> {
        self.store.append(edit).unwrap()
    }

    fn append_graph(
        &mut self,
        prepared: &grimoire_brain::graph::items::PreparedCommand,
    ) -> Vec<u8> {
        self.store
            .append_graph(&prepared.command, &prepared.legacy)
            .unwrap()
    }

    fn import(&mut self, bytes: &[u8]) {
        if !bytes.is_empty() {
            self.store.import(bytes).unwrap();
        }
    }

    fn create_note(&mut self, place: Place, text: &str) -> (NodeId, Vec<u8>) {
        let history = self.history();
        let (id, dependencies) = history.next_legacy(self.device).unwrap();
        let node = NodeId::Note(id);
        let edit = Edit {
            id,
            dependencies,
            change: Change::CreateWithText {
                place,
                text: text.to_owned(),
                tag: None,
            },
        };
        let bytes = self.append(edit);
        (node, bytes)
    }

    fn create_card_note(&mut self, place: Place, text: &str) -> (NodeId, Vec<CardKey>, Vec<u8>) {
        let history = self.history();
        let draft = CardDraft::standalone(
            text,
            None,
            OpId {
                clock: 1,
                device: self.device,
            },
        );
        let (edit, node, cards) =
            prepare_create_card_note_edit(&history, self.device, place, &draft).unwrap();
        let bytes = self.append(edit);
        let keys = cards
            .into_iter()
            .map(|card| CardKey { node, id: card.id })
            .collect();
        (node, keys, bytes)
    }

    /// A plain v1 note with no `NoteCards` record, as rc35 writes it.
    fn create_legacy_note(&mut self, text: &str) -> (NodeId, Vec<u8>) {
        let (id, dependencies) = self.history().next_legacy(self.device).unwrap();
        let bytes = self.append(Edit {
            id,
            dependencies,
            change: Change::CreateWithText {
                place: Place::default(),
                text: text.to_owned(),
                tag: None,
            },
        });
        (NodeId::Note(id), bytes)
    }

    /// A plain v1 text edit (no `NoteCards`), as rc35 writes it.
    fn plain_edit(&mut self, item: NodeId, text: &str) -> Vec<u8> {
        let study = self.study();
        let token = study
            .items()
            .item(item)
            .unwrap()
            .tokens
            .iter()
            .find(|token| token.present)
            .unwrap()
            .id;
        let (id, dependencies) = self.history().next_legacy(self.device).unwrap();
        self.append(Edit {
            id,
            dependencies,
            change: Change::EditText {
                token,
                text: text.to_owned(),
            },
        })
    }
}

fn revision_for(library: LibraryId, history: &History) -> Revision {
    Revision {
        library,
        frontier: history.tips().clone(),
        schema: GRAPH_PROJECTION_SCHEMA,
    }
}

fn build_reference_projection(
    library: LibraryId,
    history: &History,
    study: &StudyState,
) -> ReferenceProjection {
    let empty_rev = Revision {
        library,
        frontier: BTreeSet::new(),
        schema: GRAPH_PROJECTION_SCHEMA,
    };
    let target_rev = revision_for(library, history);
    let mut proj = ReferenceProjection::new(empty_rev.clone());
    proj.apply_delta(&Delta {
        from: empty_rev,
        to: target_rev,
        changes: study.to_fact_changes(),
    })
    .unwrap();
    proj
}

#[test]
fn multiple_placements_never_duplicate_due_cards_and_grade_applies_once() {
    let lib = LibraryId(41);
    let mut w = Writer::new(1);

    let (parent_a, _) = w.create_note(Place::default(), "Outline A");
    let (parent_b, _) = w.create_note(Place::default(), "Outline B");
    let (parent_c, _) = w.create_note(Place::default(), "Outline C");
    let (card_item, keys, _) = w.create_card_note(
        Place {
            parent: Some(parent_a),
            after: None,
        },
        "{{malate}} is made from {{fumarate}}.",
    );
    assert_eq!(keys.len(), 2);

    // Place the same card item under Outline B and Outline C (3 placements total).
    for parent in [parent_b, parent_c] {
        let history = w.history();
        let cmd = place_existing_command(
            &history,
            lib,
            w.device,
            card_item,
            Parent::Item(parent),
            None,
        )
        .unwrap();
        w.append_graph(&cmd);
    }

    let history = w.history();
    let study = StudyState::replay(&history).unwrap();
    assert_eq!(study.items().placements_of(card_item).len(), 3);

    let rev = revision_for(lib, &history);
    let now = ts("2026-12-11T10:00:00-08:00");
    let session =
        StudySession::open(rev.clone(), &study, now.timestamp(), StudyFilter::All).unwrap();
    assert_eq!(session.due_count(), 2);
    let unique_keys: BTreeSet<CardKey> = session.due_cards().iter().map(|c| c.key).collect();
    assert_eq!(unique_keys.len(), 2);

    // Also verify via ReferenceProjection ReadRevision adapter.
    let proj = build_reference_projection(lib, &history, &study);
    let read = proj.open_read().unwrap();
    let proj_session =
        StudySession::open_from_read(&read, &study, now.timestamp(), StudyFilter::All).unwrap();
    assert_eq!(proj_session.due_cards(), session.due_cards());

    // Grade the first card once; it disappears across all 3 placements.
    let first_key = session.next_due().unwrap().key;
    let grade_edit = prepare_grade_edit(&history, &study, w.device, first_key, 4, now).unwrap();
    w.append(grade_edit);

    let study = w.study();
    let after_grade = study.due_cards(now.timestamp(), None);
    assert_eq!(after_grade.count, 1);
    assert_ne!(after_grade.next().unwrap().key, first_key);

    // Remove all 3 placements so the item becomes Unfiled; the remaining card is still due.
    let placements: Vec<PlacementId> = study
        .items()
        .placements_of(card_item)
        .into_iter()
        .map(|p| p.id)
        .collect();
    for placement_id in placements {
        let history = w.history();
        let cmd = remove_placement_command(&history, lib, w.device, placement_id).unwrap();
        w.append_graph(&cmd);
    }

    let study = w.study();
    assert_eq!(study.items().status(card_item), ItemStatus::Unfiled);
    let unfiled_due = study.due_cards(now.timestamp(), None);
    assert_eq!(unfiled_due.count, 1);
    assert_ne!(unfiled_due.next().unwrap().key, first_key);
}

#[test]
fn joined_query_never_duplicates_due_cards_and_rejects_incomplete_or_cancelled() {
    let lib = LibraryId(42);
    let mut w = Writer::new(1);

    let (parent_a, _) = w.create_note(Place::default(), "Project A");
    let (parent_b, _) = w.create_note(Place::default(), "Project B");
    let (card_item, keys, _) = w.create_card_note(
        Place {
            parent: Some(parent_a),
            after: None,
        },
        "Estuary :: Where river meets tide",
    );
    assert_eq!(keys.len(), 1);
    let (_other_card, _, _) =
        w.create_card_note(Place::default(), "Unrelated :: Should be filtered out");

    // Place card_item under Project B as well so a placement join yields 2 rows for card_item.
    {
        let history = w.history();
        let cmd = place_existing_command(
            &history,
            lib,
            w.device,
            card_item,
            Parent::Item(parent_b),
            None,
        )
        .unwrap();
        w.append_graph(&cmd);
    }

    let history = w.history();
    let study = StudyState::replay(&history).unwrap();
    let rev = revision_for(lib, &history);

    // Build a real session-8 ReferenceStore with both placements of card_item and evaluate a
    // joined query `return (?i, ?p) where placed(?p, ?parent, ?i), item(?i)` that emits 2 rows
    // for the same item.
    let mut ref_store = ReferenceStore::default();
    for (&id, item) in study.items().items() {
        ref_store.items.push(ReferenceItem {
            id,
            body: item.body.clone(),
            status: study.items().status(id),
        });
    }
    for placement in study.items().placements().values() {
        ref_store.placements.push(ReferencePlacement {
            id: placement.id,
            parent: placement.position.parent,
            child: placement.child,
        });
    }
    let query = parse_and_bind(
        "return (?i, ?p) where placed(?p, ?parent, ?i), item(?i).",
        &NameCatalog::default(),
        Limits::default(),
    )
    .unwrap();
    let saved = SavedDefinition {
        version: 1,
        definition: QueryDefinition::Advanced(query),
    };
    let checked = check_definition(&saved, Limits::default()).unwrap();
    let raw_rows = eval_reference(&ref_store, &checked, 100, 0).unwrap();
    let matching_rows: Vec<Vec<Cell>> = raw_rows
        .into_iter()
        .filter(|row| row[0] == Cell::Item(card_item))
        .collect();
    assert_eq!(
        matching_rows.len(),
        2,
        "joined placement query should produce 2 rows for the multi-placed item"
    );

    let complete_result = QueryFilterResult {
        revision: rev.clone(),
        columns: vec![ColumnKind::Item, ColumnKind::Placement],
        rows: matching_rows.clone(),
        complete: true,
        cancelled: false,
        truncated: false,
    };

    let now = ts("2026-12-11T10:00:00-08:00").timestamp();
    let session = StudySession::open(
        rev.clone(),
        &study,
        now,
        StudyFilter::Query {
            result: complete_result.clone(),
            item_column: None,
        },
    )
    .unwrap();
    assert_eq!(session.due_count(), 1);
    assert_eq!(session.next_due().unwrap().key, keys[0]);

    // Verify ReadRevision adapter agrees.
    let proj = build_reference_projection(lib, &history, &study);
    let read = proj.open_read().unwrap();
    let proj_session = StudySession::open_from_read(
        &read,
        &study,
        now,
        StudyFilter::Query {
            result: complete_result.clone(),
            item_column: Some(0),
        },
    )
    .unwrap();
    assert_eq!(proj_session.due_cards(), session.due_cards());

    // Cancelled query must be rejected.
    let mut cancelled = complete_result.clone();
    cancelled.cancelled = true;
    assert!(matches!(
        StudySession::open(
            rev.clone(),
            &study,
            now,
            StudyFilter::Query {
                result: cancelled,
                item_column: None,
            },
        ),
        Err(StudyError::QueryCancelled)
    ));

    // Incomplete query must be rejected.
    let mut incomplete = complete_result.clone();
    incomplete.complete = false;
    assert!(matches!(
        StudySession::open(
            rev.clone(),
            &study,
            now,
            StudyFilter::Query {
                result: incomplete,
                item_column: None,
            },
        ),
        Err(StudyError::QueryIncomplete)
    ));

    // Truncated query must be rejected.
    let mut truncated = complete_result.clone();
    truncated.truncated = true;
    assert!(matches!(
        StudySession::open(
            rev.clone(),
            &study,
            now,
            StudyFilter::Query {
                result: truncated,
                item_column: None,
            },
        ),
        Err(StudyError::QueryIncomplete)
    ));

    // Stale revision must be rejected.
    let mut stale = complete_result.clone();
    stale.revision.frontier = BTreeSet::new();
    assert!(matches!(
        StudySession::open(
            rev.clone(),
            &study,
            now,
            StudyFilter::Query {
                result: stale,
                item_column: None,
            },
        ),
        Err(StudyError::StaleRevision)
    ));

    // Missing item column must be rejected.
    let no_item_col = QueryFilterResult {
        revision: rev.clone(),
        columns: vec![ColumnKind::Placement],
        rows: vec![vec![matching_rows[0][1].clone()]],
        complete: true,
        cancelled: false,
        truncated: false,
    };
    assert!(matches!(
        StudySession::open(
            rev.clone(),
            &study,
            now,
            StudyFilter::Query {
                result: no_item_col,
                item_column: None,
            },
        ),
        Err(StudyError::MissingItemColumn)
    ));

    // Explicit non-item column index must be rejected.
    assert!(matches!(
        StudySession::open(
            rev,
            &study,
            now,
            StudyFilter::Query {
                result: complete_result,
                item_column: Some(1),
            },
        ),
        Err(StudyError::InvalidItemColumn(1))
    ));
}

#[test]
fn child_answers_use_live_outline_order_first_placement_per_distinct_child_and_survive_edits() {
    let lib = LibraryId(43);
    let mut w = Writer::new(1);

    let (parent_card, keys, _) = w.create_card_note(Place::default(), "Steps ::");
    assert_eq!(keys.len(), 1);
    let card_key = keys[0];

    // Before children exist, the card awaits children and cannot be graded.
    let now = ts("2026-12-11T11:00:00-08:00");
    let history = w.history();
    let study = StudyState::replay(&history).unwrap();
    assert_eq!(
        study.card(card_key).unwrap().state,
        StudyCardState::AwaitingChildren
    );
    assert_eq!(study.due_cards(now.timestamp(), None).count, 0);
    assert!(matches!(
        prepare_grade_edit(&history, &study, w.device, card_key, 4, now),
        Err(StudyError::MissingChildAnswer(k)) if k == card_key
    ));

    // Add children: Alpha, Beta, blank, and Gamma (which we will delete).
    let (child_alpha, _) = w.create_note(
        Place {
            parent: Some(parent_card),
            after: None,
        },
        "Alpha",
    );
    let (child_beta, _) = w.create_note(
        Place {
            parent: Some(parent_card),
            after: Some(child_alpha),
        },
        "Beta",
    );
    let (child_blank, _) = w.create_note(
        Place {
            parent: Some(parent_card),
            after: Some(child_beta),
        },
        "   ",
    );
    let (child_gamma, _) = w.create_note(
        Place {
            parent: Some(parent_card),
            after: Some(child_blank),
        },
        "Gamma",
    );

    // Place Alpha a SECOND time under parent_card (after Beta).
    {
        let history = w.history();
        let cmd = place_existing_command(
            &history,
            lib,
            w.device,
            child_alpha,
            Parent::Item(parent_card),
            Some(PlacementId::Legacy(child_beta)),
        )
        .unwrap();
        w.append_graph(&cmd);
    }

    // Delete Gamma globally so it must not appear in the answer.
    {
        let history = w.history();
        let cmd = delete_item_command(&history, lib, w.device, child_gamma).unwrap();
        w.append_graph(&cmd);
    }

    let history = w.history();
    let study = StudyState::replay(&history).unwrap();
    let due = study.due_cards(now.timestamp(), None);
    assert_eq!(due.count, 1);
    assert_eq!(due.next().unwrap().key, card_key);
    assert_eq!(due.next().unwrap().answer, "• Alpha\n• Beta");

    // Verify ReadRevision adapter produces the exact same deduplicated child answer.
    let proj = build_reference_projection(lib, &history, &study);
    let read = proj.open_read().unwrap();
    let proj_session =
        StudySession::open_from_read(&read, &study, now.timestamp(), StudyFilter::All).unwrap();
    assert_eq!(proj_session.next_due().unwrap().answer, "• Alpha\n• Beta");

    // Grade the card, then edit Beta and move Beta before Alpha.
    let grade = prepare_grade_edit(&history, &study, w.device, card_key, 3, now).unwrap();
    w.append(grade);

    let history = w.history();
    let study = StudyState::replay(&history).unwrap();
    let (edit_beta, _) = prepare_edit_card_note_edit(
        &history,
        &study,
        w.device,
        child_beta,
        "Beta revised",
        BTreeSet::new(),
    )
    .unwrap();
    w.append(edit_beta);

    // Move Beta's legacy placement to the start (after: None) of parent_card.
    {
        let history = w.history();
        let cmd = move_placement_command(
            &history,
            lib,
            w.device,
            PlacementId::Legacy(child_beta),
            Parent::Item(parent_card),
            None,
        )
        .unwrap();
        w.append_graph(&cmd);
    }

    let study = w.study();
    let card = study.card(card_key).unwrap();
    assert_eq!(card.key, card_key);
    assert_eq!(card.answer, "• Beta revised\n• Alpha");
    assert_eq!(card.review_count, 1);
}

#[test]
fn card_identities_survive_edits_reorders_and_old_grades_replay() {
    let mut a = Writer::new(1);
    let mut b = Writer::new(2);

    let (cloze_node, cloze_keys, b1) =
        a.create_card_note(Place::default(), "{{one}} goes before {{two}}");
    let (two_way_node, two_way_keys, b2) =
        a.create_card_note(Place::default(), "mistletoe ::: gui");
    assert_eq!(cloze_keys.len(), 2);
    assert_eq!(two_way_keys.len(), 2);

    b.import(&b1);
    b.import(&b2);

    // Device 1 grades cloze[0] twice with a backwards clock jump on the second review.
    let t1 = ts("2026-11-22T23:58:00-08:00");
    let t2_backwards = ts("2026-11-22T23:40:00-08:00");
    let g1_bytes = {
        let history = a.history();
        let study = StudyState::replay(&history).unwrap();
        let g1 = prepare_grade_edit(&history, &study, a.device, cloze_keys[0], 4, t1).unwrap();
        a.append(g1)
    };
    let g2_bytes = {
        let history = a.history();
        let study = StudyState::replay(&history).unwrap();
        let g2 =
            prepare_grade_edit(&history, &study, a.device, cloze_keys[0], 3, t2_backwards).unwrap();
        a.append(g2)
    };

    // Device 2 independently grades cloze[0] earlier in UTC.
    let t0_device_b = ts("2026-11-22T18:00:00+09:00");
    let g0_bytes = {
        let history = b.history();
        let study = StudyState::replay(&history).unwrap();
        let g0 =
            prepare_grade_edit(&history, &study, b.device, cloze_keys[0], 5, t0_device_b).unwrap();
        b.append(g0)
    };

    // Merge both devices in opposite orders and verify identical schedule replay.
    a.import(&g0_bytes);
    b.import(&g1_bytes);
    b.import(&g2_bytes);
    assert_eq!(
        a.study().schedule(cloze_keys[0]),
        b.study().schedule(cloze_keys[0])
    );

    // Edit & reorder both notes on device 1.
    {
        let history = a.history();
        let study = StudyState::replay(&history).unwrap();
        let (edit1, updated_cloze) = prepare_edit_card_note_edit(
            &history,
            &study,
            a.device,
            cloze_node,
            "After {{two}}, recall {{one}}",
            BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(updated_cloze[0].id, cloze_keys[1].id);
        assert_eq!(updated_cloze[1].id, cloze_keys[0].id);
        a.append(edit1);
    }
    {
        let history = a.history();
        let study = StudyState::replay(&history).unwrap();
        let (edit2, updated_two_way) = prepare_edit_card_note_edit(
            &history,
            &study,
            a.device,
            two_way_node,
            "Mistletoe ::: le gui",
            BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(updated_two_way[0].id, two_way_keys[0].id);
        assert_eq!(updated_two_way[1].id, two_way_keys[1].id);
        a.append(edit2);
    }

    let study_a = a.study();
    let events = study_a.review_events(cloze_keys[0]);
    assert_eq!(events.len(), 3);
    assert!(
        events
            .iter()
            .any(|(_, r)| r.observed_at == t2_backwards && r.effective_at == t1.timestamp())
    );

    let expected_schedule =
        Schedule::replay(events.iter().map(|(id, review)| (*id, review))).unwrap();
    assert_eq!(study_a.schedule(cloze_keys[0]), expected_schedule);
    assert_eq!(study_a.card(cloze_keys[0]).unwrap().review_count, 3);
}

#[test]
fn deleted_items_hide_cards_and_retain_events_for_restore() {
    let lib = LibraryId(44);
    let mut w = Writer::new(1);

    let (item, keys, _) = w.create_card_note(Place::default(), "Mercury :: Hg");
    let card_key = keys[0];

    let t1 = ts("2026-11-01T09:00:00-08:00");
    {
        let history = w.history();
        let study = StudyState::replay(&history).unwrap();
        let g1 = prepare_grade_edit(&history, &study, w.device, card_key, 4, t1).unwrap();
        w.append(g1);
    }
    let t2 = ts("2026-11-10T09:00:00-08:00");
    {
        let history = w.history();
        let study = StudyState::replay(&history).unwrap();
        let g2 = prepare_grade_edit(&history, &study, w.device, card_key, 5, t2).unwrap();
        w.append(g2);
    }

    // Delete via graph command.
    let deletion_op = {
        let history = w.history();
        let cmd = delete_item_command(&history, lib, w.device, item).unwrap();
        let op = OperationId::Graph(cmd.command.id);
        w.append_graph(&cmd);
        op
    };

    let far_future = ts("2030-01-01T00:00:00-08:00");
    let history = w.history();
    let study = StudyState::replay(&history).unwrap();
    assert_eq!(
        study.card(card_key).unwrap().state,
        StudyCardState::HiddenDeleted
    );
    assert_eq!(study.due_cards(far_future.timestamp(), None).count, 0);
    assert!(matches!(
        prepare_grade_edit(&history, &study, w.device, card_key, 4, far_future),
        Err(StudyError::ItemDeleted(id)) if id == item
    ));
    // Events and schedule are retained while deleted.
    assert_eq!(study.review_events(card_key).len(), 2);
    assert_eq!(study.schedule(card_key).unwrap().reviews, 2);

    // Restore via graph command.
    {
        let history = w.history();
        let cmd = restore_item_command(&history, lib, w.device, item, deletion_op).unwrap();
        w.append_graph(&cmd);
    }

    let study = w.study();
    assert_eq!(study.card(card_key).unwrap().state, StudyCardState::Ready);
    assert_eq!(study.review_events(card_key).len(), 2);
    assert_eq!(study.schedule(card_key).unwrap().reviews, 2);
    let restored_due = study.due_cards(far_future.timestamp(), None);
    assert_eq!(restored_due.count, 1);
    assert_eq!(restored_due.next().unwrap().key, card_key);
    assert_eq!(restored_due.next().unwrap().reviews, 2);

    // Legacy v1 Delete and Restore also hide cards while retaining review events.
    let legacy_del_id = {
        let history = w.history();
        let (id, dependencies) = history.next_legacy(w.device).unwrap();
        let mut members = BTreeSet::new();
        members.insert(item);
        w.append(Edit {
            id,
            dependencies,
            change: Change::Delete { members },
        });
        id
    };
    let study = w.study();
    assert_eq!(
        study.card(card_key).unwrap().state,
        StudyCardState::HiddenDeleted
    );
    assert_eq!(study.review_events(card_key).len(), 2);

    {
        let history = w.history();
        let (id, dependencies) = history.next_legacy(w.device).unwrap();
        w.append(Edit {
            id,
            dependencies,
            change: Change::Restore {
                deletion: legacy_del_id,
            },
        });
    }
    let study = w.study();
    assert_eq!(study.card(card_key).unwrap().state, StudyCardState::Ready);
    assert_eq!(study.schedule(card_key).unwrap().reviews, 2);
}

#[test]
fn conflicted_card_text_requires_conflict_review_before_grading_and_keeps_events() {
    let lib = LibraryId(45);
    let mut a = Writer::new(1);
    let mut b = Writer::new(2);

    let (item, keys, create_bytes) =
        a.create_card_note(Place::default(), "Capital of France :: Paris");
    let card_key = keys[0];

    let t1 = ts("2026-11-01T09:00:00-08:00");
    let grade_bytes = {
        let history = a.history();
        let study = StudyState::replay(&history).unwrap();
        let g1 = prepare_grade_edit(&history, &study, a.device, card_key, 4, t1).unwrap();
        a.append(g1)
    };

    // Replicate base note + grade to device 2 before concurrent edits.
    b.import(&create_bytes);
    b.import(&grade_bytes);

    // Device 1 and Device 2 concurrently edit the card text.
    {
        let history = a.history();
        let study = StudyState::replay(&history).unwrap();
        let (edit_a, _) = prepare_edit_card_note_edit(
            &history,
            &study,
            a.device,
            item,
            "Capital of France :: Paris (Ile-de-France)",
            BTreeSet::new(),
        )
        .unwrap();
        a.append(edit_a);
    }
    let edit_b_bytes = {
        let history = b.history();
        let study = StudyState::replay(&history).unwrap();
        let (edit_b, _) = prepare_edit_card_note_edit(
            &history,
            &study,
            b.device,
            item,
            "Capital of France :: Lutece / Paris",
            BTreeSet::new(),
        )
        .unwrap();
        b.append(edit_b)
    };

    // Merge concurrent edits.
    a.import(&edit_b_bytes);

    let far_future = ts("2030-01-01T00:00:00-08:00");
    let history = a.history();
    let study = StudyState::replay(&history).unwrap();
    let rev = revision_for(lib, &history);

    // Conflict is detected, competing text + card sets are preserved, and the old review event stays attached.
    let conflict = study
        .card_conflict(item)
        .expect("concurrent card edits must produce a conflict");
    assert_eq!(conflict.text_alternatives.len(), 1);
    assert_eq!(conflict.text_alternatives[0].len(), 2);
    assert_eq!(conflict.card_set_alternatives.len(), 2);
    assert_eq!(conflict.attached_events.len(), 1);
    assert_eq!(conflict.attached_events[0].1.card, card_key);

    // StudySession hides the conflicted card from normal due cards and surfaces it for conflict review.
    let session =
        StudySession::open(rev, &study, far_future.timestamp(), StudyFilter::All).unwrap();
    assert_eq!(session.due_count(), 0);
    assert_eq!(session.conflicted().len(), 1);
    assert_eq!(session.conflicted()[0].item, item);

    // Grading or blind editing is refused until the conflict is resolved.
    assert!(matches!(
        prepare_grade_edit(&history, &study, a.device, card_key, 4, far_future),
        Err(StudyError::CardConflicted(k)) if k == card_key
    ));
    assert!(matches!(
        prepare_edit_card_note_edit(
            &history,
            &study,
            a.device,
            item,
            "Capital of France :: Paris",
            BTreeSet::new(),
        ),
        Err(StudyError::TextConflictRequiresResolution(id)) if id == item
    ));

    // Resolve the conflict explicitly; CardKey and prior review event survive.
    let (resolve_edit, resolved_cards) = prepare_resolve_card_conflict_edit(
        &history,
        &study,
        a.device,
        item,
        "Capital of France :: Paris (resolved)",
        None,
    )
    .unwrap();
    assert_eq!(resolved_cards.len(), 1);
    assert_eq!(resolved_cards[0].id, card_key.id);
    a.append(resolve_edit);

    let history = a.history();
    let study = StudyState::replay(&history).unwrap();
    assert!(study.card_conflict(item).is_none());
    assert_eq!(study.card(card_key).unwrap().state, StudyCardState::Ready);
    assert_eq!(study.review_events(card_key).len(), 1);

    // Grading now succeeds and advances the preserved schedule to 2 reviews.
    let g2 = prepare_grade_edit(&history, &study, a.device, card_key, 5, far_future).unwrap();
    a.append(g2);
    let study = a.study();
    assert_eq!(study.schedule(card_key).unwrap().reviews, 2);
}

#[test]
fn source_capture_suppresses_accidental_cards_and_make_card_creates_linked_draft() {
    let mut w = Writer::new(1);
    let (work, _) = w.create_note(Place::default(), "Field Guide to Estuaries");

    // Save a reader highlight whose quote contains `::` and `{{...}}` syntax.
    let capture = {
        let history = w.history();
        let mut links = BTreeSet::new();
        links.insert(work);
        let (edit, capture_id) = prepare_capture_note_edit(
            &history,
            w.device,
            Place::default(),
            "\"Salinity :: 35 ppt and {{halocline}} boundary\"",
            None,
            links,
        )
        .unwrap();
        w.append(edit);
        capture_id
    };

    let now = ts("2026-12-11T12:00:00-08:00").timestamp();
    let history = w.history();
    let study = StudyState::replay(&history).unwrap();
    assert!(study.cards_for_item(capture).is_empty());
    assert_eq!(study.due_cards(now, None).count, 0);

    // Start "Make card..." from the capture: creates a separate linked card draft.
    let mut draft = CardDraft::from_capture(
        capture,
        "Salinity of seawater :: 35 ppt",
        None,
        OpId {
            clock: 99,
            device: w.device,
        },
    );
    assert_eq!(draft.source_capture, Some(capture));
    assert!(draft.added_links.contains(&capture));
    assert_eq!(draft.preview_cards.len(), 1);

    // Editing the draft preserves preview card identity.
    let initial_preview_id = draft.preview_cards[0].id;
    draft.set_text(
        "Average ocean salinity :: 35 ppt",
        OpId {
            clock: 100,
            device: w.device,
        },
    );
    assert_eq!(draft.preview_cards[0].id, initial_preview_id);

    let (card_edit, card_node, cards) =
        prepare_create_card_note_edit(&history, w.device, Place::default(), &draft).unwrap();
    w.append(card_edit);
    assert_ne!(card_node, capture);
    assert_eq!(cards.len(), 1);

    let history = w.history();
    let study = StudyState::replay(&history).unwrap();
    // Capture still has zero cards; the new card item has 1 due card linked to capture.
    assert!(study.cards_for_item(capture).is_empty());
    let due = study.due_cards(now, None);
    assert_eq!(due.count, 1);
    assert_eq!(due.next().unwrap().key.node, card_node);

    let snapshot = history.v1_snapshot().unwrap();
    let links: Vec<NodeId> = snapshot.links(card_node);
    assert!(links.contains(&capture));
}

#[test]
fn legacy_note_without_notecards_derives_cards_and_replays_old_grades() {
    let mut w = Writer::new(1);
    let (legacy_node, _) = w.create_note(Place::default(), "Old capital :: Tokyo");

    let now = ts("2026-11-05T09:00:00-08:00");
    let study = w.study();
    let cards = study.cards_for_item(legacy_node);
    assert_eq!(cards.len(), 1);
    let key = cards[0].key;
    assert_eq!(
        key.id.created,
        grimoire_brain::graph::study::initial_identity(legacy_node)
    );

    // Grade the derived legacy card, then edit the note; the derived CardId survives.
    let history = w.history();
    let grade = prepare_grade_edit(&history, &study, w.device, key, 4, now).unwrap();
    w.append(grade);

    let history = w.history();
    let study = StudyState::replay(&history).unwrap();
    let (edit, updated) = prepare_edit_card_note_edit(
        &history,
        &study,
        w.device,
        legacy_node,
        "Capital of Japan :: Tokyo",
        BTreeSet::new(),
    )
    .unwrap();
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0].id, key.id);
    w.append(edit);

    let study = w.study();
    assert_eq!(study.review_events(key).len(), 1);
    assert_eq!(study.schedule(key).unwrap().reviews, 1);
}

#[test]
fn undone_review_still_replays_and_capture_edits_stay_card_free() {
    let mut w = Writer::new(1);
    let (work, _) = w.create_note(Place::default(), "Source Book");
    let capture = {
        let history = w.history();
        let mut links = BTreeSet::new();
        links.insert(work);
        let (edit, id) = prepare_capture_note_edit(
            &history,
            w.device,
            Place::default(),
            "Quote :: alpha",
            None,
            links,
        )
        .unwrap();
        w.append(edit);
        id
    };
    // Editing the capture text keeps cards empty even with `::` and `{{...}}`.
    {
        let history = w.history();
        let study = StudyState::replay(&history).unwrap();
        let edit = prepare_edit_capture_note_edit(
            &history,
            &study,
            w.device,
            capture,
            "Revised quote :: {{beta}}",
            BTreeSet::new(),
        )
        .unwrap();
        w.append(edit);
    }
    assert!(w.study().cards_for_item(capture).is_empty());

    // Grades are append-only even if an Undo targets the ReviewCard edit.
    let (_card_node, keys, _) = w.create_card_note(Place::default(), "River :: Thames");
    let key = keys[0];
    let now = ts("2026-12-11T14:00:00-08:00");
    let review_op = {
        let history = w.history();
        let study = StudyState::replay(&history).unwrap();
        let edit = prepare_grade_edit(&history, &study, w.device, key, 4, now).unwrap();
        let op = edit.id;
        w.append(edit);
        op
    };
    {
        let history = w.history();
        let (id, dependencies) = history.next_legacy(w.device).unwrap();
        w.append(Edit {
            id,
            dependencies,
            change: Change::Undo { target: review_op },
        });
    }
    let study = w.study();
    assert_eq!(study.review_events(key).len(), 1);
    assert_eq!(study.schedule(key).unwrap().reviews, 1);
}

#[cfg(feature = "runtime")]
#[test]
fn sqlite_projection_agrees_with_study_state_on_multi_placement_and_child_answers() {
    use grimoire_brain::graph::projection::SqliteProjection;

    let lib = LibraryId(46);
    let mut w = Writer::new(1);
    let (parent_a, _) = w.create_note(Place::default(), "Desk A");
    let (parent_b, _) = w.create_note(Place::default(), "Desk B");
    let (card_item, keys, _) = w.create_card_note(
        Place {
            parent: Some(parent_a),
            after: None,
        },
        "Layers ::",
    );
    let (child_one, _) = w.create_note(
        Place {
            parent: Some(card_item),
            after: None,
        },
        "Top",
    );
    let (_child_two, _) = w.create_note(
        Place {
            parent: Some(card_item),
            after: Some(child_one),
        },
        "Bottom",
    );

    // Place card_item under Desk B as well, and place child_one a second time under card_item.
    for (child, parent) in [(card_item, parent_b), (child_one, card_item)] {
        let history = w.history();
        let cmd =
            place_existing_command(&history, lib, w.device, child, Parent::Item(parent), None)
                .unwrap();
        w.append_graph(&cmd);
    }

    let history = w.history();
    let study = StudyState::replay(&history).unwrap();
    let empty_rev = Revision {
        library: lib,
        frontier: BTreeSet::new(),
        schema: GRAPH_PROJECTION_SCHEMA,
    };
    let target_rev = revision_for(lib, &history);
    let delta = Delta {
        from: empty_rev.clone(),
        to: target_rev.clone(),
        changes: study.to_fact_changes(),
    };

    let mut ref_proj = ReferenceProjection::new(empty_rev.clone());
    ref_proj.apply_delta(&delta).unwrap();

    let tmp = tempfile::tempdir().unwrap();
    let mut sql_proj = SqliteProjection::open_in_cache(tmp.path(), empty_rev).unwrap();
    sql_proj.apply_delta(&delta).unwrap();

    let now = ts("2026-12-11T13:00:00-08:00").timestamp();
    let ref_read = ref_proj.open_read().unwrap();
    let sql_read = sql_proj.open_read().unwrap();

    let direct = StudySession::open(target_rev, &study, now, StudyFilter::All).unwrap();
    let from_ref = StudySession::open_from_read(&ref_read, &study, now, StudyFilter::All).unwrap();
    let from_sql = StudySession::open_from_read(&sql_read, &study, now, StudyFilter::All).unwrap();

    assert_eq!(direct.due_count(), 1);
    assert_eq!(direct.next_due().unwrap().key, keys[0]);
    assert_eq!(direct.next_due().unwrap().answer, "• Top\n• Bottom");
    assert_eq!(from_ref.due_cards(), direct.due_cards());
    assert_eq!(from_sql.due_cards(), direct.due_cards());
}

/// Finding 4906663315: resolving a text conflict on a legacy card that has no
/// saved `NoteCards` must keep the card's derived identity and its grades.
#[test]
fn r114_legacy_card_conflict_resolution_keeps_prior_grades() {
    let mut a = Writer::new(1);
    let mut b = Writer::new(2);

    let (item, create_bytes) = a.create_legacy_note("Capital :: Paris");
    let study = a.study();
    let cards = study.cards_for_item(item);
    assert_eq!(cards.len(), 1);
    let key = cards[0].key;
    assert_eq!(key.id.created, initial_identity(item));
    assert!(study.saved_card_versions(item).is_none());

    let grade_bytes = {
        let history = a.history();
        let grade = prepare_grade_edit(
            &history,
            &study,
            a.device,
            key,
            4,
            ts("2026-11-01T09:00:00-08:00"),
        )
        .unwrap();
        a.append(grade)
    };
    b.import(&create_bytes);
    b.import(&grade_bytes);

    // Two concurrent plain text edits, neither writing NoteCards.
    a.plain_edit(item, "Capital :: Paris (city)");
    let b_edit = b.plain_edit(item, "Capital :: Lutece");
    a.import(&b_edit);

    let history = a.history();
    let study = StudyState::replay(&history).unwrap();
    assert!(study.card_conflict(item).is_some());
    assert!(study.saved_card_versions(item).is_none());

    let (edit, resolved) = prepare_resolve_card_conflict_edit(
        &history,
        &study,
        a.device,
        item,
        "Capital :: Paris",
        None,
    )
    .unwrap();
    assert_eq!(resolved.len(), 1);
    assert_eq!(
        resolved[0].id, key.id,
        "the surviving legacy card must keep its derived identity"
    );
    a.append(edit);

    let study = a.study();
    assert!(study.card_conflict(item).is_none());
    let card = study
        .card(key)
        .expect("the graded card survives resolution");
    assert_eq!(card.state, StudyCardState::Ready);
    assert_eq!(card.review_count, 1);
    assert_eq!(study.schedule(key).unwrap().reviews, 1);
}

/// Finding 4906663319: a grade must be checked against the history that will
/// receive it. An older `StudyState` that still shows the card as ready must
/// not be used with a newer `History` that deleted the item.
#[test]
fn r114_grade_refuses_study_state_from_another_revision() {
    let lib = LibraryId(114);
    let mut w = Writer::new(1);
    let history = w.history();
    let draft = CardDraft::standalone(
        "Mercury :: Hg",
        None,
        OpId {
            clock: 1,
            device: 1,
        },
    );
    let (edit, item, cards) =
        prepare_create_card_note_edit(&history, w.device, Place::default(), &draft).unwrap();
    w.append(edit);
    let key = CardKey {
        node: item,
        id: cards[0].id,
    };

    let old_study = w.study();
    assert_eq!(old_study.card(key).unwrap().state, StudyCardState::Ready);

    let deletion = delete_item_command(&w.history(), lib, w.device, item).unwrap();
    w.store
        .append_graph(&deletion.command, &deletion.legacy)
        .unwrap();
    let new_history = w.history();
    assert!(
        new_history
            .tips()
            .contains(&OperationId::Graph(deletion.command.id))
    );

    let result = prepare_grade_edit(
        &new_history,
        &old_study,
        w.device,
        key,
        4,
        ts("2026-11-02T09:00:00-08:00"),
    );
    assert!(
        matches!(result, Err(StudyError::StudyStateStale)),
        "a stale study state must not prepare a grade: {result:?}"
    );

    // A study replayed from the same history still refuses, for the right reason.
    let fresh = StudyState::replay(&new_history).unwrap();
    assert!(matches!(
        prepare_grade_edit(
            &new_history,
            &fresh,
            w.device,
            key,
            4,
            ts("2026-11-02T09:00:00-08:00"),
        ),
        Err(StudyError::ItemDeleted(id)) if id == item
    ));
}
