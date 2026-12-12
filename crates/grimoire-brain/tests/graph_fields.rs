#![cfg(test)]

use std::collections::BTreeSet;

use chrono::NaiveDate;
use grimoire_brain::graph::fields::{
    Cardinality, Choice, ChoiceId, DiagnosticKind, EffectiveCardinality, EntryId, FieldBinding,
    FieldCommand, FieldDefinition, FieldStore, FieldValidation, FiniteNumber, PreviewConfirmError,
    Restrictions, SchemaConflictDetail, StaticTaxonomy, StoredValue, Value, ValueKind,
    WriteRejection, confirm_preview, parse_stored_value, preview_schema, provisional_value,
    refresh_preview,
};
use grimoire_brain::graph::projection::{FactChange, ProjectionError, Revision};
use grimoire_brain::graph::query::{
    Atom, CancelHandle, Cell, Clause, Limit, Limits, QUERY_VERSION, Query, QueryDefinition,
    Relation, SavedDefinition, Term,
};
use grimoire_brain::graph::taxonomy::TypeId;
use grimoire_brain::graph::{Creation, GraphOpId, LibraryId, Lifecycle, OperationId};
use grimoire_brain::model::{Builtin, Change, Edit, FieldId, Model, NodeId, OpId, Place};
use grimoire_brain::schema::SavedQuery;

fn op(clock: u64, device: u64) -> OperationId {
    OperationId::Graph(GraphOpId { clock, device })
}

fn graph_creation(clock: u64, device: u64, slot: u32) -> Creation {
    Creation {
        operation: GraphOpId { clock, device },
        slot,
    }
}

fn field_id(clock: u64, slot: u32) -> FieldId {
    FieldId::Graph(graph_creation(clock, 1, slot))
}

fn entry_id(clock: u64, device: u64, slot: u32) -> EntryId {
    EntryId::Created(graph_creation(clock, device, slot))
}

fn choice_id(clock: u64, slot: u32) -> ChoiceId {
    ChoiceId::Created(graph_creation(clock, 1, slot))
}

fn node(clock: u64) -> NodeId {
    NodeId::Note(OpId { clock, device: 1 })
}

fn item_type(clock: u64) -> TypeId {
    TypeId::Item(node(clock))
}

fn rev(clocks: &[u64]) -> Revision {
    Revision {
        library: LibraryId(95),
        frontier: clocks.iter().map(|&c| op(c, 1)).collect(),
        schema: 1,
    }
}

fn simple_def(id: FieldId, name: &str, kind: ValueKind) -> FieldDefinition {
    FieldDefinition {
        id,
        name: name.into(),
        kind,
        restrictions: Restrictions::default(),
        choices: Vec::new(),
        lifecycle: Lifecycle::Live,
    }
}

fn simple_binding(
    owner: TypeId,
    field: FieldId,
    cardinality: Cardinality,
    essential: bool,
    shown: bool,
) -> FieldBinding {
    FieldBinding {
        owner,
        field,
        cardinality,
        essential,
        shown,
        restrictions: Restrictions::default(),
    }
}

#[test]
fn distinct_field_ids_with_same_display_name_stay_separate_and_disambiguate() {
    let mut store = FieldStore::new();
    let mut taxonomy = StaticTaxonomy::default();

    let interview_type = item_type(10);
    let source_type = item_type(11);
    taxonomy.set_type_name(interview_type, "Interview");
    taxonomy.set_type_name(source_type, "Source");

    let item = node(100);
    taxonomy.set_effective_types(item, [interview_type, source_type]);

    let interview_date = field_id(1, 0);
    let source_date = field_id(2, 0);
    let same_type_second_date = field_id(3, 0);

    for (clock, fid, owner) in [
        (1, interview_date, interview_type),
        (2, source_date, source_type),
    ] {
        store.apply_command(
            op(clock, 1),
            &FieldCommand::DefineField {
                definition: simple_def(fid, "Date", ValueKind::Date),
                observed: BTreeSet::new(),
            },
        );
        store.apply_command(
            op(clock + 10, 1),
            &FieldCommand::BindField {
                binding: simple_binding(owner, fid, Cardinality::One, false, true),
                observed: BTreeSet::new(),
            },
        );
    }

    // Write distinct values to each "Date" field.
    let d1 = NaiveDate::from_ymd_opt(2026, 3, 14).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2025, 11, 2).unwrap();
    store
        .set_checked_value(
            &taxonomy,
            op(20, 1),
            entry_id(20, 1, 0),
            item,
            interview_date,
            Value::Date(d1),
            Some("2026-03-14".into()),
            BTreeSet::new(),
        )
        .unwrap();
    store
        .set_checked_value(
            &taxonomy,
            op(21, 1),
            entry_id(21, 1, 0),
            item,
            source_date,
            Value::Date(d2),
            Some("2025-11-02".into()),
            BTreeSet::new(),
        )
        .unwrap();

    // Both FieldIds appear separately with their own agreed values.
    let validator = store.validator(&taxonomy);
    assert_eq!(
        validator
            .validate_field(item, interview_date)
            .unwrap()
            .agreed,
        vec![Value::Date(d1)]
    );
    assert_eq!(
        validator.validate_field(item, source_date).unwrap().agreed,
        vec![Value::Date(d2)]
    );

    // Display labels disambiguate by owning type name.
    let labels = store.field_labels(&taxonomy, item);
    assert_eq!(labels.len(), 2);
    assert!(labels.iter().all(|l| l.ambiguous_name));
    let l1 = labels.iter().find(|l| l.field == interview_date).unwrap();
    let l2 = labels.iter().find(|l| l.field == source_date).unwrap();
    assert_eq!(l1.disambiguated, "Date (Interview)");
    assert_eq!(l2.disambiguated, "Date (Source)");

    // Renaming one updates labels immediately so neither is ambiguous.
    let observed = store
        .definition_versions(interview_date)
        .iter()
        .map(|v| v.origin)
        .collect();
    store.apply_command(
        op(30, 1),
        &FieldCommand::DefineField {
            definition: simple_def(interview_date, "Interview date", ValueKind::Date),
            observed,
        },
    );
    let renamed = store.field_labels(&taxonomy, item);
    let r1 = renamed.iter().find(|l| l.field == interview_date).unwrap();
    let r2 = renamed.iter().find(|l| l.field == source_date).unwrap();
    assert!(!r1.ambiguous_name);
    assert!(!r2.ambiguous_name);
    assert_eq!(r1.disambiguated, "Interview date");
    assert_eq!(r2.disambiguated, "Date");

    // Two distinct fields with the same name on the SAME type still get
    // distinct disambiguated labels.
    store.apply_command(
        op(31, 1),
        &FieldCommand::DefineField {
            definition: simple_def(same_type_second_date, "Date", ValueKind::Date),
            observed: BTreeSet::new(),
        },
    );
    store.apply_command(
        op(32, 1),
        &FieldCommand::BindField {
            binding: simple_binding(
                source_type,
                same_type_second_date,
                Cardinality::One,
                false,
                true,
            ),
            observed: BTreeSet::new(),
        },
    );
    let same_type_labels = store.field_labels(&taxonomy, item);
    let s1 = same_type_labels
        .iter()
        .find(|l| l.field == source_date)
        .unwrap();
    let s2 = same_type_labels
        .iter()
        .find(|l| l.field == same_type_second_date)
        .unwrap();
    assert_ne!(s1.disambiguated, s2.disambiguated);
}

