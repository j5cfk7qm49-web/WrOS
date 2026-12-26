//! The shared projection suite. Session 6 runs this against the reference
//! and SQLite implementations. Session 7 adds restart and rebuild fixtures.

use std::collections::BTreeSet;

use chrono::{DateTime, FixedOffset, NaiveDate};

use crate::graph::edges::{Direction, Edge, EdgeAlternatives, EdgeId, EdgeKind, EdgeRecord};
use crate::graph::fields::{
    Cardinality, Choice, ChoiceId, Diagnostic, DiagnosticKind, EntryId, FieldBinding,
    FieldDefinition, FieldEntry, FiniteNumber, Restrictions, StoredValue, Validation, Value,
    ValueKind,
};
use crate::graph::items::{Item, ItemStatus, OrderKey, Parent, Placement, PlacementId, Position};
use crate::graph::projection::{
    Cursor, Delta, FactChange, IndexStatus, ItemRead, Projection, ProjectionError, ReadRevision,
    ReadScope, Revision,
};
use crate::graph::query::{CancelHandle, Limits, SavedDefinition};
use crate::graph::taxonomy::{
    Assignment, Relation, RelationId, TagDefinition, TypeDefinition, TypeId,
};
use crate::graph::{Creation, GraphOpId, LibraryId, Lifecycle, OperationId, Version};
use crate::library::{Bibliography, Edition, EditionKey};
use crate::model::{Builtin, FieldId, NodeId, OpId};
use crate::review::{CardKey, Review, cards_for_text};
use crate::schema::SavedQuery;

pub fn empty_revision() -> Revision {
    Revision {
        library: LibraryId(1),
        frontier: Default::default(),
        schema: 1,
    }
}

/// Seed an empty projection opened at `empty_revision()`, and exercise
/// independent facts, order ties, pinning, failures and cancellation.
pub fn assert_conformance(index: &mut impl Projection) -> Result<(), ProjectionError> {
    let first = node(1);
    let second = node(2);
    let deleted = node(3);
    let pending = node(4);
    let missing = node(5);
    let revision = Revision {
        frontier: [OperationId::Legacy(OpId {
            clock: 4,
            device: 2,
        })]
        .into(),
        ..empty_revision()
    };
    let edge = EdgeRecord {
        edge: Edge {
            id: EdgeId::Legacy {
                from: first,
                to: second,
            },
            from: first,
            to: second,
            kind: EdgeKind::Plain,
            details: None,
            lifecycle: Lifecycle::Live,
        },
        alternatives: EdgeAlternatives::default(),
    };

    index.apply_delta(&Delta {
        from: empty_revision(),
        to: revision.clone(),
        changes: vec![
            item(second, ItemStatus::Live),
            item(first, ItemStatus::Live),
            item(deleted, ItemStatus::Deleted),
            FactChange::Item(
                pending,
                Some(ItemRead {
                    status: ItemStatus::Pending,
                    item: None,
                }),
            ),
            placement(second),
            placement(first),
            FactChange::Edge(edge.edge.id, Some(edge.clone())),
        ],
    })?;

    let read = index.open_read()?;
    assert_eq!(read.stamp().revision, revision);
    assert_eq!(read.stamp().status, IndexStatus::Current);
    assert_eq!(read.item(deleted)?.status, ItemStatus::Deleted);
    assert_eq!(read.item(pending)?.status, ItemStatus::Pending);
    assert_eq!(read.item(missing)?.status, ItemStatus::Missing);
    let page = read.children(Parent::Root, None, 1)?;
    assert_eq!(
        page.rows.iter().map(|row| row.child).collect::<Vec<_>>(),
        [first]
    );
    let cursor = page.next.ok_or(ProjectionError::WrongCursor)?;
    let page = read.children(Parent::Root, Some(&cursor), 1)?;
    assert_eq!(
        page.rows.iter().map(|row| row.child).collect::<Vec<_>>(),
        [second]
    );
    assert!(page.next.is_none());
    assert_eq!(
        read.children(Parent::Item(first), Some(&cursor), 1).err(),
        Some(ProjectionError::WrongCursor)
    );
    assert_eq!(
        read.connections(second, Direction::Incoming, None, 10)?
            .rows,
        [edge]
    );
    assert!(
        read.connections(second, Direction::Outgoing, None, 10)?
            .rows
            .is_empty()
    );

    let cancel = CancelHandle::default();
    cancel.clone().cancel();
    let query = SavedDefinition::from(SavedQuery::Text("fixture".into()));
    assert_eq!(
        read.run_query(&query, None, Limits::default(), &cancel)
            .err(),
        Some(ProjectionError::Cancelled)
    );
    let next = Revision {
        frontier: [OperationId::Legacy(OpId {
            clock: 5,
            device: 2,
        })]
        .into(),
        ..revision.clone()
    };
    let mut invalid = placement(first);
    if let FactChange::Placement(id, _) = &mut invalid {
        *id = PlacementId::Legacy(missing);
    }
    assert_eq!(
        index.apply_delta(&Delta {
            from: revision.clone(),
            to: next.clone(),
            changes: vec![
                FactChange::Placement(PlacementId::Legacy(first), None),
                invalid
            ],
        }),
        Err(ProjectionError::InvalidDelta)
    );
    let after_failure = index.open_read()?;
    assert_eq!(after_failure.stamp().revision, revision);
    assert_eq!(
        after_failure.children(Parent::Root, None, 10)?.rows.len(),
        2
    );

    index.apply_delta(&Delta {
        from: revision,
        to: next.clone(),
        changes: vec![
            item(first, ItemStatus::Unfiled),
            FactChange::Placement(PlacementId::Legacy(first), None),
        ],
    })?;
    let latest = index.open_read()?;
    assert_eq!(latest.stamp().revision, next);
    assert_eq!(latest.item(first)?.status, ItemStatus::Unfiled);
    assert_eq!(
        latest.children(Parent::Root, Some(&cursor), 1).err(),
        Some(ProjectionError::StaleRevision)
    );
    assert_eq!(read.children(Parent::Root, None, 10)?.rows.len(), 2);
    Ok(())
}

