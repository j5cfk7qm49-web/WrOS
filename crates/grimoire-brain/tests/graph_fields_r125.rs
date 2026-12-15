#![cfg(test)]
//! Round 125: two field-history review findings on PR #250.

use std::collections::{BTreeMap, BTreeSet};

use grimoire_brain::graph::fields::{
    Cardinality, Choice, ChoiceId, FieldBinding, FieldCommand, FieldDefinition, FieldStore,
    Restrictions, SchemaConflictDetail, StaticTaxonomy, Value, ValueKind,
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

fn opid(clock: u64, device: u64) -> OpId {
    OpId { clock, device }
}

fn v1_spec(name: &str, kind: FieldKind, required: bool) -> FieldSpec {
    FieldSpec {
        name: name.into(),
        kind,
        required,
    }
}

fn has_binding_conflict(conflicts: &[SchemaConflictDetail]) -> bool {
    conflicts
        .iter()
        .any(|c| matches!(c, SchemaConflictDetail::ConflictingBindingVersions { .. }))
}

/// 4906658475: two writers define the same field with the same binding
/// concurrently in v1. A graph `UnbindField` observing only one origin must
/// leave the binding intact without reporting a binding conflict before or
/// after; observing both origins removes the binding.
#[test]
fn concurrent_identical_v1_bindings_keep_all_origins_for_unbind() {
    let tag = NodeId::Note(opid(1, 1));
    let item = NodeId::Note(opid(3, 1));
    let field = FieldId::Custom(opid(100, 1));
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
                spec: v1_spec("Year", FieldKind::Number, false),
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
        // Two writers concurrently redefine the field with the same binding
        // (`required: false`).
        Edit {
            id: opid(5, 1),
            dependencies: [opid(4, 1)].into(),
            change: Change::DefineField {
                tag,
                field,
                spec: v1_spec("Year", FieldKind::Date, false),
            },
        },
        Edit {
            id: opid(5, 2),
            dependencies: [opid(4, 1)].into(),
            change: Change::DefineField {
                tag,
                field,
                spec: v1_spec("Era", FieldKind::Text, false),
            },
        },
    ] {
        model.insert(edit).unwrap();
    }

    let lift = model.snapshot().lift_legacy();
    let owner = TypeId::LegacyCompanion(tag);
    let expected_binding = FieldBinding {
        owner,
        field,
        cardinality: Cardinality::One,
        essential: false,
        shown: true,
        restrictions: Restrictions::default(),
    };
    let origin_a = OperationId::Legacy(opid(5, 1));
    let origin_b = OperationId::Legacy(opid(5, 2));

    let base_store = FieldStore::from_legacy_lift(&lift);
    let mut taxonomy = StaticTaxonomy::default();
    taxonomy.set_effective_types(item, [owner]);

    // Before unbind: binding is present and no binding conflict is reported.
    let before = base_store.effective_field(&taxonomy, item, field);
    assert_eq!(before.bindings, vec![expected_binding.clone()]);
    assert_eq!(before.sources, vec![owner]);
    assert!(!has_binding_conflict(&before.schema_conflicts));

    // Unbind observing only the highest origin (`origin_b`): the unseen
    // concurrent origin (`origin_a`) still binds the field, with no conflict.
    let mut unbind_highest = base_store.clone();
    unbind_highest.apply_command(
        op(10, 1),
        &FieldCommand::UnbindField {
            owner,
            field,
            observed: BTreeSet::from([origin_b]),
        },
    );
    let after_highest = unbind_highest.effective_field(&taxonomy, item, field);
    assert_eq!(
        after_highest.bindings,
        vec![expected_binding.clone()],
        "unbinding only the highest origin must not remove an unseen concurrent binding"
    );
    assert_eq!(after_highest.sources, vec![owner]);
    assert!(
        !has_binding_conflict(&after_highest.schema_conflicts),
        "remaining binding after partial unbind must not report a binding conflict"
    );

    // Unbind observing only the lower origin (`origin_a`): `origin_b` still
    // binds the field, with no conflict.
    let mut unbind_lower = base_store.clone();
    unbind_lower.apply_command(
        op(10, 2),
        &FieldCommand::UnbindField {
            owner,
            field,
            observed: BTreeSet::from([origin_a]),
        },
    );
    let after_lower = unbind_lower.effective_field(&taxonomy, item, field);
    assert_eq!(after_lower.bindings, vec![expected_binding]);
    assert_eq!(after_lower.sources, vec![owner]);
    assert!(!has_binding_conflict(&after_lower.schema_conflicts));

    // Unbind observing both origins removes the binding cleanly.
    let mut unbind_both = base_store;
    unbind_both.apply_command(
        op(11, 1),
        &FieldCommand::UnbindField {
            owner,
            field,
            observed: BTreeSet::from([origin_a, origin_b]),
        },
    );
    let after_both = unbind_both.effective_field(&taxonomy, item, field);
    assert!(
        after_both.bindings.is_empty(),
        "unbinding both origins must remove the binding"
    );
    assert!(after_both.sources.is_empty());
    assert!(!has_binding_conflict(&after_both.schema_conflicts));
}

