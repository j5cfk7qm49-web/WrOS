use std::collections::{BTreeMap, BTreeSet};

use crate::graph::fields::{
    Cardinality, Choice, ChoiceId, EntryId, FieldBinding, FieldCommand, FieldDefinition,
    FieldEntry, Restrictions, StoredValue, TaxonomyView, Value, ValueKind,
};
use crate::graph::items::Item;
use crate::graph::publication::{Command, Domain, ENVELOPE_VERSION, GraphError, History};
use crate::graph::query::{CancelHandle, SavedDefinition};
use crate::graph::step::{StepStatus, UNBOUNDED, run_to_completion};
use crate::graph::taxonomy::{
    Relation, RelationId, TaxonomyCommand, TaxonomyReplay, TaxonomyState, TypeId,
};
use crate::graph::{Creation, GraphOpId, LibraryId, Lifecycle, OperationId, Version};
use crate::model::legacy::{LegacyField, LegacyLift, field_definition as legacy_field_definition};
use crate::model::{Builtin, FieldId, NodeId, OpId};
use crate::schema::{FieldKind, FieldSpec, SavedQuery};

use super::*;

/// Verbatim pre-change reference copy of `FieldStore::from_legacy_lift`.
fn from_legacy_lift_reference(lift: &LegacyLift) -> FieldStore {
    let mut store = FieldStore::new();
    for (&id, item) in &lift.items {
        store.item_texts.insert(id, item.body.clone());
    }
    for (&(owner, field), legacy_field) in &lift.fields {
        let lifecycle = legacy_field.definition.lifecycle;
        let history = store.definition_history.entry(field).or_default();
        for version in &legacy_field.history {
            history.insert(
                version.origin,
                legacy_field_definition(field, &version.value, lifecycle),
            );
        }
        if legacy_field.versions.is_empty() {
            let origin = OperationId::Legacy(OpId {
                clock: 0,
                device: 0,
            });
            store.definitions.entry(field).or_default().seed([Version {
                origin,
                value: legacy_field.definition.clone(),
            }]);
            store
                .bindings
                .entry((owner, field))
                .or_default()
                .seed([Version {
                    origin,
                    value: Some(legacy_field.binding.clone()),
                }]);
            continue;
        }
        let lifted: Vec<(OperationId, FieldDefinition, FieldBinding)> = legacy_field
            .versions
            .iter()
            .map(|version| {
                let binding = FieldBinding {
                    essential: version.value.required,
                    ..legacy_field.binding.clone()
                };
                (
                    version.origin,
                    legacy_field_definition(field, &version.value, lifecycle),
                    binding,
                )
            })
            .collect();
        store
            .definitions
            .entry(field)
            .or_default()
            .seed(lifted.iter().map(|(origin, definition, _)| Version {
                origin: *origin,
                value: definition.clone(),
            }));
        store
            .bindings
            .entry((owner, field))
            .or_default()
            .seed(lifted.iter().map(|(origin, _, binding)| Version {
                origin: *origin,
                value: Some(binding.clone()),
            }));
    }
    for (&entry_id, entry) in &lift.entries {
        let mut register = MultiValueRegister::new();
        register.seed(entry.versions.clone());
        store.entries.insert(
            entry_id,
            EntryRecord {
                id: entry_id,
                item: entry.item,
                field: entry.field,
                register,
            },
        );
        store
            .entries_by_item_field
            .entry(entry.item)
            .or_default()
            .entry(entry.field)
            .or_default()
            .insert(entry_id);
    }
    for (&node, versions) in &lift.queries {
        if let Some(Some(query)) = versions.iter().max_by_key(|v| v.origin).map(|v| &v.value) {
            store.saved_queries.insert(node, query.clone());
        }
    }
    for (&field, register) in &store.definitions {
        let history = store.definition_history.entry(field).or_default();
        for version in register.to_versions() {
            history.insert(version.origin, version.value);
        }
    }
    store
}