#[test]
fn same_field_id_inherited_via_multiple_routes_appears_once_with_sources() {
    let mut store = FieldStore::new();
    let mut taxonomy = StaticTaxonomy::default();

    let type_a = item_type(10);
    let type_b = item_type(11);
    let item = node(100);
    taxonomy.set_effective_types(item, [type_a, type_b]);

    let shared_field = field_id(1, 0);
    store.apply_command(
        op(1, 1),
        &FieldCommand::DefineField {
            definition: simple_def(shared_field, "Tagline", ValueKind::Text),
            observed: BTreeSet::new(),
        },
    );
    store.apply_command(
        op(2, 1),
        &FieldCommand::BindField {
            binding: simple_binding(type_a, shared_field, Cardinality::One, false, false),
            observed: BTreeSet::new(),
        },
    );
    store.apply_command(
        op(3, 1),
        &FieldCommand::BindField {
            binding: simple_binding(type_b, shared_field, Cardinality::One, true, true),
            observed: BTreeSet::new(),
        },
    );

    let fields = store.effective_fields(&taxonomy, item);
    assert_eq!(fields.len(), 1);
    let ef = &fields[0];
    assert_eq!(ef.field, shared_field);
    assert_eq!(ef.sources, vec![type_a, type_b]);
    // Essential if ANY active binding requires it; shown defaults to true if
    // ANY active binding shows it.
    assert!(ef.essential);
    assert!(ef.default_shown);
    assert!(ef.shown);
}

#[test]
fn one_versus_many_dispute_surfaces_schema_conflict_and_retains_values() {
    let mut store = FieldStore::new();
    let mut taxonomy = StaticTaxonomy::default();

    let type_one = item_type(10);
    let type_many = item_type(11);
    let item = node(100);
    taxonomy.set_effective_types(item, [type_one, type_many]);

    let topic = field_id(1, 0);
    store.apply_command(
        op(1, 1),
        &FieldCommand::DefineField {
            definition: simple_def(topic, "Topic", ValueKind::Text),
            observed: BTreeSet::new(),
        },
    );
    // Start with Many only, write two distinct entries.
    store.apply_command(
        op(2, 1),
        &FieldCommand::BindField {
            binding: simple_binding(type_many, topic, Cardinality::Many, false, true),
            observed: BTreeSet::new(),
        },
    );
    store
        .set_checked_value(
            &taxonomy,
            op(3, 1),
            entry_id(3, 1, 0),
            item,
            topic,
            Value::Text("Estuary".into()),
            Some("Estuary".into()),
            BTreeSet::new(),
        )
        .unwrap();
    store
        .set_checked_value(
            &taxonomy,
            op(4, 2),
            entry_id(4, 2, 0),
            item,
            topic,
            Value::Text("Tides".into()),
            Some("Tides".into()),
            BTreeSet::new(),
        )
        .unwrap();

    // Now type_one binds the same field as Cardinality::One -> SchemaConflict!
    store.apply_command(
        op(5, 1),
        &FieldCommand::BindField {
            binding: simple_binding(type_one, topic, Cardinality::One, false, true),
            observed: BTreeSet::new(),
        },
    );

    let detailed = store.validate_field_detailed(&taxonomy, item, topic);
    assert_eq!(
        detailed.effective.cardinality,
        EffectiveCardinality::Conflict {
            one_origins: vec![type_one],
            many_origins: vec![type_many],
        }
    );
    assert!(detailed.effective.schema_conflicts.iter().any(|c| matches!(
        c,
        SchemaConflictDetail::CardinalityDispute { one_origins, many_origins, .. }
            if one_origins == &vec![type_one] && many_origins == &vec![type_many]
    )));
    assert!(
        detailed
            .validation
            .diagnostics
            .iter()
            .any(|d| d.kind == DiagnosticKind::SchemaConflict && d.entry.is_none())
    );
    assert!(detailed.validation.agreed.is_empty());

    // Both existing entries are retained untouched.
    assert_eq!(store.entries_for(item, topic).len(), 2);

    // New writes are rejected until an explicit schema decision resolves the dispute.
    let err = store
        .set_checked_value(
            &taxonomy,
            op(6, 1),
            entry_id(6, 1, 0),
            item,
            topic,
            Value::Text("Marsh".into()),
            None,
            BTreeSet::new(),
        )
        .unwrap_err();
    assert!(matches!(err, WriteRejection::SchemaConflict(_)));

    // Resolve the dispute by switching type_many to Cardinality::One.
    store.apply_command(
        op(7, 1),
        &FieldCommand::BindField {
            binding: simple_binding(type_many, topic, Cardinality::One, false, true),
            observed: [op(2, 1)].into(),
        },
    );

    // SchemaConflict is gone; ExcessValues now fires, and BOTH values are retained!
    let after = store.validate_field_detailed(&taxonomy, item, topic);
    assert_eq!(after.effective.cardinality, EffectiveCardinality::One);
    assert!(after.effective.schema_conflicts.is_empty());
    assert!(
        after
            .validation
            .diagnostics
            .iter()
            .any(|d| d.kind == DiagnosticKind::ExcessValues)
    );
    assert_eq!(store.entries_for(item, topic).len(), 2);

    // Adding another entry on a Cardinality::One field is rejected.
    let cap_err = store
        .set_checked_value(
            &taxonomy,
            op(8, 1),
            entry_id(8, 1, 0),
            item,
            topic,
            Value::Text("Extra".into()),
            None,
            BTreeSet::new(),
        )
        .unwrap_err();
    assert_eq!(cap_err, WriteRejection::CardinalityExceeded);
}

