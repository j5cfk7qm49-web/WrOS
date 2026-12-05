#![cfg(test)]
use chrono::{DateTime, FixedOffset};
use grimoire_brain::model::{NodeId, OpId};
use grimoire_brain::review::{CardKey, Review, Schedule, cards_for_text, update_schedule};

fn op(clock: u64, device: u64) -> OpId {
    OpId { clock, device }
}

fn time(value: &str) -> DateTime<FixedOffset> {
    DateTime::parse_from_rfc3339(value).unwrap()
}

#[test]
fn edited_and_reordered_cards_keep_their_ids() {
    let initial = cards_for_text("{{malate}} is made from {{fumarate}}.", &[], op(1, 2));
    let reordered = cards_for_text(
        "From {{fumarate}}, the intermediate is {{malate}}.",
        &initial,
        op(2, 2),
    );
    assert_eq!(initial[0].id, reordered[1].id);
    assert_eq!(initial[1].id, reordered[0].id);
    let edited = cards_for_text(
        "From {{fumarate}}, the corrected spelling is {{L-malate}}.",
        &reordered,
        op(3, 2),
    );
    assert_eq!(initial[0].id, edited[1].id);
    assert_eq!(edited[1].answer, "L-malate");
    assert!(edited[1].prompt.contains("[…]"));
}

#[test]
fn removing_one_of_two_identical_cloze_answers_preserves_the_other_grade_history() {
    let initial = cards_for_text(
        "From {{north}} pass {{north}} then {{south}}.",
        &[],
        op(1, 2),
    );
    let edited = cards_for_text(
        "From north pass {{north}} then {{south}}.",
        &initial,
        op(2, 2),
    );
    assert_eq!(edited.len(), 2);
    assert_eq!(edited[0], initial[1]);
    assert_eq!(edited[1], initial[2]);
}

#[test]
fn two_way_and_outline_answers_keep_their_roles() {
    let cards = cards_for_text("mistletoe ::: gui", &[], op(7, 2));
    assert_eq!(cards.len(), 2);
    let edited = cards_for_text("Mistletoe ::: le gui", &cards, op(8, 2));
    assert_eq!(cards[0].id, edited[0].id);
    assert_eq!(cards[1].id, edited[1].id);
    assert_eq!(edited[1].prompt, "le gui");
    assert_eq!(edited[1].answer, "Mistletoe");
    let outline = cards_for_text("Order of operations ::", &[], op(9, 2));
    assert_eq!(outline[0].prompt, "Order of operations");
    assert!(outline[0].answer.is_empty());
}

#[test]
fn original_grade_and_local_day_survive_a_clock_reversal() {
    let card = CardKey {
        node: NodeId::Note(op(2, 7)),
        id: cards_for_text("首都 :: 京城", &[], op(2, 7))[0].id,
    };
    let first = Review::capture(card, 5, time("2026-11-22T23:58:00-08:00"), None).unwrap();
    let next = Review::capture(
        card,
        0,
        time("2026-11-22T23:40:00-08:00"),
        Some(first.effective_at),
    )
    .unwrap();
    assert_eq!(next.grade, 0);
    assert_eq!(next.effective_at, first.effective_at);
    assert_eq!(next.observed_at.offset().local_minus_utc(), -28800);
    assert_eq!(next.observed_at.date_naive().to_string(), "2026-11-22");
    let forward = update_schedule(Some(update_schedule(None, &first).unwrap()), &next).unwrap();
    assert!(forward.due_at > next.effective_at);
    assert_eq!(forward.reviews, 2);
    assert!(Review::capture(card, 6, first.observed_at, None).is_err());
}

#[test]
fn merged_replay_deduplicates_and_ignores_arrival_order() {
    let node = NodeId::Note(op(1, 4));
    let card = CardKey {
        node,
        id: cards_for_text("question :: answer", &[], op(1, 4))[0].id,
    };
    let first = Review::capture(card, 4, time("2026-11-22T19:45:00+09:00"), None).unwrap();
    let next = Review::capture(card, 2, time("2026-11-22T02:45:00-08:00"), None).unwrap();
    let last = Review::capture(card, 3, time("2026-11-22T23:05:00-08:00"), None).unwrap();
    let a = [(op(7, 2), &next), (op(8, 2), &last), (op(7, 1), &first)];
    let b = [(a[2]), (a[0]), (a[1]), (a[2])];
    let left = Schedule::replay(a).unwrap();
    assert_eq!(left, Schedule::replay(b).unwrap());
    assert_eq!(left.unwrap().reviews, 3);
}

