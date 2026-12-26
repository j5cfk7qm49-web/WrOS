#![cfg(test)]
//! Round 114: CodeRabbit Major findings on PR #250 for study capture.

use chrono::{DateTime, FixedOffset};
use grimoire_brain::graph::items::delete_item_command;
use grimoire_brain::graph::publication::History;
use grimoire_brain::graph::study::{
    CardDraft, StudyCardState, StudyError, StudyState, initial_identity,
    prepare_create_card_note_edit, prepare_grade_edit, prepare_resolve_card_conflict_edit,
};
use grimoire_brain::graph::{LibraryId, OperationId};
use grimoire_brain::loro_store::PagedLoroStore;
use grimoire_brain::model::{Change, Edit, NodeId, OpId, Place};
use grimoire_brain::review::CardKey;
use grimoire_brain::storage::Journal;

type Store = Journal<PagedLoroStore>;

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

    fn import(&mut self, bytes: &[u8]) {
        if !bytes.is_empty() {
            self.store.import(bytes).unwrap();
        }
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

fn ts(value: &str) -> DateTime<FixedOffset> {
    DateTime::parse_from_rfc3339(value).unwrap()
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