/// Verbatim pre-change reference copy of `facts.rs::replay_fields`.
fn field_replay_reference(
    lift: &LegacyLift,
    history: &History,
) -> Result<(FieldStore, BTreeSet<FieldId>, BTreeSet<EntryId>), GraphError> {
    let mut fields = from_legacy_lift_reference(lift);
    let mut field_ids = BTreeSet::new();
    let mut entry_ids = BTreeSet::new();

    for &(_owner, field) in lift.fields.keys() {
        field_ids.insert(field);
    }
    for &entry_id in lift.entries.keys() {
        entry_ids.insert(entry_id);
    }

    for (&cmd_id, command) in &history.commands {
        if history.graph_pending.contains(&cmd_id) {
            continue;
        }
        let origin = OperationId::Graph(cmd_id);
        for subchange in &command.changes {
            if subchange.domain != Domain::Fields {
                continue;
            }
            let decoded = FieldCommand::decode(subchange)?;
            match &decoded {
                FieldCommand::DefineField { definition, .. } => {
                    field_ids.insert(definition.id);
                }
                FieldCommand::RetireField { field, .. }
                | FieldCommand::AddChoice { field, .. }
                | FieldCommand::RetireChoice { field, .. } => {
                    field_ids.insert(*field);
                }
                FieldCommand::BindField { binding, .. } => {
                    field_ids.insert(binding.field);
                }
                FieldCommand::UnbindField { field, .. } => {
                    field_ids.insert(*field);
                }
                FieldCommand::SetEntry { id, field, .. } => {
                    field_ids.insert(*field);
                    entry_ids.insert(*id);
                }
            }
            fields.apply_command(origin, &decoded);
        }
    }

    Ok((fields, field_ids, entry_ids))
}

struct TestTaxonomyView<'a> {
    taxonomy: &'a TaxonomyState,
    live_items: BTreeSet<NodeId>,
}

impl TaxonomyView for TestTaxonomyView<'_> {
    fn effective_types(&self, item: NodeId) -> BTreeSet<TypeId> {
        self.taxonomy.effective_types(item).into_iter().collect()
    }

    fn is_type_live(&self, ty: TypeId) -> bool {
        self.taxonomy
            .type_definition(ty)
            .is_some_and(|def| def.lifecycle == Lifecycle::Live)
    }

    fn is_item_live(&self, item: NodeId) -> bool {
        self.live_items.contains(&item)
    }
}

fn op(clock: u64, device: u64) -> OpId {
    OpId { clock, device }
}

fn gop(clock: u64, device: u64) -> GraphOpId {
    GraphOpId { clock, device }
}

fn field_cmd(
    library: LibraryId,
    id: GraphOpId,
    deps: &[OperationId],
    cmds: &[FieldCommand],
) -> Command {
    Command {
        version: ENVELOPE_VERSION,
        library,
        id,
        dependencies: deps.iter().copied().collect(),
        changes: cmds
            .iter()
            .map(|c| c.encode().expect("encode field command"))
            .collect(),
        legacy: Vec::new(),
    }
}