#[cfg(feature = "runtime")]
#[test]
fn card_state_rebuilds_from_note_edits_and_appended_grades() {
    use grimoire_brain::bounded_store::PagedBrain;
    use grimoire_brain::model::{Builtin, Place};
    use grimoire_brain::schema::SavedQuery;

    let tmp = tempfile::tempdir().unwrap();
    let mut store = PagedBrain::open(tmp.path(), 1).unwrap();
    let tag = NodeId::Builtin(Builtin::Concept);
    let node = store
        .create_tagged_note(Place::default(), "{{one}} goes before {{two}}", Some(tag))
        .unwrap();
    let tag_filter = SavedQuery::Tagged(tag);
    let at = time("2026-11-22T23:59:00-08:00");
    let due = store.due_cards(at.timestamp(), Some(&tag_filter)).unwrap();
    assert_eq!(due.count, 2);
    let first = due.next.unwrap();
    assert_eq!(first.answer, "one");
    store.grade_card(first.key, 4, at).unwrap();
    store
        .set_note(node, "After {{two}}, recall {{one}}")
        .unwrap();
    assert_eq!(
        store
            .due_cards(at.timestamp(), None)
            .unwrap()
            .next
            .unwrap()
            .answer,
        "two",
    );
    drop(store);

    std::fs::remove_file(tmp.path().join("live.sqlite")).unwrap();
    let mut reopened = PagedBrain::open(tmp.path(), 1).unwrap();
    let filtered = reopened
        .due_cards(at.timestamp(), Some(&tag_filter))
        .unwrap();
    assert_eq!(filtered.count, 1);
    let second = filtered.next.unwrap();
    assert_eq!(second.answer, "two");
    assert_ne!(second.key, first.key);
    let text_search = SavedQuery::Text("recall".into());
    assert_eq!(
        reopened
            .due_cards(at.timestamp(), Some(&text_search))
            .unwrap()
            .count,
        1,
    );
    let snapshot = reopened.project().unwrap();
    let (event_id, event) = snapshot.review_events().next().unwrap();
    assert_eq!(event_id.device, 1);
    assert_eq!(event.card, first.key);
    assert_eq!(event.grade, 4);
    assert_eq!(event.observed_at.offset().local_minus_utc(), -28800);
}

#[cfg(feature = "runtime")]
#[test]
fn outline_children_supply_the_answer() {
    use grimoire_brain::bounded_store::PagedBrain;
    use grimoire_brain::model::Place;

    let tmp = tempfile::tempdir().unwrap();
    let mut store = PagedBrain::open(tmp.path(), 2).unwrap();
    let node = store
        .create_note_with_text(Place::default(), "Steps ::")
        .unwrap();
    assert_eq!(store.due_cards(0, None).unwrap().count, 0);
    let placement = Place {
        parent: Some(node),
        after: None,
    };
    store
        .create_note_with_text(placement, "Find the item")
        .unwrap();
    store
        .create_note_with_text(placement, "Use the item")
        .unwrap();
    let next = store.due_cards(0, None).unwrap().next.unwrap();
    assert_eq!(next.answer, "• Find the item\n• Use the item");
}

#[cfg(feature = "runtime")]
#[test]
fn an_rc25_cache_gets_cards_without_replaying_the_outline() {
    use grimoire_brain::bounded_store::PagedBrain;
    use grimoire_brain::model::Place;
    use rusqlite::Connection;

    let tmp = tempfile::tempdir().unwrap();
    let id = {
        let mut store = PagedBrain::open(tmp.path(), 8).unwrap();
        let node = store
            .create_note_with_text(Place::default(), "Older note :: Answer")
            .unwrap();
        assert_eq!(store.due_cards(0, None).unwrap().count, 1);
        node
    };
    let cache = Connection::open(tmp.path().join("live.sqlite")).unwrap();
    let mut stamp: Vec<u8> = cache
        .query_row("SELECT stamp FROM view_state", [], |row| row.get(0))
        .unwrap();
    assert!(stamp.starts_with(b"paged-outline-v7\0"));
    stamp[b"paged-outline-v".len()] = b'4';
    cache
        .execute("UPDATE view_state SET stamp=?1", [&stamp])
        .unwrap();
    cache.execute("DELETE FROM review_cards", []).unwrap();
    drop(cache);
    let mut store = PagedBrain::open(tmp.path(), 8).unwrap();
    let card = store.due_cards(0, None).unwrap().next.unwrap();
    assert_eq!(card.key.node, id);
    assert_eq!(card.answer, "Answer");
}