/// Independent schema, inheritance, typed values, editions, and due-card
/// fixture. Expects an empty projection opened at `empty_revision()`.
pub fn assert_schema_and_values_conformance(
    index: &mut impl Projection,
) -> Result<(), ProjectionError> {
    let interview = node(10);
    let unfiled_card_note = node(11);
    let deleted_card_note = node(12);
    let base_type = TypeId::Item(node(100));
    let left_type = TypeId::Item(node(101));
    let right_type = TypeId::LegacyCompanion(node(102));
    let child_type = TypeId::Item(node(103));
    let tag_only = node(104);

    let field_date_a = FieldId::Custom(OpId {
        clock: 1,
        device: 2,
    });
    let field_date_b = FieldId::Graph(creation(2, 0));
    let field_score = FieldId::Builtin {
        tag: Builtin::Book,
        slot: 0,
    };

    let choice_id = ChoiceId::Created(creation(3, 0));
    let def_a = FieldDefinition {
        id: field_date_a,
        name: "Date".into(),
        kind: ValueKind::Date,
        restrictions: Restrictions::default(),
        choices: Vec::new(),
        lifecycle: Lifecycle::Live,
    };
    let def_b = FieldDefinition {
        id: field_date_b,
        name: "Date".into(),
        kind: ValueKind::Choice,
        restrictions: Restrictions {
            permitted: Some([Value::Choice(choice_id.clone())].into()),
            target_types: None,
        },
        choices: vec![Choice {
            id: choice_id.clone(),
            label: "Spring".into(),
            lifecycle: Lifecycle::Live,
        }],
        lifecycle: Lifecycle::Removed,
    };
    let def_score = FieldDefinition {
        id: field_score,
        name: "Score".into(),
        kind: ValueKind::Number,
        restrictions: Restrictions::default(),
        choices: Vec::new(),
        lifecycle: Lifecycle::Live,
    };

    // Only the removed type has this field, and no item has a value for it.
    let field_removed_only = FieldId::Graph(creation(4, 0));
    let def_removed_only = FieldDefinition {
        id: field_removed_only,
        name: "Season".into(),
        kind: ValueKind::Text,
        restrictions: Restrictions::default(),
        choices: Vec::new(),
        lifecycle: Lifecycle::Live,
    };

    let bind_base = FieldBinding {
        owner: base_type,
        field: field_date_a,
        cardinality: Cardinality::One,
        essential: true,
        shown: true,
        restrictions: Restrictions::default(),
    };
    let bind_left = FieldBinding {
        owner: left_type,
        field: field_date_a,
        cardinality: Cardinality::One,
        essential: false,
        shown: false,
        restrictions: Restrictions::default(),
    };
    let bind_right = FieldBinding {
        owner: right_type,
        field: field_date_b,
        cardinality: Cardinality::Many,
        essential: false,
        shown: true,
        restrictions: Restrictions::default(),
    };

    let bind_removed_only = FieldBinding {
        owner: right_type,
        field: field_removed_only,
        cardinality: Cardinality::One,
        essential: false,
        shown: true,
        restrictions: Restrictions::default(),
    };

    let date_val = Value::Date(
        NaiveDate::from_ymd_opt(2026, 5, 14)
            .ok_or_else(|| ProjectionError::Index("invalid fixture date".into()))?,
    );
    let num_val = Value::Number(
        FiniteNumber::try_from(4.5).map_err(|err| ProjectionError::Index(err.into()))?,
    );
    let entry_a = FieldEntry {
        id: EntryId::Legacy {
            item: interview,
            field: field_date_a,
        },
        item: interview,
        field: field_date_a,
        versions: vec![Version {
            origin: graph_op(10),
            value: Some(StoredValue {
                typed: Some(date_val.clone()),
                original: Some("2026-05-14".into()),
            }),
        }],
    };
    let entry_b = FieldEntry {
        id: EntryId::Created(creation(11, 0)),
        item: interview,
        field: field_date_b,
        versions: vec![Version {
            origin: graph_op(11),
            value: Some(StoredValue {
                typed: None,
                original: Some("not-a-choice".into()),
            }),
        }],
    };
    let entry_score = FieldEntry {
        id: EntryId::Created(creation(12, 0)),
        item: interview,
        field: field_score,
        versions: vec![Version {
            origin: graph_op(12),
            value: Some(StoredValue {
                typed: Some(num_val.clone()),
                original: Some("4.5".into()),
            }),
        }],
    };

    let val_a = Validation {
        agreed: vec![date_val],
        diagnostics: Vec::new(),
    };
    let val_b = Validation {
        agreed: Vec::new(),
        diagnostics: vec![Diagnostic {
            item: interview,
            field: field_date_b,
            entry: Some(entry_b.id),
            kind: DiagnosticKind::Unparseable,
        }],
    };
    let val_score = Validation {
        agreed: vec![num_val],
        diagnostics: Vec::new(),
    };

    let edition_key = EditionKey {
        work: interview,
        edition: OpId {
            clock: 20,
            device: 2,
        },
    };
    let mut bib = Bibliography::new();
    bib.insert("title".into(), serde_json::json!("Estuary Notes"));
    bib.insert("type".into(), serde_json::json!("book"));
    let edition = Edition::new(bib, 1_700_000_000);

    let card_live = cards_for_text(
        "Estuary :: Tidal marsh",
        &[],
        OpId {
            clock: 30,
            device: 2,
        },
    )
    .pop()
    .ok_or_else(|| ProjectionError::Index("expected fixture card".into()))?;
    let card_live_key = CardKey {
        node: interview,
        id: card_live.id,
    };
    let card_unfiled = cards_for_text(
        "Unfiled :: Still due",
        &[],
        OpId {
            clock: 31,
            device: 2,
        },
    )
    .pop()
    .ok_or_else(|| ProjectionError::Index("expected fixture card".into()))?;
    let card_unfiled_key = CardKey {
        node: unfiled_card_note,
        id: card_unfiled.id,
    };
    let card_deleted = cards_for_text(
        "Deleted :: Hidden",
        &[],
        OpId {
            clock: 32,
            device: 2,
        },
    )
    .pop()
    .ok_or_else(|| ProjectionError::Index("expected fixture card".into()))?;
    let card_deleted_key = CardKey {
        node: deleted_card_note,
        id: card_deleted.id,
    };

    let rev1 = revision(10);
    index.apply_delta(&Delta {
        from: empty_revision(),
        to: rev1.clone(),
        changes: vec![
            item(interview, ItemStatus::Live),
            item(unfiled_card_note, ItemStatus::Unfiled),
            item(deleted_card_note, ItemStatus::Deleted),
            FactChange::Type(
                base_type,
                Some(TypeDefinition {
                    id: base_type,
                    lifecycle: Lifecycle::Live,
                }),
            ),
            FactChange::Type(
                left_type,
                Some(TypeDefinition {
                    id: left_type,
                    lifecycle: Lifecycle::Live,
                }),
            ),
            FactChange::Type(
                right_type,
                Some(TypeDefinition {
                    id: right_type,
                    lifecycle: Lifecycle::Removed,
                }),
            ),
            FactChange::Type(
                child_type,
                Some(TypeDefinition {
                    id: child_type,
                    lifecycle: Lifecycle::Live,
                }),
            ),
            FactChange::Tag(
                tag_only,
                Some(TagDefinition {
                    id: tag_only,
                    lifecycle: Lifecycle::Live,
                }),
            ),
            // Diamond inheritance plus a cycle back to child_type to verify cycle safety.
            assignment(
                creation(20, 0),
                Relation::TypeMembership {
                    item: interview,
                    member_of: child_type,
                },
                Lifecycle::Live,
            ),
            assignment(
                creation(20, 1),
                Relation::TypeExtension {
                    child: child_type,
                    parent: left_type,
                },
                Lifecycle::Live,
            ),
            assignment(
                creation(20, 2),
                Relation::TypeExtension {
                    child: child_type,
                    parent: right_type,
                },
                Lifecycle::Live,
            ),
            assignment(
                creation(20, 3),
                Relation::TypeExtension {
                    child: left_type,
                    parent: base_type,
                },
                Lifecycle::Live,
            ),
            assignment(
                creation(20, 4),
                Relation::TypeExtension {
                    child: right_type,
                    parent: base_type,
                },
                Lifecycle::Live,
            ),
            assignment(
                creation(20, 5),
                Relation::TypeExtension {
                    child: base_type,
                    parent: child_type,
                },
                Lifecycle::Live,
            ),
            // Tag membership must not leak into effective_types.
            assignment(
                creation(20, 6),
                Relation::TagMembership {
                    item: interview,
                    tag: tag_only,
                },
                Lifecycle::Live,
            ),
            FactChange::Field(field_date_a, Some(def_a.clone())),
            FactChange::Field(field_date_b, Some(def_b.clone())),
            FactChange::Field(field_score, Some(def_score.clone())),
            FactChange::Field(field_removed_only, Some(def_removed_only.clone())),
            FactChange::Binding(base_type, field_date_a, Some(bind_base.clone())),
            FactChange::Binding(left_type, field_date_a, Some(bind_left.clone())),
            FactChange::Binding(right_type, field_date_b, Some(bind_right.clone())),
            FactChange::Binding(
                right_type,
                field_removed_only,
                Some(bind_removed_only.clone()),
            ),
            FactChange::Entry(entry_a.id, Some(entry_a.clone())),
            FactChange::Entry(entry_b.id, Some(entry_b.clone())),
            FactChange::Entry(entry_score.id, Some(entry_score.clone())),
            FactChange::FieldValidation(interview, field_date_a, Some(val_a.clone())),
            FactChange::FieldValidation(interview, field_date_b, Some(val_b.clone())),
            FactChange::FieldValidation(interview, field_score, Some(val_score.clone())),
            FactChange::Edition(edition_key, Some(edition.clone())),
            FactChange::Card(card_live_key, Some(card_live)),
            FactChange::Card(card_unfiled_key, Some(card_unfiled)),
            FactChange::Card(card_deleted_key, Some(card_deleted)),
        ],
    })?;

    let read1 = index.open_read()?;
    let mut expected_types = vec![base_type, left_type, right_type, child_type];
    expected_types.sort();
    assert_eq!(read1.effective_types(interview)?, expected_types);
    assert!(read1.effective_types(unfiled_card_note)?.is_empty());

    // `right_type` is removed: its bindings are left out, and so is a field
    // that nothing but the removed type gives the item. A field the item has a
    // value for stays, without the binding.
    let fields = read1.fields(interview)?;
    assert_eq!(fields.len(), 3);
    assert_eq!(fields[0].definition, def_a);
    assert_eq!(fields[0].bindings, vec![bind_base, bind_left]);
    assert_eq!(fields[0].entries, vec![entry_a]);
    assert_eq!(fields[0].validation, val_a);

    assert_eq!(fields[1].definition, def_score);
    assert!(fields[1].bindings.is_empty());
    assert_eq!(fields[1].entries, vec![entry_score]);
    assert_eq!(fields[1].validation, val_score);

    assert_eq!(fields[2].definition, def_b);
    assert!(fields[2].bindings.is_empty());
    assert_eq!(fields[2].entries, vec![entry_b]);
    assert_eq!(fields[2].validation, val_b);

    assert_eq!(read1.edition(edition_key)?, Some(edition));

    // Unreviewed live and unfiled cards are due; deleted card is hidden.
    let now = 1_750_000_000;
    assert_eq!(
        read1.due_cards(now, None)?,
        vec![card_live_key, card_unfiled_key]
    );
    let only_unfiled: BTreeSet<NodeId> = [unfiled_card_note].into();
    assert_eq!(
        read1.due_cards(now, Some(&only_unfiled))?,
        vec![card_unfiled_key]
    );

    // Grade card_live so it moves into the future; restore deleted_card_note.
    let observed = DateTime::<FixedOffset>::parse_from_rfc3339("2026-06-01T12:00:00+00:00")
        .map_err(|err| ProjectionError::Index(err.to_string()))?;
    let review = Review::capture(card_live_key, 4, observed, None)
        .map_err(|err| ProjectionError::Index(err.to_string()))?;
    let review_op = OpId {
        clock: 40,
        device: 2,
    };
    let rev2 = revision(11);
    index.apply_delta(&Delta {
        from: rev1,
        to: rev2,
        changes: vec![
            FactChange::Review(review_op, Box::new(review)),
            item(deleted_card_note, ItemStatus::Live),
            FactChange::Edition(edition_key, None),
            FactChange::Type(
                right_type,
                Some(TypeDefinition {
                    id: right_type,
                    lifecycle: Lifecycle::Live,
                }),
            ),
        ],
    })?;

    let read2 = index.open_read()?;
    assert_eq!(read2.edition(edition_key)?, None);
    // The type is live again, so its bindings count again.
    let fields = read2.fields(interview)?;
    assert_eq!(fields.len(), 4);
    let of = |id: FieldId| fields.iter().find(|read| read.definition.id == id);
    assert_eq!(
        of(field_date_b).map(|read| &read.bindings),
        Some(&vec![bind_right])
    );
    assert_eq!(
        of(field_removed_only).map(|read| &read.bindings),
        Some(&vec![bind_removed_only])
    );
    // At observed timestamp, card_live is scheduled in the future, while unfiled + restored are due.
    assert_eq!(
        read2.due_cards(observed.timestamp(), None)?,
        vec![card_unfiled_key, card_deleted_key]
    );
    // Far in the future, card_live becomes due again after the unreviewed cards.
    assert_eq!(
        read2.due_cards(observed.timestamp() + 86_400 * 365, None)?,
        vec![card_unfiled_key, card_deleted_key, card_live_key]
    );
    // Pinned read1 still sees the original due set and edition.
    assert_eq!(
        read1.due_cards(now, None)?,
        vec![card_live_key, card_unfiled_key]
    );
    assert!(read1.edition(edition_key)?.is_some());
    Ok(())
}

