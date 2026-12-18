//! Pinned-revision Study sessions, query filter validation, and ReadRevision
//! adaptation.

use std::collections::{BTreeMap, BTreeSet};

use crate::graph::items::Parent;
use crate::graph::projection::{ProjectionError, ReadRevision, Revision};
use crate::graph::query::{Cell, ColumnKind};
use crate::model::NodeId;
use crate::review::CardKey;

use super::replay::{StudyState, competing_text_alternatives};
use super::{
    CardConflict, DueCard, MAX_CHILD_ANSWER_ITEMS, QueryFilterResult, StudyError, dedup_item_set,
    format_child_answer, is_visible_for_study,
};

const CHILD_PAGE_SIZE: usize = 64;

/// Scope filter for a Study session at a pinned revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StudyFilter {
    /// Include all due cards across visible items.
    All,
    /// Restrict to an explicit set of distinct item IDs.
    Items(BTreeSet<NodeId>),
    /// Restrict to the item IDs produced by one completed query evaluation.
    /// When `item_column` is `None`, the first `ColumnKind::Item` column is used.
    Query {
        result: QueryFilterResult,
        item_column: Option<usize>,
    },
}

/// Validate a query evaluation result and extract its deduplicated set of
/// item IDs for a pinned revision.
///
/// Rejects cancelled, incomplete, truncated, or stale-revision results, and
/// requires an item ID result column.
pub fn extract_filter_items(
    result: &QueryFilterResult,
    item_column: Option<usize>,
    expected_revision: &Revision,
) -> Result<BTreeSet<NodeId>, StudyError> {
    if result.cancelled {
        return Err(StudyError::QueryCancelled);
    }
    if !result.complete || result.truncated {
        return Err(StudyError::QueryIncomplete);
    }
    if &result.revision != expected_revision {
        return Err(StudyError::StaleRevision);
    }
    let col_index = match item_column {
        Some(idx) => match result.columns.get(idx) {
            Some(ColumnKind::Item) => idx,
            Some(_) => return Err(StudyError::InvalidItemColumn(idx)),
            None => return Err(StudyError::MissingItemColumn),
        },
        None => result
            .columns
            .iter()
            .position(|kind| *kind == ColumnKind::Item)
            .ok_or(StudyError::MissingItemColumn)?,
    };

    let mut items = BTreeSet::new();
    for row in &result.rows {
        match row.get(col_index) {
            Some(Cell::Item(node)) => {
                items.insert(*node);
            }
            _ => return Err(StudyError::InvalidItemColumn(col_index)),
        }
    }
    Ok(items)
}

/// Resolve a child-supplied card answer through any [`ReadRevision`]
/// implementation (`ReferenceRead`, `SqliteRead`, or a future index), reading
/// the live child outline order and taking only the first placement per
/// distinct child item.
pub fn resolve_child_answer_from_read<R: ReadRevision>(
    read: &R,
    item: NodeId,
) -> Result<String, ProjectionError> {
    const MAX_CHILD_PAGE_SIZE: usize = 8192;
    let mut seen_children = BTreeSet::new();
    let mut bodies = Vec::new();
    let mut cursor = None;
    let mut page_size = CHILD_PAGE_SIZE;

    loop {
        let page = read.children(Parent::Item(item), cursor.as_ref(), page_size)?;
        for placement in page.rows {
            if !seen_children.insert(placement.child) {
                continue;
            }
            let child_read = read.item(placement.child)?;
            if !is_visible_for_study(child_read.status) {
                continue;
            }
            let Some(child_item) = child_read.item else {
                continue;
            };
            if child_item.body.trim().is_empty() {
                continue;
            }
            bodies.push(child_item.body);
            if bodies.len() == MAX_CHILD_ANSWER_ITEMS {
                return Ok(format_child_answer(bodies));
            }
        }
        match page.next {
            Some(next_cursor) => {
                cursor = Some(next_cursor);
                // Grow page size geometrically when skipping many blank/duplicate
                // siblings so the reference backend avoids O(N^2 / 64) rescans.
                page_size = page_size.saturating_mul(2).min(MAX_CHILD_PAGE_SIZE);
            }
            None => break,
        }
    }

    Ok(format_child_answer(bodies))
}

