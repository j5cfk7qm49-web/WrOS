#![cfg(test)]
//! Round 125: two field-history review findings on PR #250.

use std::collections::BTreeSet;

use grimoire_brain::graph::fields::{
    Cardinality, FieldBinding, FieldCommand, FieldStore, Restrictions, SchemaConflictDetail,
    StaticTaxonomy,
};
use grimoire_brain::graph::taxonomy::TypeId;
use grimoire_brain::graph::{GraphOpId, OperationId};
use grimoire_brain::model::{Change, Edit, FieldId, Model, NodeId, OpId, Place};
use grimoire_brain::schema::{FieldKind, FieldSpec};

fn op(clock: u64, device: u64) -> OperationId {
    OperationId::Graph(GraphOpId { clock, device })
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
