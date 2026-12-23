//! Brain session 14: Study adapter and capture card suppression on `PagedBrain`.

use std::collections::BTreeSet;

use chrono::{DateTime, FixedOffset};

use crate::graph::LibraryId;
use crate::graph::items::PlacementId;
use crate::graph::projection::{GRAPH_PROJECTION_SCHEMA, Revision};
use crate::graph::publication::History;
use crate::graph::study::{
    CardConflict, CardDraft, ConflictVersions, StudyFilter, StudySession, StudyState,
    prepare_capture_note_edit, prepare_create_card_note_edit, prepare_edit_capture_note_edit,
    prepare_grade_edit, prepare_pick_card_set_edit, prepare_pick_card_set_for_versions,
    prepare_resolve_card_conflict_edit, prepare_resolve_card_conflict_for_versions,
};
use crate::model::{NodeId, Place};
use crate::projection::{Result, read_note};
use crate::review::{Card, CardKey};
use crate::schema::SavedQuery;
use crate::search;

use super::PagedBrain;

const SAVED_QUERY_PAGE_SIZE: usize = 1024;

fn history_revision(history: &History) -> Revision {
    Revision {
        library: history.library.unwrap_or(LibraryId(0)),
        frontier: history.tips().clone(),
        schema: GRAPH_PROJECTION_SCHEMA,
    }
}