/// Independent dangling-edge, parallel-edge ordering, pagination, and cursor
/// scope fixture. Expects an empty projection opened at `empty_revision()`.
pub fn assert_dangling_edges_conformance(
    index: &mut impl Projection,
) -> Result<(), ProjectionError> {
    let live = node(50);
    let deleted = node(51);
    let pending = node(52);
    let missing = node(53);

    let kind_a = EdgeKind::Named(creation(1, 0));
    let kind_b = EdgeKind::Named(creation(2, 0));

    let edge_plain_to_deleted = EdgeRecord {
        edge: Edge {
            id: EdgeId::Legacy {
                from: live,
                to: deleted,
            },
            from: live,
            to: deleted,
            kind: EdgeKind::Plain,
            details: None,
            lifecycle: Lifecycle::Live,
        },
        alternatives: EdgeAlternatives::default(),
    };
    let edge_named_a_to_missing = EdgeRecord {
        edge: Edge {
            id: EdgeId::Created(creation(5, 1)),
            from: live,
            to: missing,
            kind: kind_a,
            details: Some("supports missing claim".into()),
            lifecycle: Lifecycle::Live,
        },
        alternatives: EdgeAlternatives::default(),
    };
    let edge_named_a_to_pending = EdgeRecord {
        edge: Edge {
            id: EdgeId::Created(creation(5, 0)),
            from: live,
            to: pending,
            kind: kind_a,
            details: Some("supports pending claim".into()),
            lifecycle: Lifecycle::Live,
        },
        alternatives: EdgeAlternatives::default(),
    };
    let edge_named_b_removed = EdgeRecord {
        edge: Edge {
            id: EdgeId::Created(creation(6, 0)),
            from: live,
            to: deleted,
            kind: kind_b,
            details: None,
            lifecycle: Lifecycle::Removed,
        },
        alternatives: EdgeAlternatives::default(),
    };
    let edge_from_missing_to_live = EdgeRecord {
        edge: Edge {
            id: EdgeId::Created(creation(7, 0)),
            from: missing,
            to: live,
            kind: EdgeKind::Plain,
            details: None,
            lifecycle: Lifecycle::Live,
        },
        alternatives: EdgeAlternatives::default(),
    };

    let rev1 = revision(20);
    index.apply_delta(&Delta {
        from: empty_revision(),
        to: rev1.clone(),
        changes: vec![
            item(live, ItemStatus::Live),
            item(deleted, ItemStatus::Deleted),
            FactChange::Item(
                pending,
                Some(ItemRead {
                    status: ItemStatus::Pending,
                    item: None,
                }),
            ),
            // Insert out of sorted order to verify deterministic (kind, id) sort.
            FactChange::Edge(
                edge_named_a_to_missing.edge.id,
                Some(edge_named_a_to_missing.clone()),
            ),
            FactChange::Edge(edge_named_b_removed.edge.id, Some(edge_named_b_removed)),
            FactChange::Edge(
                edge_plain_to_deleted.edge.id,
                Some(edge_plain_to_deleted.clone()),
            ),
            FactChange::Edge(
                edge_named_a_to_pending.edge.id,
                Some(edge_named_a_to_pending.clone()),
            ),
            FactChange::Edge(
                edge_from_missing_to_live.edge.id,
                Some(edge_from_missing_to_live.clone()),
            ),
        ],
    })?;

    let read = index.open_read()?;
    // Outgoing from live: Plain first, then Named(kind_a) sorted by EdgeId (slot 0 then slot 1).
    // Removed edge is excluded.
    let empty_page = read.connections(live, Direction::Outgoing, None, 0)?;
    assert!(empty_page.rows.is_empty());
    assert!(empty_page.next.is_none());

    let p1 = read.connections(live, Direction::Outgoing, None, 2)?;
    assert_eq!(
        p1.rows,
        vec![
            edge_plain_to_deleted.clone(),
            edge_named_a_to_pending.clone()
        ]
    );
    let cursor1 = p1.next.ok_or(ProjectionError::WrongCursor)?;

    // Wrong direction or wrong item rejects cursor with WrongCursor.
    assert_eq!(
        read.connections(live, Direction::Incoming, Some(&cursor1), 2)
            .err(),
        Some(ProjectionError::WrongCursor)
    );
    assert_eq!(
        read.connections(deleted, Direction::Outgoing, Some(&cursor1), 2)
            .err(),
        Some(ProjectionError::WrongCursor)
    );
    assert_eq!(
        read.children(Parent::Root, Some(&cursor1), 2).err(),
        Some(ProjectionError::WrongCursor)
    );

    // Tampered opaque position bytes reject with WrongCursor.
    let bad_cursor = Cursor {
        revision: rev1.clone(),
        scope: ReadScope::Connections(live, Direction::Outgoing),
        position: vec![99, 1, 2],
    };
    assert_eq!(
        read.connections(live, Direction::Outgoing, Some(&bad_cursor), 2)
            .err(),
        Some(ProjectionError::WrongCursor)
    );

    let p2 = read.connections(live, Direction::Outgoing, Some(&cursor1), 2)?;
    assert_eq!(p2.rows, vec![edge_named_a_to_missing.clone()]);
    assert!(p2.next.is_none());

    // Incoming edges to deleted, pending, and missing endpoints are all preserved.
    assert_eq!(
        read.connections(deleted, Direction::Incoming, None, 10)?
            .rows,
        vec![edge_plain_to_deleted]
    );
    assert_eq!(
        read.connections(pending, Direction::Incoming, None, 10)?
            .rows,
        vec![edge_named_a_to_pending]
    );
    assert_eq!(
        read.connections(missing, Direction::Incoming, None, 10)?
            .rows,
        vec![edge_named_a_to_missing]
    );
    assert_eq!(
        read.connections(live, Direction::Incoming, None, 10)?.rows,
        vec![edge_from_missing_to_live]
    );

    // Advance revision and confirm old connections cursor returns StaleRevision.
    let rev2 = revision(21);
    index.apply_delta(&Delta {
        from: rev1,
        to: rev2,
        changes: Vec::new(),
    })?;
    let latest = index.open_read()?;
    assert_eq!(
        latest
            .connections(live, Direction::Outgoing, Some(&cursor1), 2)
            .err(),
        Some(ProjectionError::StaleRevision)
    );
    Ok(())
}