#[test]
fn fsrs7_replay_is_deterministic_and_schedule_json_is_compatible_with_rc35() {
    #[derive(serde::Serialize, serde::Deserialize)]
    struct Rc35Schedule {
        due_at: i64,
        reviews: u32,
        last: Review,
        stability: f32,
        difficulty: f32,
    }

    let card = CardKey {
        node: NodeId::Note(op(3, 1)),
        id: cards_for_text("capital :: Tokyo", &[], op(3, 1))[0].id,
    };
    let r1 = Review::capture(card, 4, time("2026-11-01T09:00:00-08:00"), None).unwrap();
    let s1 = update_schedule(None, &r1).unwrap();
    let r2 = Review::capture(
        card,
        4,
        DateTime::from_timestamp(s1.due_at, 0)
            .unwrap()
            .fixed_offset(),
        Some(r1.effective_at),
    )
    .unwrap();
    let s2 = update_schedule(Some(s1), &r2).unwrap();
    let r3 = Review::capture(
        card,
        4,
        DateTime::from_timestamp(s2.due_at, 0)
            .unwrap()
            .fixed_offset(),
        Some(r2.effective_at),
    )
    .unwrap();
    let s3 = update_schedule(Some(s2), &r3).unwrap();
    let r4 = Review::capture(
        card,
        4,
        DateTime::from_timestamp(s3.due_at, 0)
            .unwrap()
            .fixed_offset(),
        Some(r3.effective_at),
    )
    .unwrap();
    let s4 = update_schedule(Some(s3), &r4).unwrap();

    // Replay determinism: replaying the same review log twice produces identical schedules,
    // and matches step-by-step incremental scheduling.
    let log = [
        (op(10, 1), &r1),
        (op(11, 1), &r2),
        (op(12, 1), &r3),
        (op(13, 1), &r4),
    ];
    let first_replay = Schedule::replay(log).unwrap().unwrap();
    let second_replay = Schedule::replay(log).unwrap().unwrap();
    assert_eq!(first_replay, second_replay);
    assert_eq!(first_replay, s4);
    assert_eq!(first_replay.reviews, 4);

    // rc36 -> rc35: the old rc35 Schedule struct reads JSON written by rc36 without error.
    let rc36_json = serde_json::to_string(&first_replay).unwrap();
    assert!(rc36_json.contains("stability_fast"));
    let read_by_rc35: Rc35Schedule = serde_json::from_str(&rc36_json).unwrap();
    assert_eq!(read_by_rc35.due_at, first_replay.due_at);
    assert_eq!(read_by_rc35.reviews, first_replay.reviews);
    assert_eq!(read_by_rc35.last, r4);

    // rc35 -> rc36: rc36 reads JSON written by the old rc35 shape (without stability_fast).
    let rc35_json = serde_json::to_string(&read_by_rc35).unwrap();
    assert!(!rc35_json.contains("stability_fast"));
    let read_by_rc36: Schedule = serde_json::from_str(&rc35_json).unwrap();
    assert_eq!(read_by_rc36.due_at, read_by_rc35.due_at);
    assert_eq!(read_by_rc36.reviews, read_by_rc35.reviews);
}

#[cfg(feature = "runtime")]
#[test]
fn an_rc35_v6_cache_rebuilds_schedules_with_fsrs7_on_open() {
    use grimoire_brain::bounded_store::PagedBrain;
    use grimoire_brain::model::Place;
    use rusqlite::Connection;

    let tmp = tempfile::tempdir().unwrap();
    let at = time("2026-11-01T09:00:00-08:00");
    let card_key = {
        let mut store = PagedBrain::open(tmp.path(), 5).unwrap();
        store
            .create_note_with_text(Place::default(), "Mercury :: Hg")
            .unwrap();
        let due = store.due_cards(at.timestamp(), None).unwrap();
        let key = due.next.unwrap().key;
        store.grade_card(key, 4, at).unwrap();
        key
    };

    // Simulate an rc35 cache: stamp starts with paged-outline-v6 and the cached
    // schedule JSON omits stability_fast and has an old due timestamp.
    let cache = Connection::open(tmp.path().join("live.sqlite")).unwrap();
    let mut stamp: Vec<u8> = cache
        .query_row("SELECT stamp FROM view_state", [], |row| row.get(0))
        .unwrap();
    assert!(stamp.starts_with(b"paged-outline-v7\0"));
    stamp[b"paged-outline-v".len()] = b'6';
    cache
        .execute("UPDATE view_state SET stamp=?1", [&stamp])
        .unwrap();
    let old_due = at.timestamp() + 86_400;
    let state_json: String = cache
        .query_row("SELECT state FROM review_schedules", [], |row| row.get(0))
        .unwrap();
    let mut obj: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(&state_json).unwrap();
    obj.remove("stability_fast");
    obj.insert("due_at".into(), serde_json::Value::from(old_due));
    cache
        .execute(
            "UPDATE review_schedules SET due=?1, state=?2",
            rusqlite::params![old_due, serde_json::to_string(&obj).unwrap()],
        )
        .unwrap();
    drop(cache);

    // Reopening on rc36 detects v6 != v7 and rebuilds schedules from the review log with FSRS-7.
    let mut reopened = PagedBrain::open(tmp.path(), 5).unwrap();
    // FSRS-7 first Good interval is ~5 days, so at +1 day the card is NOT due yet.
    assert_eq!(reopened.due_cards(old_due, None).unwrap().count, 0);
    // At +6 days, the card is due again.
    let due_later = reopened
        .due_cards(at.timestamp() + 6 * 86_400, None)
        .unwrap();
    assert_eq!(due_later.count, 1);
    assert_eq!(due_later.next.unwrap().key, card_key);
}