#[test]
fn choices_keep_stable_ids_retire_cleanly_and_enforce_permitted_intersection() {
    let mut store = FieldStore::new();
    let mut taxonomy = StaticTaxonomy::default();

    let type_a = item_type(10);
    let type_b = item_type(11);
    let item = node(100);
    taxonomy.set_effective_types(item, [type_a, type_b]);

    let status = field_id(1, 0);
    let c_draft = choice_id(1, 1);
    let c_review = choice_id(1, 2);
    let c_done = choice_id(1, 3);

    store.apply_command(
        op(1, 1),
        &FieldCommand::DefineField {
            definition: FieldDefinition {
                id: status,
                name: "Status".into(),
                kind: ValueKind::Choice,
                restrictions: Restrictions::default(),
                choices: vec![
                    Choice {
                        id: c_draft.clone(),
                        label: "Draft".into(),
                        lifecycle: Lifecycle::Live,
                    },
                    Choice {
                        id: c_review.clone(),
                        label: "Review".into(),
                        lifecycle: Lifecycle::Live,
                    },
                    Choice {
                        id: c_done.clone(),
                        label: "Done".into(),
                        lifecycle: Lifecycle::Live,
                    },
                ],
                lifecycle: Lifecycle::Live,
            },
            observed: BTreeSet::new(),
        },
    );
    // Binding A permits {Draft, Review}; Binding B permits {Review, Done}.
    // Compatible intersection = {Review}.
    store.apply_command(
        op(2, 1),
        &FieldCommand::BindField {
            binding: FieldBinding {
                owner: type_a,
                field: status,
                cardinality: Cardinality::One,
                essential: false,
                shown: true,
                restrictions: Restrictions {
                    permitted: Some(
                        [
                            Value::Choice(c_draft.clone()),
                            Value::Choice(c_review.clone()),
                        ]
                        .into(),
                    ),
                    target_types: None,
                },
            },
            observed: BTreeSet::new(),
        },
    );
    store.apply_command(
        op(3, 1),
        &FieldCommand::BindField {
            binding: FieldBinding {
                owner: type_b,
                field: status,
                cardinality: Cardinality::One,
                essential: false,
                shown: true,
                restrictions: Restrictions {
                    permitted: Some(
                        [
                            Value::Choice(c_review.clone()),
                            Value::Choice(c_done.clone()),
                        ]
                        .into(),
                    ),
                    target_types: None,
                },
            },
            observed: BTreeSet::new(),
        },
    );

    // Value outside intersection is rejected on new writes.
    assert_eq!(
        store
            .set_checked_value(
                &taxonomy,
                op(4, 1),
                entry_id(4, 1, 0),
                item,
                status,
                Value::Choice(c_draft.clone()),
                None,
                BTreeSet::new(),
            )
            .unwrap_err(),
        WriteRejection::DisallowedValue
    );

    // Value inside intersection succeeds.
    store
        .set_checked_value(
            &taxonomy,
            op(5, 1),
            entry_id(5, 1, 0),
            item,
            status,
            Value::Choice(c_review.clone()),
            Some("Review".into()),
            BTreeSet::new(),
        )
        .unwrap();
    assert_eq!(
        store
            .validator(&taxonomy)
            .validate_field(item, status)
            .unwrap()
            .agreed,
        vec![Value::Choice(c_review.clone())]
    );

    // Retire the "Review" choice.
    store.apply_command(
        op(6, 1),
        &FieldCommand::RetireChoice {
            field: status,
            choice: c_review.clone(),
            observed: [op(1, 1)].into(),
        },
    );

    // Retired choice label remains readable!
    assert_eq!(
        store.definition(status).unwrap().choice_label(&c_review),
        Some("Review")
    );
    // Existing stored assignment is retained, flagged DisallowedValue, and
    // retiring the only overlapping choice also creates a DisjointPermittedValues conflict.
    let entries = store.entries_for(item, status);
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].versions[0].value.as_ref().unwrap().typed,
        Some(Value::Choice(c_review.clone()))
    );
    let diag = store.validate_field_detailed(&taxonomy, item, status);
    assert!(
        diag.validation
            .diagnostics
            .iter()
            .any(|d| d.kind == DiagnosticKind::DisallowedValue)
    );
    assert!(
        diag.validation
            .diagnostics
            .iter()
            .any(|d| d.kind == DiagnosticKind::SchemaConflict)
    );
}