/// 4906658479: v1 defines a Choice field, then v1 redefines it to Text, while
/// a graph `AddChoice` observed only the earlier v1 Choice definition.
/// Full replay must use the v1 Choice definition as `AddChoice`'s basis.
#[test]
fn v1_choice_redefined_to_text_keeps_choice_basis_for_add_choice() {
    let tag = NodeId::Note(opid(1, 1));
    let field = FieldId::Custom(opid(100, 1));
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
                spec: v1_spec("Status", FieldKind::Choice(vec!["Draft".into()]), false),
            },
        },
        Edit {
            id: opid(3, 1),
            dependencies: [opid(2, 1)].into(),
            change: Change::DefineField {
                tag,
                field,
                spec: v1_spec("Status", FieldKind::Text, false),
            },
        },
    ] {
        model.insert(edit).unwrap();
    }

    let lift = model.snapshot().lift_legacy();
    let mut store = FieldStore::from_legacy_lift(&lift);

    let added_choice = Choice {
        id: ChoiceId::Created(creation(3, 2, 0)),
        label: "Open".into(),
        lifecycle: Lifecycle::Live,
    };
    store.apply_command(
        op(3, 2),
        &FieldCommand::AddChoice {
            field,
            choice: added_choice.clone(),
            observed: BTreeSet::from([OperationId::Legacy(opid(2, 1))]),
        },
    );

    let versions: BTreeMap<OperationId, FieldDefinition> = store
        .definition_versions(field)
        .into_iter()
        .map(|version| (version.origin, version.value))
        .collect();

    let draft_choice = Choice {
        id: ChoiceId::Legacy {
            field,
            label: "Draft".into(),
        },
        label: "Draft".into(),
        lifecycle: Lifecycle::Live,
    };
    let expected_text = FieldDefinition {
        id: field,
        name: "Status".into(),
        kind: ValueKind::Text,
        restrictions: Restrictions::default(),
        choices: Vec::new(),
        lifecycle: Lifecycle::Live,
    };
    let expected_choice = FieldDefinition {
        id: field,
        name: "Status".into(),
        kind: ValueKind::Choice,
        restrictions: Restrictions {
            permitted: Some(BTreeSet::from([Value::Choice(draft_choice.id.clone())])),
            target_types: None,
        },
        choices: vec![draft_choice, added_choice],
        lifecycle: Lifecycle::Live,
    };

    assert_eq!(
        versions,
        BTreeMap::from([
            (OperationId::Legacy(opid(3, 1)), expected_text),
            (op(3, 2), expected_choice),
        ]),
        "AddChoice must build on the v1 Choice definition its writer observed, not the later v1 Text redefinition"
    );
}

