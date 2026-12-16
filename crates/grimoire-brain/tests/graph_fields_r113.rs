#![cfg(test)]
//! Round 113: CodeRabbit Major findings on fields (PR #250).

use std::collections::{BTreeMap, BTreeSet};

use grimoire_brain::graph::fields::{
    Cardinality, DiagnosticKind, EntryId, FieldBinding, FieldCommand, FieldDefinition, FieldStore,
    FieldValidation, Restrictions, SchemaConflictDetail, StaticTaxonomy, StoredValue, TaxonomyView,
    Value, ValueKind, WriteRejection,
};
use grimoire_brain::graph::taxonomy::TypeId;
use grimoire_brain::graph::{Creation, GraphOpId, Lifecycle, OperationId};
use grimoire_brain::model::{Change, Edit, FieldId, Model, NodeId, OpId, Place};
use grimoire_brain::schema::{FieldKind, FieldSpec};

fn op(clock: u64, device: u64) -> OperationId {
    OperationId::Graph(GraphOpId { clock, device })
}

fn creation(clock: u64, device: u64, slot: u32) -> Creation {
    Creation {
        operation: GraphOpId { clock, device },
        slot,
    }
}

fn node(clock: u64) -> NodeId {
    NodeId::Note(OpId { clock, device: 1 })
}

fn opid(clock: u64, device: u64) -> OpId {
    OpId { clock, device }
}

fn definition(id: FieldId, name: &str, kind: ValueKind) -> FieldDefinition {
    FieldDefinition {
        id,
        name: name.into(),
        kind,
        restrictions: Restrictions::default(),
        choices: Vec::new(),
        lifecycle: Lifecycle::Live,
    }
}

fn binding(owner: TypeId, field: FieldId) -> FieldBinding {
    FieldBinding {
        owner,
        field,
        cardinality: Cardinality::Many,
        essential: false,
        shown: true,
        restrictions: Restrictions::default(),
    }
}

/// 4906658475: two devices redefine the same v1 field concurrently. The lift
/// must keep both definitions so the validator shows the conflict.
#[test]
fn concurrent_v1_field_definitions_stay_a_visible_conflict_after_the_lift() {
    let tag = NodeId::Note(opid(1, 1));
    let item = NodeId::Note(opid(3, 1));
    let field = FieldId::Custom(opid(100, 1));
    let spec = |name: &str, kind| FieldSpec {
        name: name.into(),
        kind,
        required: false,
    };
    let mut model = Model::default();
    for edit in [
        Edit {
            id: opid(1, 1),
            dependencies: BTreeSet::new(),
            change: Change::Create {
                node: tag,
                place: Place::default(),
            },
        },
        Edit {
            id: opid(2, 1),
            dependencies: [opid(1, 1)].into(),
            change: Change::DefineField {
                tag,
                field,
                spec: spec("Year", FieldKind::Number),
            },
        },
        Edit {
            id: opid(3, 1),
            dependencies: [opid(2, 1)].into(),
            change: Change::Create {
                node: item,
                place: Place::default(),
            },
        },
        Edit {
            id: opid(4, 1),
            dependencies: [opid(3, 1)].into(),
            change: Change::SetTag {
                node: item,
                tag,
                present: true,
            },
        },
        // Two devices, neither seeing the other, redefine the field.
        Edit {
            id: opid(5, 1),
            dependencies: [opid(4, 1)].into(),
            change: Change::DefineField {
                tag,
                field,
                spec: spec("Year", FieldKind::Date),
            },
        },
        Edit {
            id: opid(5, 2),
            dependencies: [opid(4, 1)].into(),
            change: Change::DefineField {
                tag,
                field,
                spec: spec("Era", FieldKind::Text),
            },
        },
    ] {
        model.insert(edit).unwrap();
    }
    let lift = model.snapshot().lift_legacy();
    let owner = TypeId::LegacyCompanion(tag);
    assert_eq!(lift.fields[&(owner, field)].versions.len(), 2);

    let store = FieldStore::from_legacy_lift(&lift);
    let mut taxonomy = StaticTaxonomy::default();
    taxonomy.set_effective_types(item, [owner]);

    let effective = store.effective_field(&taxonomy, item, field);
    let conflict = effective
        .schema_conflicts
        .iter()
        .find_map(|conflict| match conflict {
            SchemaConflictDetail::ConflictingDefinitions { origins, .. } => Some(origins.clone()),
            _ => None,
        })
        .expect("the two v1 definitions conflict");
    assert_eq!(
        conflict,
        vec![
            OperationId::Legacy(opid(5, 1)),
            OperationId::Legacy(opid(5, 2))
        ]
    );
    // Same `required`: the bindings agree, so no binding conflict is invented.
    assert!(
        !effective
            .schema_conflicts
            .iter()
            .any(|c| matches!(c, SchemaConflictDetail::ConflictingBindingVersions { .. }))
    );

    // The writer can resolve it by observing both lifted origins.
    let mut resolved = store.clone();
    resolved.apply_command(
        op(10, 1),
        &FieldCommand::DefineField {
            definition: definition(field, "Year", ValueKind::Date),
            observed: conflict.iter().copied().collect(),
        },
    );
    assert!(
        resolved
            .effective_field(&taxonomy, item, field)
            .schema_conflicts
            .is_empty()
    );
}