#[test]
fn target_type_inheritance_and_conjunction_across_restrictions() {
    let mut store = FieldStore::new();
    let mut taxonomy = StaticTaxonomy::default();

    let person = item_type(10);
    let expert = item_type(11);
    let org = item_type(12);
    let verified = item_type(13);
    let interview = item_type(14);
    let source = item_type(15);

    let item = node(100);
    taxonomy.set_effective_types(item, [interview, source]);

    // Expert inherits Person, and also has Verified.
    let target_expert = node(201);
    taxonomy.set_effective_types(target_expert, [expert, person, verified]);

    // Org satisfies {Person, Org} alternative and Verified.
    let target_org = node(202);
    taxonomy.set_effective_types(target_org, [org, verified]);

    // Unverified person fails second restriction {Verified}.
    let target_unverified = node(203);
    taxonomy.set_effective_types(target_unverified, [expert, person]);

    // Deleted target fails liveness.
    let target_deleted = node(204);
    taxonomy.set_effective_types(target_deleted, [expert, person, verified]);
    taxonomy.mark_item_not_live(target_deleted);

    let subject = field_id(1, 0);
    store.apply_command(
        op(1, 1),
        &FieldCommand::DefineField {
            definition: FieldDefinition {
                id: subject,
                name: "Subject".into(),
                kind: ValueKind::Link,
                restrictions: Restrictions {
                    permitted: None,
                    // Alternatives within one restriction: Person OR Org.
                    target_types: Some([person, org].into()),
                },
                choices: Vec::new(),
                lifecycle: Lifecycle::Live,
            },
            observed: BTreeSet::new(),
        },
    );
    store.apply_command(
        op(2, 1),
        &FieldCommand::BindField {
            binding: simple_binding(interview, subject, Cardinality::Many, false, true),
            observed: BTreeSet::new(),
        },
    );
    // Second restriction from Source: target must ALSO be Verified.
    store.apply_command(
        op(3, 1),
        &FieldCommand::BindField {
            binding: FieldBinding {
                owner: source,
                field: subject,
                cardinality: Cardinality::Many,
                essential: false,
                shown: true,
                restrictions: Restrictions {
                    permitted: None,
                    target_types: Some([verified].into()),
                },
            },
            observed: BTreeSet::new(),
        },
    );

    // Valid targets succeed.
    store
        .set_checked_value(
            &taxonomy,
            op(4, 1),
            entry_id(4, 1, 0),
            item,
            subject,
            Value::Link(target_expert),
            None,
            BTreeSet::new(),
        )
        .unwrap();
    store
        .set_checked_value(
            &taxonomy,
            op(5, 1),
            entry_id(5, 1, 0),
            item,
            subject,
            Value::Link(target_org),
            None,
            BTreeSet::new(),
        )
        .unwrap();

    // Unverified and deleted targets are rejected on new writes.
    assert_eq!(
        store
            .set_checked_value(
                &taxonomy,
                op(6, 1),
                entry_id(6, 1, 0),
                item,
                subject,
                Value::Link(target_unverified),
                None,
                BTreeSet::new(),
            )
            .unwrap_err(),
        WriteRejection::InvalidTarget(target_unverified)
    );
    assert_eq!(
        store
            .set_checked_value(
                &taxonomy,
                op(7, 1),
                entry_id(7, 1, 0),
                item,
                subject,
                Value::Link(target_deleted),
                None,
                BTreeSet::new(),
            )
            .unwrap_err(),
        WriteRejection::InvalidTarget(target_deleted)
    );

    // A concurrent or legacy bad link is retained and flagged InvalidTarget,
    // while valid entries remain in agreed.
    let bad_entry = entry_id(8, 2, 0);
    store.apply_command(
        op(8, 2),
        &FieldCommand::SetEntry {
            id: bad_entry,
            item,
            field: subject,
            value: Some(StoredValue {
                typed: Some(Value::Link(target_unverified)),
                original: Some(target_unverified.external_id()),
            }),
            observed: BTreeSet::new(),
        },
    );

    let val = store
        .validator(&taxonomy)
        .validate_field(item, subject)
        .unwrap();
    assert_eq!(
        val.agreed,
        vec![Value::Link(target_expert), Value::Link(target_org)]
    );
    assert!(
        val.diagnostics
            .iter()
            .any(|d| d.entry == Some(bad_entry) && d.kind == DiagnosticKind::InvalidTarget)
    );
    assert!(store.entry(bad_entry).is_some());
}