/// A Study session formed once per pinned revision, with deduplicated due cards
/// and any conflicted items surfaced for conflict review before grading.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StudySession {
    revision: Revision,
    filter_items: Option<BTreeSet<NodeId>>,
    due: Vec<DueCard>,
    conflicted: Vec<CardConflict>,
}

impl StudySession {
    /// Form a Study session directly from the authoritative [`StudyState`] at
    /// `revision`.
    pub fn open(
        revision: Revision,
        study: &StudyState,
        now: i64,
        filter: StudyFilter,
    ) -> Result<Self, StudyError> {
        let filter_items = resolve_filter(filter, &revision)?;
        let summary = study.due_cards(now, filter_items.as_ref());
        let conflicted = study
            .conflicted_items()
            .into_iter()
            .filter(|conflict| {
                filter_items
                    .as_ref()
                    .is_none_or(|allowed| allowed.contains(&conflict.item))
            })
            .collect();
        Ok(Self {
            revision,
            filter_items,
            due: summary.cards,
            conflicted,
        })
    }

    /// Form a Study session from a pinned [`ReadRevision`] (such as
    /// `ReferenceRead` or `SqliteRead`) paired with [`StudyState`] for
    /// persisted card definitions, conflict metadata, and schedule details.
    pub fn open_from_read<R: ReadRevision>(
        read: &R,
        study: &StudyState,
        now: i64,
        filter: StudyFilter,
    ) -> Result<Self, StudyError> {
        let revision = read.stamp().revision.clone();
        if study.tips() != &revision.frontier {
            return Err(StudyError::StudyStateStale);
        }
        let filter_items = resolve_filter(filter, &revision)?;
        let due_keys = read.due_cards(now, filter_items.as_ref())?;

        let mut due = Vec::new();
        let mut seen_keys = BTreeSet::new();
        let mut seen_conflict_items = BTreeSet::new();
        let mut conflicted = Vec::new();
        let mut cached_cards: BTreeMap<NodeId, BTreeMap<CardKey, crate::graph::study::StudyCard>> =
            BTreeMap::new();
        let mut cached_child_answers: BTreeMap<NodeId, String> = BTreeMap::new();

        for key in due_keys {
            if !seen_keys.insert(key) {
                continue;
            }
            let item_read = read.item(key.node)?;
            if !is_visible_for_study(item_read.status) {
                continue;
            }
            let read_has_text_conflict = item_read
                .item
                .as_ref()
                .is_some_and(|item| !competing_text_alternatives(item).is_empty());
            if let Some(conflict) = study.card_conflict(key.node) {
                if seen_conflict_items.insert(key.node) {
                    conflicted.push(conflict);
                }
                continue;
            }
            if read_has_text_conflict {
                if seen_conflict_items.insert(key.node) {
                    let text_alternatives = item_read
                        .item
                        .as_ref()
                        .map(competing_text_alternatives)
                        .unwrap_or_default();
                    let body = item_read
                        .item
                        .as_ref()
                        .map(|item| item.body.clone())
                        .unwrap_or_default();
                    let multi_token = item_read
                        .item
                        .as_ref()
                        .is_some_and(|item| item.tokens.iter().filter(|t| t.present).count() > 1);
                    conflicted.push(CardConflict {
                        item: key.node,
                        text_alternatives,
                        card_set_alternatives: Vec::new(),
                        card_set_texts: BTreeMap::new(),
                        body,
                        attached_events: study.item_review_events(key.node),
                        multi_token,
                    });
                }
                continue;
            }

            // Build each item's card views and child answer at most once per session.
            let item_cards = cached_cards.entry(key.node).or_insert_with(|| {
                study
                    .cards_for_item(key.node)
                    .into_iter()
                    .map(|c| (c.key, c))
                    .collect()
            });
            let Some(study_card) = item_cards.get(&key).cloned() else {
                continue;
            };
            let answer = if study_card.from_children {
                if let Some(cached) = cached_child_answers.get(&key.node) {
                    cached.clone()
                } else {
                    let resolved = resolve_child_answer_from_read(read, key.node)?;
                    cached_child_answers.insert(key.node, resolved.clone());
                    resolved
                }
            } else {
                study_card.answer
            };
            if study_card.from_children && answer.is_empty() {
                continue;
            }
            due.push(DueCard {
                key,
                prompt: study_card.prompt,
                answer,
                from_children: study_card.from_children,
                due_at: study_card.schedule.map(|s| s.due_at),
                reviews: study_card.review_count,
            });
        }

        // Also surface any conflicted items within the filter that might not
        // appear in `due_keys`.
        for conflict in study.conflicted_items() {
            if filter_items
                .as_ref()
                .is_some_and(|allowed| !allowed.contains(&conflict.item))
            {
                continue;
            }
            if seen_conflict_items.insert(conflict.item) {
                conflicted.push(conflict);
            }
        }

        Ok(Self {
            revision,
            filter_items,
            due,
            conflicted,
        })
    }