/// Rich fields fixture exercising:
/// - LegacyLift items, built-in + concurrent-versioned legacy fields (with history),
///   legacy entries, and saved queries
/// - Taxonomy with inherited types (child -> parent), retired type, and multiple items
/// - Ready graph FieldCommands: DefineField, AddChoice, RetireChoice, RetireField
///   (with stored entries remaining on retired field/choice), BindField, UnbindField,
///   SetEntry (valid, retired choice, link target requiring type check, concurrent conflict)
/// - Pending graph FieldCommand (must be skipped)
fn rich_fields_fixture() -> (
    LegacyLift,
    History,
    TaxonomyState,
    Vec<NodeId>,
    BTreeSet<NodeId>,
) {
    let lib = LibraryId(99);

    let item1 = NodeId::Note(op(1, 1));
    let item2 = NodeId::Note(op(2, 1));
    let item3 = NodeId::Note(op(3, 1));
    let item_deleted = NodeId::Note(op(4, 1));
    let query_node_1 = NodeId::Note(op(5, 1));
    let query_node_2 = NodeId::Note(op(6, 1));

    let ty_parent = TypeId::LegacyCompanion(NodeId::Builtin(Builtin::Book));
    let ty_child = TypeId::Item(NodeId::Note(op(7, 1)));
    let ty_target = TypeId::Item(NodeId::Note(op(8, 1)));
    let ty_retired = TypeId::Item(NodeId::Note(op(9, 1)));

    let f_builtin = FieldId::Builtin {
        tag: Builtin::Book,
        slot: 0,
    };
    let f_legacy_custom = FieldId::Custom(op(10, 1));
    let f_status = FieldId::Graph(Creation {
        operation: gop(20, 1),
        slot: 0,
    });
    let f_retired = FieldId::Graph(Creation {
        operation: gop(20, 1),
        slot: 1,
    });
    let f_link = FieldId::Graph(Creation {
        operation: gop(21, 1),
        slot: 0,
    });

    let mut lift = LegacyLift::default();
    for (id, body) in [
        (item1, "first item"),
        (item2, "second item"),
        (item3, "target item"),
    ] {
        lift.items.insert(
            id,
            Item {
                id,
                lifecycle: Lifecycle::Live,
                body: body.into(),
                tokens: Vec::new(),
            },
        );
    }

    // Built-in legacy field (versions empty).
    lift.fields.insert(
        (ty_parent, f_builtin),
        LegacyField {
            definition: FieldDefinition {
                id: f_builtin,
                name: "Author".into(),
                kind: ValueKind::Text,
                restrictions: Restrictions::default(),
                choices: Vec::new(),
                lifecycle: Lifecycle::Live,
            },
            binding: FieldBinding {
                owner: ty_parent,
                field: f_builtin,
                cardinality: Cardinality::One,
                essential: false,
                shown: true,
                restrictions: Restrictions::default(),
            },
            versions: Vec::new(),
            history: Vec::new(),
        },
    );

    // Custom legacy field with history + two concurrent v1 specs.
    let spec_v1 = FieldSpec {
        name: "Year".into(),
        kind: FieldKind::Text,
        required: false,
    };
    let spec_v2a = FieldSpec {
        name: "Year".into(),
        kind: FieldKind::Number,
        required: true,
    };
    let spec_v2b = FieldSpec {
        name: "Published".into(),
        kind: FieldKind::Number,
        required: false,
    };
    lift.fields.insert(
        (ty_parent, f_legacy_custom),
        LegacyField {
            definition: legacy_field_definition(f_legacy_custom, &spec_v2b, Lifecycle::Live),
            binding: FieldBinding {
                owner: ty_parent,
                field: f_legacy_custom,
                cardinality: Cardinality::One,
                essential: false,
                shown: true,
                restrictions: Restrictions::default(),
            },
            versions: vec![
                Version {
                    origin: OperationId::Legacy(op(11, 1)),
                    value: spec_v2a.clone(),
                },
                Version {
                    origin: OperationId::Legacy(op(11, 2)),
                    value: spec_v2b.clone(),
                },
            ],
            history: vec![
                Version {
                    origin: OperationId::Legacy(op(10, 1)),
                    value: spec_v1,
                },
                Version {
                    origin: OperationId::Legacy(op(11, 1)),
                    value: spec_v2a,
                },
                Version {
                    origin: OperationId::Legacy(op(11, 2)),
                    value: spec_v2b,
                },
            ],
        },
    );

    // Two legacy entries.
    let leg_e1 = EntryId::Legacy {
        item: item1,
        field: f_builtin,
    };
    let leg_e2 = EntryId::Legacy {
        item: item2,
        field: f_builtin,
    };
    lift.entries.insert(
        leg_e1,
        FieldEntry {
            id: leg_e1,
            item: item1,
            field: f_builtin,
            versions: vec![Version {
                origin: OperationId::Legacy(op(12, 1)),
                value: Some(StoredValue {
                    typed: Some(Value::Text("Le Guin".into())),
                    original: None,
                }),
            }],
        },
    );
    lift.entries.insert(
        leg_e2,
        FieldEntry {
            id: leg_e2,
            item: item2,
            field: f_builtin,
            versions: vec![Version {
                origin: OperationId::Legacy(op(13, 1)),
                value: Some(StoredValue {
                    typed: Some(Value::Text("Borges".into())),
                    original: None,
                }),
            }],
        },
    );

    // Two saved queries.
    lift.queries.insert(
        query_node_1,
        vec![Version {
            origin: OperationId::Legacy(op(14, 1)),
            value: Some(SavedDefinition::from(SavedQuery::Text("draft".into()))),
        }],
    );
    lift.queries.insert(
        query_node_2,
        vec![Version {
            origin: OperationId::Legacy(op(15, 1)),
            value: Some(SavedDefinition::from(SavedQuery::Tagged(NodeId::Builtin(
                Builtin::Book,
            )))),
        }],
    );

    // Taxonomy state: ty_child extends ty_parent; ty_target is live; ty_retired is retired.
    let mut taxonomy = TaxonomyState::new();
    let tax_op = OperationId::Graph(gop(19, 1));
    for ty in [ty_parent, ty_child, ty_target] {
        taxonomy
            .apply_taxonomy(
                tax_op,
                &TaxonomyCommand::DefineType {
                    id: ty,
                    observed: BTreeSet::new(),
                },
            )
            .unwrap();
    }
    taxonomy
        .apply_taxonomy(
            tax_op,
            &TaxonomyCommand::RetireType {
                id: ty_retired,
                observed: BTreeSet::new(),
            },
        )
        .unwrap();
    let rels = [
        (
            0,
            Relation::TypeExtension {
                child: ty_child,
                parent: ty_parent,
            },
        ),
        (
            1,
            Relation::TypeMembership {
                item: item1,
                member_of: ty_child,
            },
        ),
        (
            2,
            Relation::TypeMembership {
                item: item2,
                member_of: ty_parent,
            },
        ),
        (
            3,
            Relation::TypeMembership {
                item: item2,
                member_of: ty_retired,
            },
        ),
        (
            4,
            Relation::TypeMembership {
                item: item3,
                member_of: ty_target,
            },
        ),
    ];
    for (slot, relation) in rels {
        taxonomy
            .apply_taxonomy(
                tax_op,
                &TaxonomyCommand::AddAssignment {
                    id: RelationId::Created(Creation {
                        operation: gop(19, 1),
                        slot,
                    }),
                    relation,
                    observed: BTreeSet::new(),
                },
            )
            .unwrap();
    }

    // Graph field commands:
    let choice_open = ChoiceId::Created(Creation {
        operation: gop(20, 1),
        slot: 10,
    });
    let choice_done = ChoiceId::Created(Creation {
        operation: gop(21, 1),
        slot: 11,
    });
    let choice_legacy = ChoiceId::Created(Creation {
        operation: gop(20, 1),
        slot: 12,
    });

    let g1 = gop(20, 1);
    let c1 = field_cmd(
        lib,
        g1,
        &[],
        &[
            FieldCommand::DefineField {
                definition: FieldDefinition {
                    id: f_status,
                    name: "Status".into(),
                    kind: ValueKind::Choice,
                    restrictions: Restrictions::default(),
                    choices: vec![
                        Choice {
                            id: choice_open.clone(),
                            label: "Open".into(),
                            lifecycle: Lifecycle::Live,
                        },
                        Choice {
                            id: choice_legacy.clone(),
                            label: "Legacy".into(),
                            lifecycle: Lifecycle::Live,
                        },
                    ],
                    lifecycle: Lifecycle::Live,
                },
                observed: BTreeSet::new(),
            },
            FieldCommand::DefineField {
                definition: FieldDefinition {
                    id: f_retired,
                    name: "OldNotes".into(),
                    kind: ValueKind::Text,
                    restrictions: Restrictions::default(),
                    choices: Vec::new(),
                    lifecycle: Lifecycle::Live,
                },
                observed: BTreeSet::new(),
            },
            FieldCommand::BindField {
                binding: FieldBinding {
                    owner: ty_parent,
                    field: f_status,
                    cardinality: Cardinality::One,
                    essential: true,
                    shown: true,
                    restrictions: Restrictions::default(),
                },
                observed: BTreeSet::new(),
            },
            FieldCommand::BindField {
                binding: FieldBinding {
                    owner: ty_child,
                    field: f_retired,
                    cardinality: Cardinality::One,
                    essential: false,
                    shown: true,
                    restrictions: Restrictions::default(),
                },
                observed: BTreeSet::new(),
            },
        ],
    );

    let g2 = gop(21, 1);
    let c2 = field_cmd(
        lib,
        g2,
        &[OperationId::Graph(g1)],
        &[
            FieldCommand::DefineField {
                definition: FieldDefinition {
                    id: f_link,
                    name: "Ref".into(),
                    kind: ValueKind::Link,
                    restrictions: Restrictions {
                        permitted: None,
                        target_types: Some(BTreeSet::from([ty_target])),
                    },
                    choices: Vec::new(),
                    lifecycle: Lifecycle::Live,
                },
                observed: BTreeSet::new(),
            },
            FieldCommand::BindField {
                binding: FieldBinding {
                    owner: ty_child,
                    field: f_link,
                    cardinality: Cardinality::Many,
                    essential: false,
                    shown: true,
                    restrictions: Restrictions::default(),
                },
                observed: BTreeSet::new(),
            },
            FieldCommand::AddChoice {
                field: f_status,
                choice: Choice {
                    id: choice_done.clone(),
                    label: "Done".into(),
                    lifecycle: Lifecycle::Live,
                },
                observed: BTreeSet::from([OperationId::Graph(g1)]),
            },
        ],
    );

    // Retire a choice and retire f_retired, while keeping stored entries on both.
    let g3 = gop(22, 1);
    let e_status_1 = EntryId::Created(Creation {
        operation: g3,
        slot: 0,
    });
    let e_retired_1 = EntryId::Created(Creation {
        operation: g3,
        slot: 1,
    });
    let e_link_1 = EntryId::Created(Creation {
        operation: g3,
        slot: 2,
    });
    let e_link_2 = EntryId::Created(Creation {
        operation: g3,
        slot: 3,
    });
    let c3 = field_cmd(
        lib,
        g3,
        &[OperationId::Graph(g2)],
        &[
            FieldCommand::RetireChoice {
                field: f_status,
                choice: choice_legacy.clone(),
                observed: BTreeSet::from([OperationId::Graph(g2)]),
            },
            FieldCommand::RetireField {
                field: f_retired,
                observed: BTreeSet::from([OperationId::Graph(g1)]),
            },
            FieldCommand::SetEntry {
                id: e_status_1,
                item: item1,
                field: f_status,
                value: Some(StoredValue {
                    typed: Some(Value::Choice(choice_legacy)),
                    original: None,
                }),
                observed: BTreeSet::new(),
            },
            FieldCommand::SetEntry {
                id: e_retired_1,
                item: item1,
                field: f_retired,
                value: Some(StoredValue {
                    typed: Some(Value::Text("preserved".into())),
                    original: None,
                }),
                observed: BTreeSet::new(),
            },
            FieldCommand::SetEntry {
                id: e_link_1,
                item: item1,
                field: f_link,
                value: Some(StoredValue {
                    typed: Some(Value::Link(item3)),
                    original: None,
                }),
                observed: BTreeSet::new(),
            },
            FieldCommand::SetEntry {
                id: e_link_2,
                item: item1,
                field: f_link,
                value: Some(StoredValue {
                    typed: Some(Value::Link(item_deleted)),
                    original: None,
                }),
                observed: BTreeSet::new(),
            },
        ],
    );

    // Concurrent entry conflict on item2 for f_status.
    let g4 = gop(23, 1);
    let e_status_2 = EntryId::Created(Creation {
        operation: g4,
        slot: 0,
    });
    let c4 = field_cmd(
        lib,
        g4,
        &[OperationId::Graph(g3)],
        &[FieldCommand::SetEntry {
            id: e_status_2,
            item: item2,
            field: f_status,
            value: Some(StoredValue {
                typed: Some(Value::Choice(choice_open)),
                original: None,
            }),
            observed: BTreeSet::new(),
        }],
    );
    let g5 = gop(23, 2);
    let c5 = field_cmd(
        lib,
        g5,
        &[OperationId::Graph(g3)],
        &[FieldCommand::SetEntry {
            id: e_status_2,
            item: item2,
            field: f_status,
            value: Some(StoredValue {
                typed: Some(Value::Choice(choice_done)),
                original: None,
            }),
            observed: BTreeSet::new(),
        }],
    );

    // Pending command (missing dependency gop(99, 9)): must be skipped.
    let g_pending = gop(100, 1);
    let c_pending = field_cmd(
        lib,
        g_pending,
        &[OperationId::Graph(gop(99, 9))],
        &[FieldCommand::UnbindField {
            owner: ty_parent,
            field: f_status,
            observed: BTreeSet::new(),
        }],
    );

    let commands: BTreeMap<GraphOpId, Command> = [c1, c2, c3, c4, c5, c_pending]
        .into_iter()
        .map(|c| (c.id, c))
        .collect();
    let history = History::new(BTreeMap::new(), commands).expect("build fields history");

    let all_items = vec![item1, item2, item3, item_deleted];
    let live_items = BTreeSet::from([item1, item2, item3]);
    (lift, history, taxonomy, all_items, live_items)
}