#[test]
fn bad_legacy_and_concurrent_values_are_retained_and_resolved_causally() {
    // 1. Lift a legacy store with an unparseable value + concurrent edit.
    let mut model = Model::default();
    let book_tag = NodeId::Builtin(Builtin::Book);
    let year_field = FieldId::Builtin {
        tag: Builtin::Book,
        slot: 1,
    };
    let note_op = OpId {
        clock: 1,
        device: 1,
    };
    let note_id = NodeId::Note(note_op);
    model
        .insert(Edit {
            id: note_op,
            dependencies: BTreeSet::new(),
            change: Change::CreateWithText {
                place: Place::default(),
                text: "Old book".into(),
                tag: Some(book_tag),
            },
        })
        .unwrap();
    let d1_field = OpId {
        clock: 2,
        device: 1,
    };
    let d2_field = OpId {
        clock: 2,
        device: 2,
    };
    model
        .insert(Edit {
            id: d1_field,
            dependencies: [note_op].into(),
            change: Change::SetField {
                node: note_id,
                field: year_field,
                value: Some("2024".into()),
            },
        })
        .unwrap();
    model
        .insert(Edit {
            id: d2_field,
            dependencies: [note_op].into(),
            change: Change::SetField {
                node: note_id,
                field: year_field,
                value: Some("circa 1920s".into()),
            },
        })
        .unwrap();

    let lift = model.snapshot().lift_legacy();
    let mut store = FieldStore::from_legacy_lift(&lift);
    let mut taxonomy = StaticTaxonomy::default();
    taxonomy.set_effective_types(note_id, [TypeId::LegacyCompanion(book_tag)]);

    let legacy_entry = EntryId::Legacy {
        item: note_id,
        field: year_field,
    };
    let stored = store.entry(legacy_entry).unwrap();
    assert_eq!(stored.versions.len(), 2);
    assert!(stored.versions.iter().any(|v| {
        v.value
            .as_ref()
            .is_some_and(|sv| sv.original.as_deref() == Some("circa 1920s") && sv.typed.is_none())
    }));
    assert!(provisional_value(&stored).unwrap().is_provisional);

    let val = store
        .validator(&taxonomy)
        .validate_field(note_id, year_field)
        .unwrap();
    assert!(val.agreed.is_empty());
    assert!(
        val.diagnostics
            .iter()
            .any(|d| d.entry == Some(legacy_entry) && d.kind == DiagnosticKind::ValueConflict)
    );
    assert!(
        val.diagnostics
            .iter()
            .any(|d| d.entry == Some(legacy_entry) && d.kind == DiagnosticKind::Unparseable)
    );

    // Resolving while observing ONLY device 1 leaves device 2's unseen variant open!
    let resolve_partial = FieldCommand::SetEntry {
        id: legacy_entry,
        item: note_id,
        field: year_field,
        value: Some(StoredValue {
            typed: Some(Value::Number(FiniteNumber::try_from(2025.0).unwrap())),
            original: Some("2025".into()),
        }),
        observed: [OperationId::Legacy(d1_field)].into(),
    };
    let encoded = resolve_partial.encode().unwrap();
    store.apply_subchange(op(10, 1), &encoded).unwrap();
    assert_eq!(store.entry(legacy_entry).unwrap().versions.len(), 2);

    // Resolving while observing BOTH remaining variants closes the conflict.
    store.apply_command(
        op(11, 1),
        &FieldCommand::SetEntry {
            id: legacy_entry,
            item: note_id,
            field: year_field,
            value: Some(StoredValue {
                typed: Some(Value::Number(FiniteNumber::try_from(1925.0).unwrap())),
                original: Some("1925".into()),
            }),
            observed: [op(10, 1), OperationId::Legacy(d2_field)].into(),
        },
    );
    let resolved = store
        .validator(&taxonomy)
        .validate_field(note_id, year_field)
        .unwrap();
    assert_eq!(
        resolved.agreed,
        vec![Value::Number(FiniteNumber::try_from(1925.0).unwrap())]
    );
    assert!(resolved.diagnostics.is_empty());
}

#[test]
fn missing_essentials_never_prevent_text_saves_and_surface_in_incomplete_items() {
    let mut store = FieldStore::new();
    let mut taxonomy = StaticTaxonomy::default();

    let interview = item_type(10);
    let item = node(100);
    taxonomy.set_effective_types(item, [interview]);

    let interview_date = field_id(1, 0);
    let summary_text = field_id(2, 0);

    store.apply_command(
        op(1, 1),
        &FieldCommand::DefineField {
            definition: simple_def(interview_date, "Interview date", ValueKind::Date),
            observed: BTreeSet::new(),
        },
    );
    // Essential and hidden by default!
    store.apply_command(
        op(2, 1),
        &FieldCommand::BindField {
            binding: simple_binding(interview, interview_date, Cardinality::One, true, false),
            observed: BTreeSet::new(),
        },
    );
    store.apply_command(
        op(3, 1),
        &FieldCommand::DefineField {
            definition: simple_def(summary_text, "Summary", ValueKind::Text),
            observed: BTreeSet::new(),
        },
    );
    store.apply_command(
        op(4, 1),
        &FieldCommand::BindField {
            binding: simple_binding(interview, summary_text, Cardinality::One, true, true),
            observed: BTreeSet::new(),
        },
    );

    // Visibility defaults to hidden, local override can show it.
    let ef = store.effective_field(&taxonomy, item, interview_date);
    assert!(ef.essential);
    assert!(!ef.default_shown);
    assert!(!ef.shown);
    store.set_visibility_override(item, interview_date, Some(true));
    let ef_overridden = store.effective_field(&taxonomy, item, interview_date);
    assert!(!ef_overridden.default_shown);
    assert!(ef_overridden.shown);

    // Save rough note text without filling essential fields -> MUST SUCCEED.
    let outcome = store.save_item_text(&taxonomy, item, "Rough notes from bay interview");
    assert!(outcome.saved);
    assert!(outcome.incomplete);
    assert_eq!(
        store.item_text(item),
        Some("Rough notes from bay interview")
    );
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|d| d.field == interview_date && d.kind == DiagnosticKind::MissingEssential)
    );
    assert_eq!(store.incomplete_items(&taxonomy, &[item]), vec![item]);

    // A blank string on an essential Text field still counts as incomplete!
    store
        .set_checked_raw(
            &taxonomy,
            op(5, 1),
            entry_id(5, 1, 0),
            item,
            summary_text,
            "   ",
            BTreeSet::new(),
        )
        .unwrap();
    let after_blank = store.save_item_text(&taxonomy, item, "Updated rough notes");
    assert!(after_blank.saved);
    assert!(after_blank.incomplete);

    // Filling both essential fields with valid nonblank values clears Incomplete.
    store
        .set_checked_raw(
            &taxonomy,
            op(6, 1),
            entry_id(6, 1, 0),
            item,
            interview_date,
            "2026-12-11",
            BTreeSet::new(),
        )
        .unwrap();
    store
        .set_checked_raw(
            &taxonomy,
            op(7, 1),
            entry_id(5, 1, 0),
            item,
            summary_text,
            "Spoke with marsh ecologist",
            [op(5, 1)].into(),
        )
        .unwrap();
    assert!(store.incomplete_items(&taxonomy, &[item]).is_empty());
}