/// 4906658489: an entry ID that belongs to item A must not be written through
/// item B.
#[test]
fn an_entry_id_from_another_item_or_field_is_rejected() {
    let ty = TypeId::Item(node(1));
    let field = FieldId::Graph(creation(2, 1, 0));
    let other_field = FieldId::Graph(creation(2, 1, 1));
    let item_a = node(5);
    let item_b = node(6);
    let mut taxonomy = StaticTaxonomy::default();
    taxonomy.set_effective_types(item_a, [ty]);
    taxonomy.set_effective_types(item_b, [ty]);
    let mut store = FieldStore::new();
    for (clock, f) in [(2, field), (3, other_field)] {
        store.apply_command(
            op(clock, 1),
            &FieldCommand::DefineField {
                definition: definition(f, &format!("F{clock}"), ValueKind::Text),
                observed: BTreeSet::new(),
            },
        );
        store.apply_command(
            op(clock + 10, 1),
            &FieldCommand::BindField {
                binding: binding(ty, f),
                observed: BTreeSet::new(),
            },
        );
    }
    let entry = EntryId::Created(creation(20, 1, 0));
    store
        .set_checked_value(
            &taxonomy,
            op(20, 1),
            entry,
            item_a,
            field,
            Value::Text("A".into()),
            None,
            BTreeSet::new(),
        )
        .unwrap();
    let before = store.clone();

    let wrong_item = store.set_checked_value(
        &taxonomy,
        op(21, 1),
        entry,
        item_b,
        field,
        Value::Text("B".into()),
        None,
        [op(20, 1)].into(),
    );
    assert_eq!(wrong_item, Err(WriteRejection::EntryMismatch(entry)));
    let wrong_field = store.set_checked_value(
        &taxonomy,
        op(22, 1),
        entry,
        item_a,
        other_field,
        Value::Text("B".into()),
        None,
        [op(20, 1)].into(),
    );
    assert_eq!(wrong_field, Err(WriteRejection::EntryMismatch(entry)));
    assert_eq!(store, before, "nothing is written on rejection");

    // A legacy ID names its own pair, even before the entry exists.
    let legacy = EntryId::Legacy {
        item: item_a,
        field,
    };
    assert_eq!(
        store.set_checked_value(
            &taxonomy,
            op(23, 1),
            legacy,
            item_b,
            field,
            Value::Text("B".into()),
            None,
            BTreeSet::new(),
        ),
        Err(WriteRejection::EntryMismatch(legacy))
    );

    // New IDs and edits to the right entry still work.
    store
        .set_checked_value(
            &taxonomy,
            op(24, 1),
            entry,
            item_a,
            field,
            Value::Text("A2".into()),
            None,
            [op(20, 1)].into(),
        )
        .unwrap();
    store
        .set_checked_value(
            &taxonomy,
            op(25, 1),
            EntryId::Created(creation(25, 1, 0)),
            item_b,
            field,
            Value::Text("B".into()),
            None,
            BTreeSet::new(),
        )
        .unwrap();
    store
        .set_checked_value(
            &taxonomy,
            op(26, 1),
            legacy,
            item_a,
            field,
            Value::Text("legacy".into()),
            None,
            BTreeSet::new(),
        )
        .unwrap();
}

/// A view that reports memberships without filtering retired types, as the
/// replay adapter does.
struct UnfilteredTaxonomy {
    types: BTreeMap<NodeId, BTreeSet<TypeId>>,
    retired: BTreeSet<TypeId>,
}

impl TaxonomyView for UnfilteredTaxonomy {
    fn effective_types(&self, item: NodeId) -> BTreeSet<TypeId> {
        self.types.get(&item).cloned().unwrap_or_default()
    }
    fn is_type_live(&self, ty: TypeId) -> bool {
        !self.retired.contains(&ty)
    }
    fn is_item_live(&self, _item: NodeId) -> bool {
        true
    }
}