#[cfg(test)]
thread_local! {
    static REPLAYED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn replay_study(history: &History) -> Result<StudyState> {
    let study = StudyState::replay(history)?;
    #[cfg(test)]
    REPLAYED.with(|count| count.set(count.get() + study.all_review_events().len()));
    Ok(study)
}

impl PagedBrain {
    // Sessions, filters and the next grade share one authoritative replay.
    // A new frontier (including an import or undo) invalidates it.
    fn current_study(&mut self, history: &History) -> Result<&StudyState> {
        let revision = history_revision(history);
        let cached = match self.study_cache.take() {
            Some(cached) if cached.0 == revision => cached,
            _ => (revision, replay_study(history)?),
        };
        Ok(&self.study_cache.insert(cached).1)
    }

    /// Current logical revision for pinning Study sessions and query filters.
    pub fn study_revision(&mut self) -> Result<Revision> {
        self.journal.require_healthy()?;
        let history = self.journal.graph_history()?;
        Ok(history_revision(&history))
    }

    /// When a card was last graded here or on another device, in UTC seconds, and `true`. Before
    /// the first grade, when a note was last saved on this one, and `false`: before the library was
    /// opened, or since then in one that had none before. `None` when neither is known.
    pub fn last_studied(&mut self) -> Result<Option<(i64, bool)>> {
        self.journal.require_healthy()?;
        let history = self.journal.graph_history()?;
        let graded = self
            .current_study(&history)?
            .all_review_events()
            .values()
            .map(|review| review.effective_at)
            .max();
        if let Some(graded) = graded {
            return Ok(Some((graded, true)));
        }
        // From before this library was opened if there is one: opening the Outline can save today's
        // note, with the very date that is in question. In a new library, what was saved since is
        // all there is, and the first of it still shows a clock that jumps ahead later.
        let saved = self
            .saved_before
            .or_else(|| super::first_saved(&self.store_root));
        Ok(saved.map(|time| (DateTime::<chrono::Utc>::from(time).timestamp(), false)))
    }

    /// Open a deduplicated `StudySession` at the current revision.
    pub fn study_session(&mut self, now: i64, filter: StudyFilter) -> Result<StudySession> {
        self.journal.require_healthy()?;
        let history = self.journal.graph_history()?;
        let revision = history_revision(&history);
        let study = self.current_study(&history)?;
        Ok(StudySession::open(revision, study, now, filter)?)
    }

    /// Open a `StudySession` for All cards or a `SavedQuery` (such as a `#tag`
    /// or a saved search note), pinned to the current revision.
    pub fn study_session_for_saved_query(
        &mut self,
        now: i64,
        query: Option<&SavedQuery>,
    ) -> Result<StudySession> {
        let Some(query) = query else {
            return self.study_session(now, StudyFilter::All);
        };
        self.refresh_view()?;
        let history = self.journal.graph_history()?;
        let revision = history_revision(&history);

        let matched =
            search::collect_matching_note_ids(&mut self.view, query, SAVED_QUERY_PAGE_SIZE)?;
        let study = self.current_study(&history)?;
        Ok(StudySession::open(
            revision,
            study,
            now,
            StudyFilter::Items(matched),
        )?)
    }

    /// List all live or unfiled items with competing card text or card-set versions.
    pub fn study_conflicts(&mut self) -> Result<Vec<CardConflict>> {
        self.journal.require_healthy()?;
        let history = self.journal.graph_history()?;
        let study = self.current_study(&history)?;
        Ok(study.conflicted_items())
    }

    /// Grade a card through `graph::study::prepare_grade_edit`, refusing
    /// conflicted, deleted, or answerless cards.
    pub fn study_grade_card(
        &mut self,
        card: CardKey,
        grade: u8,
        observed_at: DateTime<FixedOffset>,
    ) -> Result<()> {
        self.journal.require_healthy()?;
        let history = self.journal.graph_history()?;
        let device = self.device;
        let study = self.current_study(&history)?;
        let edit = prepare_grade_edit(&history, study, device, card, grade, observed_at)?;
        self.append(edit)?;
        Ok(())
    }

    /// Resolve competing card text or card-set versions on `item`, preserving
    /// matching card identities and their prior review history.
    pub fn resolve_card_conflict(
        &mut self,
        item: NodeId,
        resolved_text: &str,
        preferred_cards: Option<&[Card]>,
    ) -> Result<Vec<Card>> {
        self.journal.require_healthy()?;
        let history = self.journal.graph_history()?;
        let study = replay_study(&history)?;
        let fallback;
        let preferred = match preferred_cards {
            Some(cards) => Some(cards),
            None => {
                fallback = study.effective_cards(item);
                (!fallback.is_empty()).then_some(fallback.as_slice())
            }
        };
        let (edit, cards) = prepare_resolve_card_conflict_edit(
            &history,
            &study,
            self.device,
            item,
            resolved_text,
            preferred,
        )?;
        self.append(edit)?;
        Ok(cards)
    }

    /// Resolve a card conflict by picking one competing card-set version
    /// unchanged: save `text` with exactly `cards`, one of the item's saved
    /// card sets, keeping an empty set empty.
    pub fn pick_card_set_version(
        &mut self,
        item: NodeId,
        text: &str,
        cards: &[Card],
    ) -> Result<Vec<Card>> {
        self.journal.require_healthy()?;
        let history = self.journal.graph_history()?;
        let study = replay_study(&history)?;
        if !study
            .saved_card_versions(item)
            .is_some_and(|versions| versions.iter().any(|(_, set)| set.as_slice() == cards))
        {
            return Err(crate::graph::study::StudyError::ConflictVersionsChanged(item).into());
        }
        let (edit, cards) =
            prepare_pick_card_set_edit(&history, &study, self.device, item, text, cards)?;
        self.append(edit)?;
        Ok(cards)
    }

    /// Resolve a card conflict only if `item` still has the exact `expected`
    /// competing versions the writer was shown.
    pub fn resolve_card_conflict_for_versions(
        &mut self,
        item: NodeId,
        resolved_text: &str,
        preferred_cards: Option<&[Card]>,
        expected: &ConflictVersions,
    ) -> Result<Vec<Card>> {
        self.journal.require_healthy()?;
        let history = self.journal.graph_history()?;
        let study = replay_study(&history)?;
        let fallback;
        let preferred = match preferred_cards {
            Some(cards) => Some(cards),
            None => {
                fallback = study.effective_cards(item);
                (!fallback.is_empty()).then_some(fallback.as_slice())
            }
        };
        let (edit, cards) = prepare_resolve_card_conflict_for_versions(
            &history,
            &study,
            self.device,
            item,
            resolved_text,
            preferred,
            expected,
        )?;
        self.append(edit)?;
        Ok(cards)
    }

    /// Pick one competing card-set version unchanged only if `item` still has
    /// the exact `expected` competing versions the writer was shown.
    pub fn pick_card_set_version_for_versions(
        &mut self,
        item: NodeId,
        text: &str,
        cards: &[Card],
        expected: &ConflictVersions,
    ) -> Result<Vec<Card>> {
        self.journal.require_healthy()?;
        let history = self.journal.graph_history()?;
        let study = replay_study(&history)?;
        if !study
            .saved_card_versions(item)
            .is_some_and(|versions| versions.iter().any(|(_, set)| set.as_slice() == cards))
        {
            return Err(crate::graph::study::StudyError::ConflictVersionsChanged(item).into());
        }
        let (edit, cards) = prepare_pick_card_set_for_versions(
            &history,
            &study,
            self.device,
            item,
            text,
            cards,
            expected,
        )?;
        self.append(edit)?;
        Ok(cards)
    }

    /// Create a linked card note from a `CardDraft` at a legacy `Place`.
    pub fn create_card_note(
        &mut self,
        place: Place,
        draft: &CardDraft,
    ) -> Result<(NodeId, Vec<Card>)> {
        self.refresh_view()?;
        self.validate_place(place)?;
        for target in &draft.added_links {
            self.require_visible(*target)?;
        }
        if let Some(source) = draft.source_capture {
            self.require_visible(source)?;
        }
        let history = self.journal.graph_history()?;
        let (edit, node, cards) =
            prepare_create_card_note_edit(&history, self.device, place, draft)?;
        self.append(edit)?;
        Ok((node, cards))
    }

    /// Create a linked card note from a `CardDraft` placed under `parent`,
    /// immediately after `after` when given (working in both legacy and
    /// graph-placement outlines).
    pub fn create_placed_card_note(
        &mut self,
        parent: Option<NodeId>,
        after: Option<PlacementId>,
        draft: &CardDraft,
    ) -> Result<(NodeId, Vec<Card>)> {
        self.refresh_view()?;
        if let Some(anchor) = after
            && !self
                .placement_state(anchor)?
                .is_some_and(|(_, location)| location == parent)
        {
            return Err("The card's position has changed. Choose its position again.".into());
        }
        if !self.graph_active() {
            let legacy_after = match after {
                Some(PlacementId::Legacy(anchor)) => Some(Some(anchor)),
                Some(PlacementId::Created(_)) => None,
                None => Some(None),
            };
            if let Some(legacy_after) = legacy_after {
                return self.create_card_note(
                    Place {
                        parent,
                        after: legacy_after,
                    },
                    draft,
                );
            }
        }
        // Publish the note, its cards and its position in the same command.
        // A failed second write used to leave a note that retry would duplicate.
        if draft.text.trim().is_empty() {
            return Err("Card text cannot be blank".into());
        }
        let mut links = draft.added_links.clone();
        if let Some(source) = draft.source_capture {
            links.insert(source);
        }
        let (node, _) = self.create_placed_note(parent, after, &draft.text, draft.tag, links)?;
        let NodeId::Note(id) = node else {
            unreachable!("a new note has a note identity")
        };
        Ok((node, crate::review::cards_for_text(&draft.text, &[], id)))
    }

    /// Save a source capture note with an explicit empty `NoteCards` envelope
    /// so quoted `::`, `:::`, or `{{...}}` never creates Study cards.
    pub fn save_capture_note(
        &mut self,
        place: Place,
        body: &str,
        tag: Option<NodeId>,
        source_links: BTreeSet<NodeId>,
    ) -> Result<NodeId> {
        self.refresh_view()?;
        self.validate_place(place)?;
        for target in &source_links {
            self.require_visible(*target)?;
        }
        let history = self.journal.graph_history()?;
        let (edit, node) =
            prepare_capture_note_edit(&history, self.device, place, body, tag, source_links)?;
        self.append(edit)?;
        Ok(node)
    }

    /// Update an existing source capture note while keeping its card list
    /// explicitly empty so edited quotes never create Study cards.
    pub fn update_capture_note(
        &mut self,
        node: NodeId,
        body: &str,
        added_links: BTreeSet<NodeId>,
    ) -> Result<bool> {
        self.refresh_view()?;
        let old = read_note(&self.view, node)?.ok_or("This Brain note is hidden or missing")?;
        for target in &added_links {
            self.require_visible(*target)?;
        }
        let history = self.journal.graph_history()?;
        let study = replay_study(&history)?;
        let added_links = self.missing_links(node, added_links)?;
        if old == body && added_links.is_empty() && study.effective_cards(node).is_empty() {
            return Ok(false);
        }
        let edit =
            prepare_edit_capture_note_edit(&history, &study, self.device, node, body, added_links)?;
        self.append(edit)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::OpId;

    fn setup() -> (tempfile::TempDir, PagedBrain) {
        let dir = tempfile::tempdir().unwrap();
        let brain = PagedBrain::open(dir.path(), 1).unwrap();
        (dir, brain)
    }

    #[test]
    fn rc36_cr253_003_add_link_without_changing_capture() {
        let (_dir, mut brain) = setup();
        let node = brain
            .save_capture_note(Place::default(), "quote", None, BTreeSet::new())
            .unwrap();
        let target = brain.create_note(Place::default()).unwrap();
        assert!(
            brain
                .update_capture_note(node, "quote", BTreeSet::from([target]))
                .unwrap()
        );
        assert_eq!(brain.backlink_count(target).unwrap(), 1);
        assert!(
            !brain
                .update_capture_note(node, "quote", BTreeSet::from([target]))
                .unwrap()
        );
    }

    #[test]
    fn saving_a_capture_unchanged_while_its_text_conflicts_changes_nothing() {
        use crate::model::{Change, Edit};
        let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let mut here = PagedBrain::open(dirs[0].path(), 1).unwrap();
        let mut there = PagedBrain::open(dirs[1].path(), 2).unwrap();
        let id = |clock, device| OpId { clock, device };
        let token = id(1, 1);
        let created = here
            .append(Edit {
                id: token,
                dependencies: BTreeSet::new(),
                change: Change::CreateWithText {
                    place: Place::default(),
                    text: "River :: Thames".into(),
                    tag: None,
                },
            })
            .unwrap();
        there.import(&created).unwrap();
        let amend = |device, text: &str| Edit {
            id: id(10, device),
            dependencies: BTreeSet::from([token]),
            change: Change::EditText {
                token,
                text: text.into(),
            },
        };
        here.append(amend(1, "River :: River Thames")).unwrap();
        let update = there.append(amend(2, "River :: The Thames")).unwrap();
        here.import(&update).unwrap();
        let node = NodeId::Note(token);
        let shown = here.note(node).unwrap().unwrap();
        let before = here.study_revision().unwrap();
        // As a capture is saved. Its old cards are still there.
        assert!(
            !here
                .set_linked_note(node, &shown, BTreeSet::new(), false)
                .unwrap()
        );
        assert_eq!(here.study_revision().unwrap(), before);
        assert!(
            here.set_linked_note(node, "Something else", BTreeSet::new(), false)
                .is_err()
        );
        // Works can still be linked, however many at once. Both versions of the text stay.
        let versions = |brain: &mut PagedBrain| {
            let conflicts = brain.study_conflicts().unwrap();
            let texts: Vec<_> = conflicts
                .iter()
                .flat_map(|conflict| conflict.text_alternatives.iter().flatten())
                .map(|version| version.value.clone())
                .collect();
            texts
        };
        let both = versions(&mut here);
        assert_eq!(both.len(), 2);
        let works = [(); 2].map(|()| here.create_note(Place::default()).unwrap());
        assert!(
            here.set_linked_note(node, &shown, BTreeSet::from(works), false)
                .unwrap()
        );
        for work in works {
            assert_eq!(here.backlink_count(work).unwrap(), 1);
        }
        assert_eq!(here.note(node).unwrap().unwrap(), shown);
        assert_eq!(versions(&mut here), both);
    }

    #[test]
    fn rc36_cr253_014_exact_pick_never_derives_a_replacement() {
        let (_dir, mut brain) = setup();
        let node = brain
            .create_note_with_text(Place::default(), "Water :: River")
            .unwrap();
        let before = brain.study_revision().unwrap();
        assert!(
            brain
                .pick_card_set_version(node, "River :: Thames", &[])
                .is_err()
        );
        assert_eq!(brain.study_revision().unwrap(), before);
        let capture = brain
            .save_capture_note(Place::default(), "quote", None, BTreeSet::new())
            .unwrap();
        assert!(
            brain
                .pick_card_set_version(capture, "River :: Thames", &[])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn rc36_cr252_001_card_and_placement_publish_together() {
        let (_dir, mut brain) = setup();
        let node = brain.create_note(Place::default()).unwrap();
        let parent = brain.create_note(Place::default()).unwrap();
        let anchor = brain
            .place_existing(node, Some(parent), None)
            .unwrap()
            .placement
            .unwrap();
        let draft = CardDraft::standalone(
            "River :: Thames",
            None,
            OpId {
                device: 1,
                clock: 1,
            },
        );
        let (new, cards) = brain
            .create_placed_card_note(Some(parent), Some(anchor), &draft)
            .unwrap();
        assert_eq!(cards.len(), 1);
        let history = brain.journal.graph_history().unwrap();
        let NodeId::Note(id) = new else {
            unreachable!()
        };
        assert!(
            history
                .commands
                .values()
                .any(|command| command.legacy.iter().any(|member| member.id == id))
        );
        // The cards it returned are the ones Study has.
        let session = brain.study_session(i64::MAX, StudyFilter::All).unwrap();
        assert_eq!(session.due_count(), 1);
        let due = &session.due_cards()[0];
        assert_eq!((due.key.node, due.key.id), (new, cards[0].id));
    }

    #[test]
    fn rc36_cr253_027_missing_anchor_does_not_create_a_card() {
        let (_dir, mut brain) = setup();
        let node = brain.create_note(Place::default()).unwrap();
        let parent = brain.create_note(Place::default()).unwrap();
        let anchor = brain
            .place_existing(node, Some(parent), None)
            .unwrap()
            .placement
            .unwrap();
        brain.remove_placement(anchor).unwrap();
        let before = brain.study_revision().unwrap();
        let draft = CardDraft::standalone(
            "River :: Thames",
            None,
            OpId {
                device: 1,
                clock: 1,
            },
        );
        assert!(
            brain
                .create_placed_card_note(Some(parent), Some(anchor), &draft)
                .is_err()
        );
        assert_eq!(brain.study_revision().unwrap(), before);
    }

    #[test]
    fn rc36_cr253_013_reuse_review_history_at_one_revision() {
        let (_dir, mut brain) = setup();
        let node = brain
            .create_note_with_text(Place::default(), "Water :: River")
            .unwrap();
        let key = brain.due_cards(4102444800, None).unwrap().next.unwrap().key;
        let at = DateTime::from_timestamp(1700000000, 0)
            .unwrap()
            .fixed_offset();
        brain.grade_card(key, 4, at).unwrap();
        REPLAYED.with(|count| count.set(0));
        let all = brain.study_session(4102444800, StudyFilter::All).unwrap();
        let selected = brain
            .study_session(4102444800, StudyFilter::Items(BTreeSet::from([node])))
            .unwrap();
        assert_eq!(
            all.next_due().unwrap().key,
            selected.next_due().unwrap().key
        );
        brain.grade_card(key, 4, at).unwrap();
        assert_eq!(REPLAYED.with(|count| count.get()), 1);
        brain.set_note(node, "No cards left").unwrap();
        assert!(brain.grade_card(key, 4, at).is_err());
    }
}
