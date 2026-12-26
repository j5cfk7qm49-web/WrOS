//! CR255-003: a staging batch goes in whole or not at all.

use chrono::{FixedOffset, TimeZone};

use super::*;
use crate::graph::LibraryId;
use crate::graph::items::Item;
use crate::graph::projection::GRAPH_PROJECTION_SCHEMA;
use crate::review::CardId;

fn rev() -> Revision {
    Revision {
        library: LibraryId(3),
        frontier: BTreeSet::new(),
        schema: GRAPH_PROJECTION_SCHEMA,
    }
}

fn note(clock: u64) -> NodeId {
    NodeId::Note(OpId { clock, device: 3 })
}

fn item(clock: u64, body: &str) -> FactChange {
    FactChange::Item(
        note(clock),
        Some(ItemRead {
            status: ItemStatus::Unfiled,
            item: Some(Item {
                id: note(clock),
                lifecycle: Lifecycle::Live,
                body: body.into(),
                tokens: Vec::new(),
            }),
        }),
    )
}

fn review(clock: u64, grade: u8) -> FactChange {
    let observed = FixedOffset::east_opt(0)
        .unwrap()
        .timestamp_opt(1_700_000_000, 0)
        .unwrap();
    FactChange::Review(
        OpId { clock, device: 3 },
        Box::new(Review {
            card: CardKey {
                node: note(1),
                id: CardId {
                    created: OpId {
                        clock: 1,
                        device: 3,
                    },
                    slot: 0,
                },
            },
            grade,
            rating_map: 1,
            observed_at: observed,
            effective_at: 1_700_000_000,
        }),
    )
}

fn delta(changes: Vec<FactChange>) -> Delta {
    Delta {
        from: rev(),
        to: rev(),
        changes,
    }
}

fn assert_missing(projection: &ReferenceProjection, clock: u64) {
    assert_eq!(
        projection
            .open_read()
            .unwrap()
            .item(note(clock))
            .unwrap()
            .status,
        ItemStatus::Missing,
        "note {clock} came from a refused batch"
    );
}

#[test]
fn a_batch_refused_by_validation_leaves_nothing_behind() {
    let mut projection = ReferenceProjection::new(rev());
    let refused = delta(vec![
        item(1, "Invented first line"),
        // An item stored as Missing is refused.
        FactChange::Item(
            note(2),
            Some(ItemRead {
                status: ItemStatus::Missing,
                item: None,
            }),
        ),
    ]);
    assert!(projection.apply_staging_delta(&refused).is_err());
    projection
        .apply_staging_delta(&delta(vec![item(4, "Invented corrected line")]))
        .unwrap();
    assert_missing(&projection, 1);
}

#[test]
fn a_batch_refused_partway_through_applying_leaves_nothing_behind() {
    let mut projection = ReferenceProjection::new(rev());
    projection
        .apply_staging_delta(&delta(vec![item(1, "Invented card"), review(10, 3)]))
        .unwrap();
    // The second change reuses review 10 with another grade: refused only
    // after the item before it was already applied.
    let refused = delta(vec![item(2, "Invented second line"), review(10, 4)]);
    assert!(projection.apply_staging_delta(&refused).is_err());
    projection
        .apply_staging_delta(&delta(vec![item(4, "Invented corrected line")]))
        .unwrap();
    assert_missing(&projection, 2);
}

#[test]
fn a_review_id_that_another_card_has_leaves_nothing_behind() {
    let mut projection = ReferenceProjection::new(rev());
    projection
        .apply_staging_delta(&delta(vec![item(1, "Invented card"), review(10, 3)]))
        .unwrap();
    // The same review ID, for a card the batch hasn't named before.
    let FactChange::Review(id, mut other) = review(10, 3) else {
        unreachable!()
    };
    other.card.node = note(5);
    let refused = delta(vec![
        item(2, "Invented second line"),
        FactChange::Review(id, other),
    ]);
    assert!(projection.apply_staging_delta(&refused).is_err());
    assert_missing(&projection, 2);
}