#[test]
fn field_stepper_and_indexed_reads_match_whole_replay() {
    let (lift, history, taxonomy, all_items, live_items) = rich_fields_fixture();
    let (expected_store, expected_field_ids, expected_entry_ids) =
        field_replay_reference(&lift, &history).expect("reference field replay");
    let view = TestTaxonomyView {
        taxonomy: &taxonomy,
        live_items,
    };

    let expected_reads: BTreeMap<NodeId, Vec<FieldRead>> = all_items
        .iter()
        .map(|&item| (item, expected_store.field_reads(&view, item)))
        .collect();

    for budget in [1, 2, 3, 7, 32, 128, UNBOUNDED] {
        let mut stepper = FieldReplayStepper::new();
        let cancel = CancelHandle::default();
        let output = run_to_completion(budget, &cancel, |b, c| {
            stepper.step(&lift, Some(&history), Some(&taxonomy), b, c)
        })
        .expect("field stepper");
        assert_eq!(
            output.store, expected_store,
            "FieldReplayStepper store diverged at budget={budget}"
        );
        assert_eq!(
            output.field_ids, expected_field_ids,
            "FieldReplayStepper field_ids diverged at budget={budget}"
        );
        assert_eq!(
            output.entry_ids, expected_entry_ids,
            "FieldReplayStepper entry_ids diverged at budget={budget}"
        );

        for &item in &all_items {
            let indexed = output
                .store
                .field_reads_indexed(&taxonomy, &view, &output.indexes, item);
            assert_eq!(
                indexed, expected_reads[&item],
                "field_reads_indexed diverged from field_reads for {item:?} at budget={budget}"
            );
        }
    }

    // Legacy-only wrapper must match the pre-change from_legacy_lift reference.
    assert_eq!(
        FieldStore::from_legacy_lift(&lift),
        from_legacy_lift_reference(&lift)
    );
}