    pub fn revision(&self) -> &Revision {
        &self.revision
    }

    pub fn filter_items(&self) -> Option<&BTreeSet<NodeId>> {
        self.filter_items.as_ref()
    }

    pub fn due_count(&self) -> usize {
        self.due.len()
    }

    pub fn due_cards(&self) -> &[DueCard] {
        &self.due
    }

    pub fn next_due(&self) -> Option<&DueCard> {
        self.due.first()
    }

    pub fn conflicted(&self) -> &[CardConflict] {
        &self.conflicted
    }

    pub fn contains_due(&self, key: CardKey) -> bool {
        self.due.iter().any(|card| card.key == key)
    }
}

fn resolve_filter(
    filter: StudyFilter,
    expected_revision: &Revision,
) -> Result<Option<BTreeSet<NodeId>>, StudyError> {
    match filter {
        StudyFilter::All => Ok(None),
        StudyFilter::Items(items) => Ok(Some(dedup_item_set(items))),
        StudyFilter::Query {
            result,
            item_column,
        } => Ok(Some(extract_filter_items(
            &result,
            item_column,
            expected_revision,
        )?)),
    }
}

#[cfg(test)]
mod rc36_r158b_tests {
    use super::*;
    use crate::graph::LibraryId;
    use crate::graph::projection::{IndexStatus, Page, ReadStamp, Revision};

    struct EmptyRead {
        stamp: ReadStamp,
    }

    impl ReadRevision for EmptyRead {
        fn stamp(&self) -> &ReadStamp {
            &self.stamp
        }

        fn item(&self, _id: NodeId) -> Result<crate::graph::projection::ItemRead, ProjectionError> {
            unreachable!("EmptyRead is only asked for its stamp")
        }

        fn children(
            &self,
            _parent: Parent,
            _cursor: Option<&crate::graph::projection::Cursor>,
            _count: usize,
        ) -> Result<Page<crate::graph::items::Placement>, ProjectionError> {
            unreachable!("EmptyRead is only asked for its stamp")
        }

        fn connections(
            &self,
            _item: NodeId,
            _direction: crate::graph::edges::Direction,
            _cursor: Option<&crate::graph::projection::Cursor>,
            _count: usize,
        ) -> Result<Page<crate::graph::edges::EdgeRecord>, ProjectionError> {
            unreachable!("EmptyRead is only asked for its stamp")
        }

        fn due_cards(
            &self,
            _now: i64,
            _filter: Option<&BTreeSet<NodeId>>,
        ) -> Result<Vec<CardKey>, ProjectionError> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn rc36_cr250_058() {
        let history = crate::graph::publication::History::new(BTreeMap::new(), BTreeMap::new())
            .expect("empty history");
        let study = StudyState::replay(&history).expect("replay empty history");
        let mut stale_frontier = BTreeSet::new();
        stale_frontier.insert(crate::graph::OperationId::Legacy(crate::graph::OpId {
            clock: 99,
            device: 1,
        }));
        let read = EmptyRead {
            stamp: ReadStamp {
                revision: Revision {
                    library: LibraryId(1),
                    frontier: stale_frontier,
                    schema: 1,
                },
                status: IndexStatus::Current,
            },
        };
        let err = StudySession::open_from_read(&read, &study, 0, StudyFilter::All)
            .expect_err("mismatched StudyState tips and read frontier must be rejected");
        assert!(matches!(err, StudyError::StudyStateStale));
    }
}