#[test]
fn schema_preview_pins_revision_reports_impacts_and_requires_refresh_when_stale() {
    let mut store = FieldStore::new();
    let mut taxonomy = StaticTaxonomy::default();

    let interview = item_type(10);
    let item1 = node(101);
    let item2 = node(102);
    taxonomy.set_effective_types(item1, [interview]);
    taxonomy.set_effective_types(item2, [interview]);

    let rating = field_id(1, 0);
    let other_field = field_id(2, 0);

    store.apply_command(
        op(1, 1),
        &FieldCommand::DefineField {
            definition: simple_def(rating, "Rating", ValueKind::Number),
            observed: BTreeSet::new(),
        },
    );
    store.apply_command(
        op(2, 1),
        &FieldCommand::BindField {
            binding: simple_binding(interview, rating, Cardinality::Many, false, true),
            observed: BTreeSet::new(),
        },
    );

    // item1 has two values: 1 and 5. item2 has no value.
    let n1 = Value::Number(FiniteNumber::try_from(1.0).unwrap());
    let n3 = Value::Number(FiniteNumber::try_from(3.0).unwrap());
    let n5 = Value::Number(FiniteNumber::try_from(5.0).unwrap());
    store
        .set_checked_value(
            &taxonomy,
            op(3, 1),
            entry_id(3, 1, 0),
            item1,
            rating,
            n1.clone(),
            Some("1".into()),
            BTreeSet::new(),
        )
        .unwrap();
    store
        .set_checked_value(
            &taxonomy,
            op(4, 1),
            entry_id(4, 1, 0),
            item1,
            rating,
            n5.clone(),
            Some("5".into()),
            BTreeSet::new(),
        )
        .unwrap();

    // Register dependent queries (legacy + advanced) and an unrelated query.
    let q_legacy = node(301);
    let q_advanced = node(302);
    let q_unrelated = node(303);
    store.set_saved_query(
        q_legacy,
        Some(SavedDefinition::from(SavedQuery::Field {
            field: rating,
            value: "5".into(),
        })),
    );
    store.set_saved_query(
        q_advanced,
        Some(SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(Query {
                columns: vec![Term::Variable("i".into())],
                body: vec![Clause::Positive(Atom {
                    relation: Relation::Value,
                    terms: vec![
                        Term::Variable("i".into()),
                        Term::Literal(Cell::Field(rating)),
                        Term::Variable("v".into()),
                    ],
                })],
                rules: Vec::new(),
            }),
        }),
    );
    store.set_saved_query(
        q_unrelated,
        Some(SavedDefinition::from(SavedQuery::Field {
            field: other_field,
            value: "x".into(),
        })),
    );

    // Propose tightening binding to Cardinality::One, essential: true, permitted: {1, 3}.
    let proposal = vec![FactChange::Binding(
        interview,
        rating,
        Some(FieldBinding {
            owner: interview,
            field: rating,
            cardinality: Cardinality::One,
            essential: true,
            shown: true,
            restrictions: Restrictions {
                permitted: Some([n1.clone(), n3].into()),
                target_types: None,
            },
        }),
    )];

    let rev1 = rev(&[4]);
    let cancel = CancelHandle::default();
    let pinned = preview_schema(
        &store,
        &taxonomy,
        &[item1, item2],
        rev1.clone(),
        &proposal,
        Limits::default(),
        &cancel,
    )
    .unwrap();

    // Both items are affected:
    // - item1 gets ExcessValues + DisallowedValue (for 5) + MissingEssential (no agreed single value)
    // - item2 gets MissingEssential
    assert_eq!(pinned.preview.affected, 2);
    assert!(pinned.summary.excess_values >= 1);
    assert!(pinned.summary.changed_validity >= 1);
    assert!(pinned.summary.missing_essential >= 1);
    assert_eq!(pinned.preview.dependent_queries, vec![q_legacy, q_advanced]);
    // Preview never mutates stored entries!
    assert_eq!(store.entries_for(item1, rating).len(), 2);

    // Confirmation succeeds while revision is still rev1.
    assert!(confirm_preview(&pinned, &rev1).is_ok());

    // Now data changes (item2 gets a valid value `1`), advancing revision to rev2.
    store
        .set_checked_value(
            &taxonomy,
            op(5, 1),
            entry_id(5, 1, 0),
            item2,
            rating,
            n1,
            Some("1".into()),
            BTreeSet::new(),
        )
        .unwrap();
    let rev2 = rev(&[5]);

    // Stale preview MUST report refresh required before confirmation!
    assert!(pinned.needs_refresh(&rev2));
    assert_eq!(
        confirm_preview(&pinned, &rev2).unwrap_err(),
        PreviewConfirmError::RefreshRequired {
            pinned: rev1,
            current: rev2.clone(),
        }
    );

    // Refreshing recomputes against rev2: now only item1 is affected!
    let refreshed = refresh_preview(
        &store,
        &taxonomy,
        &[item1, item2],
        rev2.clone(),
        &pinned,
        Limits::default(),
        &cancel,
    )
    .unwrap();
    assert_eq!(refreshed.preview.affected, 1);
    assert!(!refreshed.needs_refresh(&rev2));
    assert!(confirm_preview(&refreshed, &rev2).is_ok());

    // Cancellation stops preview cleanly.
    let cancelled = CancelHandle::default();
    cancelled.cancel();
    assert_eq!(
        preview_schema(
            &store,
            &taxonomy,
            &[item1, item2],
            rev2.clone(),
            &proposal,
            Limits::default(),
            &cancelled,
        )
        .unwrap_err(),
        ProjectionError::Cancelled
    );

    // Row limit caps examples and marks truncated; candidate limit reports LimitReached.
    let row_limited = preview_schema(
        &store,
        &taxonomy,
        &[item1, item2],
        rev2.clone(),
        &proposal,
        Limits {
            rows: 1,
            ..Limits::default()
        },
        &cancel,
    )
    .unwrap();
    assert_eq!(row_limited.preview.examples.len(), 1);
    assert!(row_limited.summary.truncated);

    let cand_limited = preview_schema(
        &store,
        &taxonomy,
        &[item1, item2],
        rev2,
        &proposal,
        Limits {
            candidates: 0,
            ..Limits::default()
        },
        &cancel,
    );
    assert_eq!(
        cand_limited.unwrap_err(),
        ProjectionError::LimitReached(Limit::StagedCandidates)
    );
}