/// 4906658479: two devices replay the same v1 Choice -> v1 Text redefinition
/// and concurrent graph `AddChoice` (plus a second graph edit) in different
/// arrival orders and converge to the exact same field state.
#[test]
fn two_devices_converge_when_v1_redefinition_races_with_graph_add_choice() {
    let tag = NodeId::Note(opid(1, 1));
    let item = NodeId::Note(opid(10, 1));
    let field = FieldId::Custom(opid(100, 1));
    let owner = TypeId::LegacyCompanion(tag);

    let create_tag = Edit {
        id: opid(1, 1),
        dependencies: BTreeSet::new(),
        change: Change::Create {
            node: tag,
            place: Place::default(),
        },
    };
    let define_choice = Edit {
        id: opid(2, 1),
        dependencies: [opid(1, 1)].into(),
        change: Change::DefineField {
            tag,
            field,
            spec: v1_spec("Status", FieldKind::Choice(vec!["Draft".into()]), false),
        },
    };
    let create_item = Edit {
        id: opid(10, 1),
        dependencies: [opid(2, 1)].into(),
        change: Change::Create {
            node: item,
            place: Place::default(),
        },
    };
    let tag_item = Edit {
        id: opid(11, 1),
        dependencies: [opid(10, 1)].into(),
        change: Change::SetTag {
            node: item,
            tag,
            present: true,
        },
    };
    let redefine_text = Edit {
        id: opid(12, 1),
        dependencies: [opid(2, 1)].into(),
        change: Change::DefineField {
            tag,
            field,
            spec: v1_spec("Status", FieldKind::Text, false),
        },
    };

    let open_choice = Choice {
        id: ChoiceId::Created(creation(12, 2, 0)),
        label: "Open".into(),
        lifecycle: Lifecycle::Live,
    };
    let add_choice = FieldCommand::AddChoice {
        field,
        choice: open_choice,
        observed: BTreeSet::from([OperationId::Legacy(opid(2, 1))]),
    };
    let retire_from_text = FieldCommand::RetireField {
        field,
        observed: BTreeSet::from([OperationId::Legacy(opid(12, 1))]),
    };

    let replay = |v1_edits: &[Edit], graph_cmds: &[(OperationId, &FieldCommand)]| -> FieldStore {
        let mut model = Model::default();
        for edit in v1_edits {
            model.insert(edit.clone()).unwrap();
        }
        let lift = model.snapshot().lift_legacy();
        let mut store = FieldStore::from_legacy_lift(&lift);
        for &(origin, cmd) in graph_cmds {
            store.apply_command(origin, cmd);
        }
        store
    };

    // Device 1 sees v1 edits in chronological order and graph commands as
    // (add_choice, retire_from_text).
    let device_1 = replay(
        &[
            create_tag.clone(),
            define_choice.clone(),
            create_item.clone(),
            tag_item.clone(),
            redefine_text.clone(),
        ],
        &[(op(12, 2), &add_choice), (op(13, 1), &retire_from_text)],
    );

    // Device 2 receives v1 edits in reverse order (sync arrival order) and
    // applies the concurrent graph commands in the opposite order.
    let device_2 = replay(
        &[
            redefine_text,
            tag_item,
            create_item,
            define_choice,
            create_tag,
        ],
        &[(op(13, 1), &retire_from_text), (op(12, 2), &add_choice)],
    );

    assert_eq!(device_1, device_2);
    assert_eq!(
        device_1.definition_versions(field),
        device_2.definition_versions(field)
    );

    let mut taxonomy = StaticTaxonomy::default();
    taxonomy.set_effective_types(item, [owner]);
    assert_eq!(
        device_1.effective_field(&taxonomy, item, field),
        device_2.effective_field(&taxonomy, item, field)
    );

    // Confirm the Choice branch kept its Choice kind and both choices, while
    // the retired branch came from the Text definition.
    let versions: BTreeMap<OperationId, FieldDefinition> = device_1
        .definition_versions(field)
        .into_iter()
        .map(|v| (v.origin, v.value))
        .collect();
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[&op(12, 2)].kind, ValueKind::Choice);
    assert_eq!(versions[&op(12, 2)].choices.len(), 2);
    assert_eq!(versions[&op(12, 2)].lifecycle, Lifecycle::Live);
    assert_eq!(versions[&op(13, 1)].kind, ValueKind::Text);
    assert!(versions[&op(13, 1)].choices.is_empty());
    assert_eq!(versions[&op(13, 1)].lifecycle, Lifecycle::Removed);
}