#[test]
fn field_stepper_respects_budget_and_cancels_inside_every_substage() {
    let (lift, history, taxonomy, all_items, live_items) = rich_fields_fixture();
    let (expected_store, expected_field_ids, expected_entry_ids) =
        field_replay_reference(&lift, &history).expect("reference field replay");
    let view = TestTaxonomyView {
        taxonomy: &taxonomy,
        live_items,
    };

    let mut probe = FieldReplayStepper::new();
    let no_cancel = CancelHandle::default();
    let mut stage_steps: Vec<(&'static str, usize)> = Vec::new();
    let mut total_steps = 0usize;
    loop {
        let stage = probe.stage_name();
        match probe
            .step(&lift, Some(&history), Some(&taxonomy), 1, &no_cancel)
            .expect("probe step")
        {
            StepStatus::More { units } => {
                assert!(units <= 1, "step exceeded budget=1 in stage {stage}");
                stage_steps.push((stage, total_steps));
                total_steps += 1;
            }
            StepStatus::Done { value, units } => {
                assert!(units <= 1, "final step exceeded budget=1 in stage {stage}");
                stage_steps.push((stage, total_steps));
                assert_eq!(value.store, expected_store);
                assert_eq!(value.field_ids, expected_field_ids);
                assert_eq!(value.entry_ids, expected_entry_ids);
                break;
            }
        }
    }

    let expected_stages = [
        "SeedItems",
        "SeedFields",
        "SeedEntries",
        "SeedQueries",
        "BackfillDefinitionHistory",
        "ApplyCommands",
        "IndexDirectTypes",
        "IndexBindings",
        "IndexEntries",
    ];
    for stage_name in expected_stages {
        let indices: Vec<usize> = stage_steps
            .iter()
            .filter_map(|&(name, idx)| (name == stage_name).then_some(idx))
            .collect();
        assert!(
            indices.len() >= 2,
            "fixture must exercise at least 2 steps in {stage_name}, got {}",
            indices.len()
        );

        let sample_points = [indices[0], indices[indices.len() / 2]];
        for cancel_at in sample_points {
            let mut stepper = FieldReplayStepper::new();
            for _ in 0..cancel_at {
                match stepper
                    .step(&lift, Some(&history), Some(&taxonomy), 1, &no_cancel)
                    .expect("pre-cancel step")
                {
                    StepStatus::More { units } => assert!(units <= 1),
                    StepStatus::Done { .. } => panic!("finished before cancel point {cancel_at}"),
                }
            }
            assert_eq!(stepper.stage_name(), stage_name);

            let cancel = CancelHandle::default();
            cancel.cancel();
            match stepper
                .step(&lift, Some(&history), Some(&taxonomy), 7, &cancel)
                .expect("cancelled step must not return Err")
            {
                StepStatus::More { units } => {
                    assert!(units <= 1, "cancel in {stage_name} did {units} units (> 1)")
                }
                StepStatus::Done { .. } => {
                    panic!("cancelled step in {stage_name} returned Done")
                }
            }

            let resumed = run_to_completion(3, &no_cancel, |b, c| {
                stepper.step(&lift, Some(&history), Some(&taxonomy), b, c)
            })
            .expect("resume after cancel");
            assert_eq!(
                resumed.store, expected_store,
                "resumed FieldReplayStepper store diverged after cancel in {stage_name} at step {cancel_at}"
            );
            assert_eq!(resumed.field_ids, expected_field_ids);
            assert_eq!(resumed.entry_ids, expected_entry_ids);
            for &item in &all_items {
                assert_eq!(
                    resumed
                        .store
                        .field_reads_indexed(&taxonomy, &view, &resumed.indexes, item),
                    expected_store.field_reads(&view, item)
                );
            }
        }
    }
}