#[test]
fn typed_parsing_equality_and_out_of_order_replay_converge() {
    // Signed zero normalization and typed parsing.
    let num_def = simple_def(field_id(1, 0), "Weight", ValueKind::Number);
    let neg_zero = parse_stored_value(&num_def, "-0.0");
    let pos_zero = parse_stored_value(&num_def, "0");
    assert_eq!(neg_zero.typed, pos_zero.typed);
    assert_eq!(neg_zero.original.as_deref(), Some("-0.0"));

    // Out-of-order and duplicate replay converges identically.
    let f = field_id(2, 0);
    let item = node(50);
    let e = entry_id(1, 1, 0);
    let cmds = [
        (
            op(1, 1),
            FieldCommand::SetEntry {
                id: e,
                item,
                field: f,
                value: Some(StoredValue {
                    typed: Some(Value::Text("v1".into())),
                    original: Some("v1".into()),
                }),
                observed: BTreeSet::new(),
            },
        ),
        (
            op(2, 1),
            FieldCommand::SetEntry {
                id: e,
                item,
                field: f,
                value: Some(StoredValue {
                    typed: Some(Value::Text("v2".into())),
                    original: Some("v2".into()),
                }),
                observed: [op(1, 1)].into(),
            },
        ),
        (
            op(2, 2),
            FieldCommand::SetEntry {
                id: e,
                item,
                field: f,
                value: Some(StoredValue {
                    typed: Some(Value::Text("v2-concurrent".into())),
                    original: Some("v2-concurrent".into()),
                }),
                observed: [op(1, 1)].into(),
            },
        ),
    ];

    let mut forward = FieldStore::new();
    for (o, c) in &cmds {
        forward.apply_command(*o, c);
    }

    let mut reversed_with_dups = FieldStore::new();
    for (o, c) in cmds.iter().rev() {
        reversed_with_dups.apply_command(*o, c);
        reversed_with_dups.apply_command(*o, c);
    }

    assert_eq!(forward.entry(e), reversed_with_dups.entry(e));
    assert_eq!(forward.entry(e).unwrap().versions.len(), 2);
}

#[test]
fn incompatible_target_types_and_field_retirement_retain_old_values() {
    let mut store = FieldStore::new();
    let mut taxonomy = StaticTaxonomy::default();

    let retired_target_type = item_type(10);
    taxonomy.retire_type(retired_target_type);
    let source = item_type(11);
    let item = node(100);
    taxonomy.set_effective_types(item, [source]);

    let link_field = field_id(1, 0);
    store.apply_command(
        op(1, 1),
        &FieldCommand::DefineField {
            definition: FieldDefinition {
                id: link_field,
                name: "Ref".into(),
                kind: ValueKind::Link,
                restrictions: Restrictions {
                    permitted: None,
                    target_types: Some([retired_target_type].into()),
                },
                choices: Vec::new(),
                lifecycle: Lifecycle::Live,
            },
            observed: BTreeSet::new(),
        },
    );
    store.apply_command(
        op(2, 1),
        &FieldCommand::BindField {
            binding: simple_binding(source, link_field, Cardinality::One, false, true),
            observed: BTreeSet::new(),
        },
    );

    let detailed = store.validate_field_detailed(&taxonomy, item, link_field);
    assert!(
        detailed
            .effective
            .schema_conflicts
            .iter()
            .any(|c| matches!(c, SchemaConflictDetail::IncompatibleTargetTypes { .. }))
    );
    assert!(
        detailed
            .validation
            .diagnostics
            .iter()
            .any(|d| d.kind == DiagnosticKind::SchemaConflict)
    );

    // Retired field retains existing entries and rejects new writes, without
    // triggering MissingEssential.
    let text_field = field_id(2, 0);
    store.apply_command(
        op(3, 1),
        &FieldCommand::DefineField {
            definition: simple_def(text_field, "Legacy note", ValueKind::Text),
            observed: BTreeSet::new(),
        },
    );
    store.apply_command(
        op(4, 1),
        &FieldCommand::BindField {
            binding: simple_binding(source, text_field, Cardinality::One, true, true),
            observed: BTreeSet::new(),
        },
    );
    let e = entry_id(5, 1, 0);
    store
        .set_checked_raw(
            &taxonomy,
            op(5, 1),
            e,
            item,
            text_field,
            "Kept value",
            BTreeSet::new(),
        )
        .unwrap();
    store.apply_command(
        op(6, 1),
        &FieldCommand::RetireField {
            field: text_field,
            observed: [op(3, 1)].into(),
        },
    );

    // Old value is retained!
    assert_eq!(store.entries_for(item, text_field).len(), 1);
    assert!(
        !store
            .validate_field_detailed(&taxonomy, item, text_field)
            .incomplete
    );
    // New writes are rejected.
    assert_eq!(
        store
            .set_checked_raw(
                &taxonomy,
                op(7, 1),
                e,
                item,
                text_field,
                "New value",
                [op(5, 1)].into(),
            )
            .unwrap_err(),
        WriteRejection::FieldRetired(text_field)
    );
}