/// Independent error-handling, ordering-tie, invalid-delta-key, and
/// cancellation fixture. Expects an empty projection opened at `empty_revision()`.
pub fn assert_errors_and_ordering_conformance(
    index: &mut impl Projection,
) -> Result<(), ProjectionError> {
    let a = node(70);
    let b = node(71);
    let c = node(72);

    let p_prefix = Placement {
        id: PlacementId::Created(creation(1, 0)),
        child: c,
        position: Position {
            parent: Parent::Root,
            after: None,
            order: OrderKey(vec![1]),
        },
        lifecycle: Lifecycle::Live,
    };
    let p_legacy_tie = Placement {
        id: PlacementId::Legacy(a),
        child: a,
        position: Position {
            parent: Parent::Root,
            after: None,
            order: OrderKey(vec![1]),
        },
        lifecycle: Lifecycle::Live,
    };
    let p_extended = Placement {
        id: PlacementId::Legacy(b),
        child: b,
        position: Position {
            parent: Parent::Root,
            after: None,
            order: OrderKey(vec![1, 0]),
        },
        lifecycle: Lifecycle::Live,
    };

    let rev1 = revision(30);
    index.apply_delta(&Delta {
        from: empty_revision(),
        to: rev1.clone(),
        changes: vec![
            item(a, ItemStatus::Live),
            item(b, ItemStatus::Live),
            item(c, ItemStatus::Live),
            FactChange::Placement(p_extended.id, Some(p_extended.clone())),
            FactChange::Placement(p_prefix.id, Some(p_prefix.clone())),
            FactChange::Placement(p_legacy_tie.id, Some(p_legacy_tie.clone())),
        ],
    })?;

    // OrderKey([1]) with PlacementId::Legacy < OrderKey([1]) with PlacementId::Created < OrderKey([1, 0]).
    let read = index.open_read()?;
    let ordered = read.children(Parent::Root, None, 10)?.rows;
    assert_eq!(
        ordered.iter().map(|p| p.id).collect::<Vec<_>>(),
        vec![p_legacy_tie.id, p_prefix.id, p_extended.id]
    );

    // Stale `from` revision fails with StaleRevision.
    let rev2 = revision(31);
    assert_eq!(
        index.apply_delta(&Delta {
            from: empty_revision(),
            to: rev2.clone(),
            changes: Vec::new(),
        }),
        Err(ProjectionError::StaleRevision)
    );

    // Mismatched library or schema in `to` fails with InvalidDelta.
    let mut wrong_lib = rev2.clone();
    wrong_lib.library = LibraryId(999);
    assert_eq!(
        index.apply_delta(&Delta {
            from: rev1.clone(),
            to: wrong_lib,
            changes: Vec::new(),
        }),
        Err(ProjectionError::InvalidDelta)
    );
    let mut wrong_schema = rev2.clone();
    wrong_schema.schema = 99;
    assert_eq!(
        index.apply_delta(&Delta {
            from: rev1.clone(),
            to: wrong_schema,
            changes: Vec::new(),
        }),
        Err(ProjectionError::InvalidDelta)
    );

    // Invalid keys across FactChange variants must all fail with InvalidDelta and leave state intact.
    let bad_changes = vec![
        // Item ID mismatch
        FactChange::Item(
            b,
            Some(ItemRead {
                status: ItemStatus::Live,
                item: Some(Item {
                    id: a,
                    lifecycle: Lifecycle::Live,
                    body: "bad".into(),
                    tokens: Vec::new(),
                }),
            }),
        ),
        // Item status Missing cannot be stored as Some
        FactChange::Item(
            a,
            Some(ItemRead {
                status: ItemStatus::Missing,
                item: None,
            }),
        ),
        // Edge ID mismatch
        FactChange::Edge(
            EdgeId::Legacy { from: b, to: a },
            Some(EdgeRecord {
                edge: Edge {
                    id: EdgeId::Legacy { from: a, to: b },
                    from: a,
                    to: b,
                    kind: EdgeKind::Plain,
                    details: None,
                    lifecycle: Lifecycle::Live,
                },
                alternatives: EdgeAlternatives::default(),
            }),
        ),
        // Type ID mismatch
        FactChange::Type(
            TypeId::Item(a),
            Some(TypeDefinition {
                id: TypeId::Item(b),
                lifecycle: Lifecycle::Live,
            }),
        ),
        // Tag ID mismatch
        FactChange::Tag(
            a,
            Some(TagDefinition {
                id: b,
                lifecycle: Lifecycle::Live,
            }),
        ),
        // Binding owner/field mismatch
        FactChange::Binding(
            TypeId::Item(a),
            FieldId::Custom(OpId {
                clock: 1,
                device: 2,
            }),
            Some(FieldBinding {
                owner: TypeId::Item(b),
                field: FieldId::Custom(OpId {
                    clock: 1,
                    device: 2,
                }),
                cardinality: Cardinality::One,
                essential: false,
                shown: true,
                restrictions: Restrictions::default(),
            }),
        ),
        // Entry legacy item/field mismatch
        FactChange::Entry(
            EntryId::Legacy {
                item: a,
                field: FieldId::Custom(OpId {
                    clock: 1,
                    device: 2,
                }),
            },
            Some(FieldEntry {
                id: EntryId::Legacy {
                    item: a,
                    field: FieldId::Custom(OpId {
                        clock: 1,
                        device: 2,
                    }),
                },
                item: b,
                field: FieldId::Custom(OpId {
                    clock: 1,
                    device: 2,
                }),
                versions: Vec::new(),
            }),
        ),
        // FieldValidation diagnostic item mismatch
        FactChange::FieldValidation(
            a,
            FieldId::Custom(OpId {
                clock: 1,
                device: 2,
            }),
            Some(Validation {
                agreed: Vec::new(),
                diagnostics: vec![Diagnostic {
                    item: b,
                    field: FieldId::Custom(OpId {
                        clock: 1,
                        device: 2,
                    }),
                    entry: None,
                    kind: DiagnosticKind::MissingEssential,
                }],
            }),
        ),
        // Review with invalid grade (> 5)
        FactChange::Review(
            OpId {
                clock: 99,
                device: 2,
            },
            Box::new(Review {
                card: CardKey {
                    node: a,
                    id: crate::review::CardId {
                        created: OpId {
                            clock: 1,
                            device: 2,
                        },
                        slot: 0,
                    },
                },
                grade: 9,
                rating_map: 1,
                observed_at: DateTime::<FixedOffset>::parse_from_rfc3339(
                    "2026-06-01T12:00:00+00:00",
                )
                .map_err(|err| ProjectionError::Index(err.to_string()))?,
                effective_at: 1_780_315_200,
            }),
        ),
    ];

    for bad in bad_changes {
        assert_eq!(
            index.apply_delta(&Delta {
                from: rev1.clone(),
                to: rev2.clone(),
                changes: vec![FactChange::Placement(p_prefix.id, None), bad],
            }),
            Err(ProjectionError::InvalidDelta)
        );
        let check = index.open_read()?;
        assert_eq!(check.stamp().revision, rev1);
        assert_eq!(check.children(Parent::Root, None, 10)?.rows.len(), 3);
    }

    // Cancellation checks across preview_schema, run_query, and rebuild.
    let cancel = CancelHandle::default();
    cancel.cancel();
    assert_eq!(
        read.preview_schema(&[], Limits::default(), &cancel).err(),
        Some(ProjectionError::Cancelled)
    );
    let mut empty_iter = std::iter::empty();
    assert_eq!(
        index.rebuild(&rev2, &mut empty_iter, &cancel).err(),
        Some(ProjectionError::Cancelled)
    );
    Ok(())
}