/// 4906658493: a link allowing retired type A or live type B must not accept
/// a target that belongs only to A, on the write path or on validation.
#[test]
fn retired_types_do_not_satisfy_link_restrictions() {
    let owner = TypeId::Item(node(1));
    let retired = TypeId::Item(node(2));
    let live = TypeId::Item(node(3));
    let item = node(10);
    let only_retired = node(11);
    let only_live = node(12);
    let field = FieldId::Graph(creation(4, 1, 0));
    let taxonomy = UnfilteredTaxonomy {
        types: [
            (item, [owner].into()),
            (only_retired, [retired].into()),
            (only_live, [live].into()),
        ]
        .into(),
        retired: [retired].into(),
    };
    let mut store = FieldStore::new();
    let mut def = definition(field, "About", ValueKind::Link);
    def.restrictions.target_types = Some([retired, live].into());
    store.apply_command(
        op(4, 1),
        &FieldCommand::DefineField {
            definition: def,
            observed: BTreeSet::new(),
        },
    );
    store.apply_command(
        op(5, 1),
        &FieldCommand::BindField {
            binding: binding(owner, field),
            observed: BTreeSet::new(),
        },
    );

    assert_eq!(
        store.set_checked_value(
            &taxonomy,
            op(6, 1),
            EntryId::Created(creation(6, 1, 0)),
            item,
            field,
            Value::Link(only_retired),
            None,
            BTreeSet::new(),
        ),
        Err(WriteRejection::InvalidTarget(only_retired))
    );
    store
        .set_checked_value(
            &taxonomy,
            op(7, 1),
            EntryId::Created(creation(7, 1, 0)),
            item,
            field,
            Value::Link(only_live),
            None,
            BTreeSet::new(),
        )
        .unwrap();

    // A stored value that points at a retired-only target is flagged.
    let stale = EntryId::Created(creation(8, 1, 0));
    store.apply_command(
        op(8, 1),
        &FieldCommand::SetEntry {
            id: stale,
            item,
            field,
            value: Some(StoredValue {
                typed: Some(Value::Link(only_retired)),
                original: None,
            }),
            observed: BTreeSet::new(),
        },
    );
    let validation = store
        .validator(&taxonomy)
        .validate_field(item, field)
        .unwrap();
    assert!(
        validation
            .diagnostics
            .iter()
            .any(|d| d.entry == Some(stale) && d.kind == DiagnosticKind::InvalidTarget)
    );
    assert_eq!(validation.agreed, vec![Value::Link(only_live)]);
}

/// 4906658479: one writer redefines a Choice field as Text while another,
/// who saw only the Choice definition, adds a choice. The added choice must
/// stay on the Choice definition, and the Text redefinition must stay a
/// separate alternative without the choice.
#[test]
fn a_schema_edit_builds_on_the_definition_its_writer_observed() {
    use grimoire_brain::graph::fields::{Choice, ChoiceId};
    let field = FieldId::Custom(opid(10, 1));
    let base = definition(field, "Status", ValueKind::Choice);
    let mut store = FieldStore::new();
    store.apply_command(
        op(1, 1),
        &FieldCommand::DefineField {
            definition: base.clone(),
            observed: BTreeSet::new(),
        },
    );
    let text = FieldDefinition {
        kind: ValueKind::Text,
        ..base.clone()
    };
    store.apply_command(
        op(2, 2),
        &FieldCommand::DefineField {
            definition: text.clone(),
            observed: BTreeSet::from([op(1, 1)]),
        },
    );
    let choice = Choice {
        id: ChoiceId::Created(creation(3, 3, 0)),
        label: "Open".into(),
        lifecycle: Lifecycle::Live,
    };
    store.apply_command(
        op(3, 3),
        &FieldCommand::AddChoice {
            field,
            choice: choice.clone(),
            observed: BTreeSet::from([op(1, 1)]),
        },
    );

    let versions: BTreeMap<OperationId, FieldDefinition> = store
        .definition_versions(field)
        .into_iter()
        .map(|version| (version.origin, version.value))
        .collect();
    let with_choice = FieldDefinition {
        choices: vec![choice],
        ..base
    };
    assert_eq!(
        versions,
        BTreeMap::from([(op(2, 2), text), (op(3, 3), with_choice)]),
        "the choice was copied onto the concurrent Text definition"
    );
}