#[test]
fn multi_value_removal_targets_only_observed_entry_and_surfaces_edit_vs_remove() {
    let mut store = FieldStore::new();
    let mut taxonomy = StaticTaxonomy::default();

    let kind_type = item_type(10);
    let item = node(100);
    taxonomy.set_effective_types(item, [kind_type]);

    let tags_field = field_id(1, 0);
    store.apply_command(
        op(1, 1),
        &FieldCommand::DefineField {
            definition: simple_def(tags_field, "Keywords", ValueKind::Text),
            observed: BTreeSet::new(),
        },
    );
    store.apply_command(
        op(2, 1),
        &FieldCommand::BindField {
            binding: simple_binding(kind_type, tags_field, Cardinality::Many, false, true),
            observed: BTreeSet::new(),
        },
    );

    let e1 = entry_id(3, 1, 0);
    let e2 = entry_id(4, 2, 0);
    store
        .set_checked_raw(
            &taxonomy,
            op(3, 1),
            e1,
            item,
            tags_field,
            "marsh",
            BTreeSet::new(),
        )
        .unwrap();
    store
        .set_checked_raw(
            &taxonomy,
            op(4, 2),
            e2,
            item,
            tags_field,
            "estuary",
            BTreeSet::new(),
        )
        .unwrap();

    // Cleanly remove e1; e2 stays intact.
    store.apply_command(
        op(5, 1),
        &FieldCommand::SetEntry {
            id: e1,
            item,
            field: tags_field,
            value: None,
            observed: [op(3, 1)].into(),
        },
    );
    assert_eq!(
        store
            .validator(&taxonomy)
            .validate_field(item, tags_field)
            .unwrap()
            .agreed,
        vec![Value::Text("estuary".into())]
    );

    // Concurrent edit vs removal on e2 surfaces ValueConflict.
    store.apply_command(
        op(6, 1),
        &FieldCommand::SetEntry {
            id: e2,
            item,
            field: tags_field,
            value: None,
            observed: [op(4, 2)].into(),
        },
    );
    store.apply_command(
        op(6, 2),
        &FieldCommand::SetEntry {
            id: e2,
            item,
            field: tags_field,
            value: Some(StoredValue {
                typed: Some(Value::Text("salt marsh".into())),
                original: Some("salt marsh".into()),
            }),
            observed: [op(4, 2)].into(),
        },
    );
    let val = store
        .validator(&taxonomy)
        .validate_field(item, tags_field)
        .unwrap();
    assert!(val.agreed.is_empty());
    assert!(
        val.diagnostics
            .iter()
            .any(|d| d.entry == Some(e2) && d.kind == DiagnosticKind::ValueConflict)
    );
}

#[test]
fn concurrent_definition_and_binding_edits_surface_schema_conflict() {
    let mut store = FieldStore::new();
    let mut taxonomy = StaticTaxonomy::default();

    let t = item_type(10);
    let item = node(100);
    taxonomy.set_effective_types(item, [t]);

    let f = field_id(1, 0);
    // Two devices concurrently define the same field with different kinds.
    store.apply_command(
        op(1, 1),
        &FieldCommand::DefineField {
            definition: simple_def(f, "Metric", ValueKind::Number),
            observed: BTreeSet::new(),
        },
    );
    store.apply_command(
        op(1, 2),
        &FieldCommand::DefineField {
            definition: simple_def(f, "Metric", ValueKind::Text),
            observed: BTreeSet::new(),
        },
    );
    store.apply_command(
        op(2, 1),
        &FieldCommand::BindField {
            binding: simple_binding(t, f, Cardinality::One, false, true),
            observed: BTreeSet::new(),
        },
    );

    let detailed = store.validate_field_detailed(&taxonomy, item, f);
    assert!(detailed.effective.schema_conflicts.iter().any(|c| matches!(
        c,
        SchemaConflictDetail::ConflictingDefinitions { origins, .. }
            if origins == &vec![op(1, 1), op(1, 2)]
    )));

    // Resolving with both observed origins clears the definition conflict.
    store.apply_command(
        op(3, 1),
        &FieldCommand::DefineField {
            definition: simple_def(f, "Metric", ValueKind::Number),
            observed: [op(1, 1), op(1, 2)].into(),
        },
    );
    assert!(
        store
            .validate_field_detailed(&taxonomy, item, f)
            .effective
            .schema_conflicts
            .is_empty()
    );
}

#[test]
fn url_and_file_hash_parsing_validates_syntax_and_preserves_original() {
    let url_def = simple_def(field_id(1, 0), "Homepage", ValueKind::Url);
    let ok_url = parse_stored_value(&url_def, "https://example.org/docs");
    assert_eq!(
        ok_url.typed,
        Some(Value::Url("https://example.org/docs".into()))
    );
    assert_eq!(ok_url.original.as_deref(), Some("https://example.org/docs"));

    let bad_url = parse_stored_value(&url_def, "ftp://example.org/file");
    assert_eq!(bad_url.typed, None);
    assert_eq!(bad_url.original.as_deref(), Some("ftp://example.org/file"));

    let hash_def = simple_def(field_id(2, 0), "Attachment", ValueKind::FileHash);
    let hex = "0123456789abcdef".repeat(4);
    let ok_hash = parse_stored_value(&hash_def, &hex);
    assert!(matches!(ok_hash.typed, Some(Value::FileHash(_))));

    let bad_hash = parse_stored_value(&hash_def, "not-a-sha256");
    assert_eq!(bad_hash.typed, None);
    assert_eq!(bad_hash.original.as_deref(), Some("not-a-sha256"));
}