fn node(clock: u64) -> NodeId {
    NodeId::Note(OpId { clock, device: 2 })
}

fn creation(clock: u64, slot: u32) -> Creation {
    Creation {
        operation: GraphOpId { clock, device: 2 },
        slot,
    }
}

fn graph_op(clock: u64) -> OperationId {
    OperationId::Graph(GraphOpId { clock, device: 2 })
}

fn revision(clock: u64) -> Revision {
    Revision {
        frontier: [OperationId::Legacy(OpId { clock, device: 2 })].into(),
        ..empty_revision()
    }
}

fn assignment(id: Creation, relation: Relation, lifecycle: Lifecycle) -> FactChange {
    let rel_id = RelationId::Created(id);
    FactChange::Assignment(
        rel_id,
        Some(Assignment {
            id: rel_id,
            relation,
            observed_additions: BTreeSet::new(),
            presence: Vec::new(),
            lifecycle,
        }),
    )
}

fn item(id: NodeId, status: ItemStatus) -> FactChange {
    FactChange::Item(
        id,
        Some(ItemRead {
            status,
            item: Some(Item {
                id,
                lifecycle: if status == ItemStatus::Deleted {
                    Lifecycle::Removed
                } else {
                    Lifecycle::Live
                },
                body: "fixture".into(),
                tokens: Vec::new(),
            }),
        }),
    )
}

fn placement(child: NodeId) -> FactChange {
    let id = PlacementId::Legacy(child);
    FactChange::Placement(
        id,
        Some(Placement {
            id,
            child,
            position: Position {
                parent: Parent::Root,
                after: None,
                order: OrderKey(vec![1]),
            },
            lifecycle: Lifecycle::Live,
        }),
    )
}
