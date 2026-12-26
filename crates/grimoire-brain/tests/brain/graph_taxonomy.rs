#![cfg(test)]

use std::collections::BTreeSet;

use grimoire_brain::graph::publication::{Command, Domain, ENVELOPE_VERSION, Subchange};
use grimoire_brain::graph::taxonomy::{
    CycleConflictReason, CycleGraphKind, Relation, RelationId, TAXONOMY_PAYLOAD_VERSION,
    TaxonomyCommand, TaxonomyError, TaxonomyReplay, TaxonomyState, TypeId,
};
use grimoire_brain::graph::{Creation, GraphOpId, LibraryId, Lifecycle, OperationId};
use grimoire_brain::loro_store::PagedLoroStore;
use grimoire_brain::model::{Change, Edit, FieldId, Model, NodeId, OpId, Place};
use grimoire_brain::schema::{FieldKind, FieldSpec};
use grimoire_brain::storage::Journal;

fn node(clock: u64) -> NodeId {
    NodeId::Note(OpId { clock, device: 1 })
}

fn graph_op(clock: u64, device: u64) -> OperationId {
    OperationId::Graph(GraphOpId { clock, device })
}

fn created_rel(clock: u64, device: u64, slot: u32) -> RelationId {
    RelationId::Created(Creation {
        operation: GraphOpId { clock, device },
        slot,
    })
}

fn replay_sequence(ops: &[(OperationId, TaxonomyCommand)]) -> TaxonomyState {
    let mut state = TaxonomyState::new();
    for (op, command) in ops {
        state.apply_taxonomy(*op, command).unwrap();
    }
    state
}

#[test]
fn multiple_types_and_inferred_ancestry() {
    let record = TypeId::Item(node(1));
    let interview = TypeId::Item(node(2));
    let source = TypeId::Item(node(3));
    let field_interview = TypeId::Item(node(4));
    let primary_source = TypeId::Item(node(5));
    let item = node(10);
    let plain_interview_item = node(11);

    let mut state = TaxonomyState::new();
    for (clock, ty) in [
        (1, record),
        (2, interview),
        (3, source),
        (4, field_interview),
        (5, primary_source),
    ] {
        state
            .apply_taxonomy(
                graph_op(clock, 1),
                &TaxonomyCommand::DefineType {
                    id: ty,
                    observed: BTreeSet::new(),
                },
            )
            .unwrap();
    }

    for (clock, child, parent) in [
        (6, interview, record),
        (7, field_interview, interview),
        (8, primary_source, source),
    ] {
        let cmd = TaxonomyCommand::AddAssignment {
            id: created_rel(clock, 1, 0),
            relation: Relation::TypeExtension { child, parent },
            observed: BTreeSet::new(),
        };
        state.validate_local(&cmd).unwrap();
        state.apply_taxonomy(graph_op(clock, 1), &cmd).unwrap();
    }

    for (clock, target, member_of) in [
        (9, item, field_interview),
        (10, item, primary_source),
        (11, plain_interview_item, interview),
    ] {
        state
            .apply_taxonomy(
                graph_op(clock, 1),
                &TaxonomyCommand::AddAssignment {
                    id: created_rel(clock, 1, 0),
                    relation: Relation::TypeMembership {
                        item: target,
                        member_of,
                    },
                    observed: BTreeSet::new(),
                },
            )
            .unwrap();
    }

    assert_eq!(
        state.direct_types(item),
        BTreeSet::from([field_interview, primary_source])
    );
    assert_eq!(
        state.effective_types(item),
        vec![record, interview, source, field_interview, primary_source]
    );
    assert_eq!(
        state.items_with_direct_type(interview),
        BTreeSet::from([plain_interview_item])
    );
    assert_eq!(
        state.items_with_effective_type(interview),
        BTreeSet::from([item, plain_interview_item])
    );
    assert_eq!(
        state.items_with_effective_type(record),
        BTreeSet::from([item, plain_interview_item])
    );
    assert_eq!(
        state.items_with_effective_type(source),
        BTreeSet::from([item])
    );
    assert!(state.type_cycle_conflicts().is_empty());
}

#[test]
fn diamond_inheritance_deduplicates_ancestors_and_tracks_routes() {
    let record = TypeId::Item(node(1));
    let interview = TypeId::Item(node(2));
    let source = TypeId::Item(node(3));
    let field_interview = TypeId::Item(node(4));
    let item = node(10);

    let mut state = TaxonomyState::new();
    let branch_source = created_rel(4, 1, 0);
    let edges = [
        (1, created_rel(1, 1, 0), interview, record),
        (2, created_rel(2, 1, 0), source, record),
        (3, created_rel(3, 1, 0), field_interview, interview),
        (4, branch_source, field_interview, source),
    ];
    for (clock, id, child, parent) in edges {
        let cmd = TaxonomyCommand::AddAssignment {
            id,
            relation: Relation::TypeExtension { child, parent },
            observed: BTreeSet::new(),
        };
        state.validate_local(&cmd).unwrap();
        state.apply_taxonomy(graph_op(clock, 1), &cmd).unwrap();
    }
    state
        .apply_taxonomy(
            graph_op(5, 1),
            &TaxonomyCommand::AddAssignment {
                id: created_rel(5, 1, 0),
                relation: Relation::TypeMembership {
                    item,
                    member_of: field_interview,
                },
                observed: BTreeSet::new(),
            },
        )
        .unwrap();

    assert!(state.type_cycle_conflicts().is_empty());
    assert_eq!(
        state.type_ancestors(field_interview),
        BTreeSet::from([record, interview, source])
    );
    assert_eq!(
        state.effective_types(item),
        vec![record, interview, source, field_interview]
    );
    assert_eq!(
        state.type_inheritance_routes(field_interview, record),
        vec![
            vec![field_interview, interview, record],
            vec![field_interview, source, record],
        ]
    );

    // Removing one diamond branch preserves ancestry through the surviving route.
    let observed = state.observed_additions(branch_source);
    state
        .apply_taxonomy(
            graph_op(6, 1),
            &TaxonomyCommand::RemoveAssignment {
                id: branch_source,
                relation: Relation::TypeExtension {
                    child: field_interview,
                    parent: source,
                },
                observed,
            },
        )
        .unwrap();

    assert_eq!(
        state.type_ancestors(field_interview),
        BTreeSet::from([record, interview])
    );
    assert_eq!(
        state.type_inheritance_routes(field_interview, record),
        vec![vec![field_interview, interview, record]]
    );
}

#[test]
fn membership_edits_converge_in_both_delivery_orders() {
    let item = node(1);
    let ty = TypeId::Item(node(2));
    let relation = Relation::TypeMembership {
        item,
        member_of: ty,
    };
    let rel_id = RelationId::Legacy(relation);

    let op_add1 = graph_op(1, 1);
    let op_remove = graph_op(2, 2);
    let op_concurrent_add = graph_op(2, 3);

    let add1 = TaxonomyCommand::AddAssignment {
        id: rel_id,
        relation,
        observed: BTreeSet::new(),
    };
    let remove_observing_add1 = TaxonomyCommand::RemoveAssignment {
        id: rel_id,
        relation,
        observed: BTreeSet::from([op_add1]),
    };
    let concurrent_add = TaxonomyCommand::AddAssignment {
        id: rel_id,
        relation,
        observed: BTreeSet::new(),
    };

    // 1) Observed removal delivered in both orders (Add then Remove vs Remove then Add).
    let ab = replay_sequence(&[
        (op_add1, add1.clone()),
        (op_remove, remove_observing_add1.clone()),
    ]);
    let ba = replay_sequence(&[
        (op_remove, remove_observing_add1.clone()),
        (op_add1, add1.clone()),
    ]);
    assert_eq!(ab, ba);
    assert!(ab.direct_types(item).is_empty());
    let removed_assignment = ab.assignment(rel_id).unwrap();
    assert_eq!(removed_assignment.lifecycle, Lifecycle::Removed);
    assert!(removed_assignment.observed_additions.is_empty());
    assert!(ab.conflicting_assignments().is_empty());

    // 2) Concurrent add + observed remove across all 6 delivery permutations + duplicates.
    let ops = [
        (op_add1, add1),
        (op_remove, remove_observing_add1),
        (op_concurrent_add, concurrent_add),
    ];
    let permutations = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    let baseline = replay_sequence(&[ops[0].clone(), ops[1].clone(), ops[2].clone()]);
    for perm in permutations {
        let state = replay_sequence(&[
            ops[perm[0]].clone(),
            ops[perm[1]].clone(),
            ops[perm[2]].clone(),
        ]);
        assert_eq!(state, baseline);
    }
    let with_duplicates = replay_sequence(&[
        ops[2].clone(),
        ops[1].clone(),
        ops[2].clone(),
        ops[0].clone(),
        ops[1].clone(),
    ]);
    assert_eq!(with_duplicates, baseline);

    // Concurrent addition remains visible and the add/remove conflict is exposed.
    assert_eq!(baseline.direct_types(item), BTreeSet::from([ty]));
    let live_assignment = baseline.assignment(rel_id).unwrap();
    assert_eq!(live_assignment.lifecycle, Lifecycle::Live);
    assert_eq!(
        live_assignment.observed_additions,
        BTreeSet::from([op_concurrent_add])
    );
    assert_eq!(baseline.conflicting_assignments().len(), 1);

    // Explicit resolution observing both maximal presence ops clears the conflict.
    let mut resolved = baseline;
    let observed_all: BTreeSet<_> = live_assignment
        .presence
        .iter()
        .map(|version| version.origin)
        .collect();
    resolved
        .apply_taxonomy(
            graph_op(3, 1),
            &TaxonomyCommand::RemoveAssignment {
                id: rel_id,
                relation,
                observed: observed_all,
            },
        )
        .unwrap();
    assert!(resolved.direct_types(item).is_empty());
    assert!(resolved.conflicting_assignments().is_empty());
}

#[test]
fn tags_types_and_legacy_companion_types_stay_independent() {
    let research = node(1);
    let tidal = node(2);
    let item = node(3);
    let legacy_tag = node(4);
    let legacy_item = node(5);
    let field_id = FieldId::Custom(OpId {
        clock: 100,
        device: 1,
    });

    // 1) Build a legacy v1 snapshot where `legacy_tag` defines a field and tags `legacy_item`.
    let mut model = Model::default();
    let v1_edits = [
        Edit {
            id: OpId {
                clock: 1,
                device: 1,
            },
            dependencies: BTreeSet::new(),
            change: Change::Create {
                node: legacy_tag,
                place: Place::default(),
            },
        },
        Edit {
            id: OpId {
                clock: 2,
                device: 1,
            },
            dependencies: BTreeSet::from([OpId {
                clock: 1,
                device: 1,
            }]),
            change: Change::DefineField {
                tag: legacy_tag,
                field: field_id,
                spec: FieldSpec {
                    name: "Date".into(),
                    kind: FieldKind::Date,
                    required: true,
                },
            },
        },
        Edit {
            id: OpId {
                clock: 3,
                device: 1,
            },
            dependencies: BTreeSet::from([OpId {
                clock: 2,
                device: 1,
            }]),
            change: Change::Create {
                node: legacy_item,
                place: Place::default(),
            },
        },
        Edit {
            id: OpId {
                clock: 4,
                device: 1,
            },
            dependencies: BTreeSet::from([OpId {
                clock: 3,
                device: 1,
            }]),
            change: Change::SetTag {
                node: legacy_item,
                tag: legacy_tag,
                present: true,
            },
        },
    ];
    for edit in v1_edits {
        model.insert(edit).unwrap();
    }
    let lift = model.snapshot().lift_legacy();
    let mut state = TaxonomyState::from_legacy_lift(&lift);

    // Companion type is separately identifiable from both TagId and TypeId::Item.
    let companion = TypeId::LegacyCompanion(legacy_tag);
    let explicit_same_node_type = TypeId::Item(legacy_tag);
    assert!(companion.is_legacy_companion());
    assert_eq!(companion.legacy_tag(), Some(legacy_tag));
    assert!(!explicit_same_node_type.is_legacy_companion());
    assert_eq!(explicit_same_node_type.legacy_tag(), None);
    assert_eq!(
        state.type_definition(companion).map(|d| d.lifecycle),
        Some(Lifecycle::Live)
    );
    assert_eq!(state.type_definition(explicit_same_node_type), None);
    assert_eq!(state.direct_tags(legacy_item), BTreeSet::from([legacy_tag]));
    assert_eq!(state.effective_types(legacy_item), vec![companion]);

    // 2) Add independent graph tags (with parentage) and graph types.
    let sub_type = TypeId::Item(node(6));
    let research_type = TypeId::Item(research);
    let graph_ops = [
        (
            graph_op(10, 2),
            TaxonomyCommand::DefineTag {
                id: research,
                observed: BTreeSet::new(),
            },
        ),
        (
            graph_op(11, 2),
            TaxonomyCommand::DefineTag {
                id: tidal,
                observed: BTreeSet::new(),
            },
        ),
        (
            graph_op(12, 2),
            TaxonomyCommand::AddAssignment {
                id: created_rel(12, 2, 0),
                relation: Relation::TagParentage {
                    child: tidal,
                    parent: research,
                },
                observed: BTreeSet::new(),
            },
        ),
        (
            graph_op(13, 2),
            TaxonomyCommand::AddAssignment {
                id: created_rel(13, 2, 0),
                relation: Relation::TagMembership { item, tag: tidal },
                observed: BTreeSet::new(),
            },
        ),
        (
            graph_op(14, 2),
            TaxonomyCommand::DefineType {
                id: research_type,
                observed: BTreeSet::new(),
            },
        ),
        (
            graph_op(15, 2),
            TaxonomyCommand::DefineType {
                id: sub_type,
                observed: BTreeSet::new(),
            },
        ),
        // A graph type may extend a legacy companion type while keeping it identifiable.
        (
            graph_op(16, 2),
            TaxonomyCommand::AddAssignment {
                id: created_rel(16, 2, 0),
                relation: Relation::TypeExtension {
                    child: sub_type,
                    parent: companion,
                },
                observed: BTreeSet::new(),
            },
        ),
        (
            graph_op(17, 2),
            TaxonomyCommand::AddAssignment {
                id: created_rel(17, 2, 0),
                relation: Relation::TypeMembership {
                    item: legacy_item,
                    member_of: explicit_same_node_type,
                },
                observed: BTreeSet::new(),
            },
        ),
    ];
    for (op, cmd) in graph_ops {
        state.validate_local(&cmd).unwrap();
        state.apply_taxonomy(op, &cmd).unwrap();
    }

    // Tag membership never assigns a type, even when a type shares the same NodeId.
    assert_eq!(state.direct_tags(item), BTreeSet::from([tidal]));
    assert!(state.direct_types(item).is_empty());
    assert!(state.effective_types(item).is_empty());

    // Opt-in subtag filtering works while direct tag lookup stays exact.
    assert!(state.tag_under(tidal, research));
    assert!(state.tag_under(research, research));
    assert!(!state.tag_under(research, tidal));
    assert!(state.items_with_tag(research, false).is_empty());
    assert_eq!(state.items_with_tag(research, true), BTreeSet::from([item]));

    // Removing the legacy tag membership does not touch the independently added graph type.
    let legacy_tag_rel = Relation::TagMembership {
        item: legacy_item,
        tag: legacy_tag,
    };
    let legacy_tag_rel_id = RelationId::Legacy(legacy_tag_rel);
    let observed_legacy = state.observed_additions(legacy_tag_rel_id);
    assert_eq!(
        observed_legacy,
        BTreeSet::from([OperationId::Legacy(OpId {
            clock: 4,
            device: 1
        })])
    );
    state
        .apply_taxonomy(
            graph_op(18, 2),
            &TaxonomyCommand::RemoveAssignment {
                id: legacy_tag_rel_id,
                relation: legacy_tag_rel,
                observed: observed_legacy,
            },
        )
        .unwrap();

    assert!(state.direct_tags(legacy_item).is_empty());
    assert_eq!(
        state.direct_types(legacy_item),
        BTreeSet::from([explicit_same_node_type, companion])
    );
    assert_eq!(state.type_ancestors(sub_type), BTreeSet::from([companion]));
}

#[test]
fn concurrent_cycle_candidates_resolve_deterministically_and_graphs_are_independent() {
    let a = node(1);
    let b = node(2);
    let c = node(3);
    let ty_a = TypeId::Item(a);
    let ty_b = TypeId::Item(b);

    // 1) Concurrent 2-node type-extension cycle: op1 (A -> B) vs op2 (B -> A), op2 > op1.
    let op1 = graph_op(2, 1);
    let op2 = graph_op(2, 2);
    let rel_ab = created_rel(2, 1, 0);
    let rel_ba = created_rel(2, 2, 0);
    let cmd_ab = TaxonomyCommand::AddAssignment {
        id: rel_ab,
        relation: Relation::TypeExtension {
            child: ty_a,
            parent: ty_b,
        },
        observed: BTreeSet::new(),
    };
    let cmd_ba = TaxonomyCommand::AddAssignment {
        id: rel_ba,
        relation: Relation::TypeExtension {
            child: ty_b,
            parent: ty_a,
        },
        observed: BTreeSet::new(),
    };

    let order_12 = replay_sequence(&[(op1, cmd_ab.clone()), (op2, cmd_ba.clone())]);
    let order_21 = replay_sequence(&[(op2, cmd_ba.clone()), (op1, cmd_ab.clone())]);
    assert_eq!(order_12, order_21);

    // Higher operation ID (op2: B -> A) is admitted; op1 (A -> B) is kept in conflicts.
    assert_eq!(order_12.direct_type_parents(ty_b), BTreeSet::from([ty_a]));
    assert!(order_12.direct_type_parents(ty_a).is_empty());
    assert_eq!(order_12.type_cycle_conflicts().len(), 1);
    let conflict = &order_12.type_cycle_conflicts()[0];
    assert_eq!(conflict.id, rel_ab);
    assert_eq!(conflict.origin, op1);
    assert_eq!(conflict.reason, CycleConflictReason::Cycle);
    assert_eq!(conflict.blocking_path, vec![ty_a, ty_b, ty_a]);
    // The withheld candidate's assignment is never lost.
    assert_eq!(
        order_12.assignment(rel_ab).unwrap().lifecycle,
        Lifecycle::Live
    );

    // Local validation refuses closing a cycle or self-cycle on the admitted graph.
    assert!(matches!(
        order_12.validate_local(&TaxonomyCommand::AddAssignment {
            id: created_rel(3, 1, 0),
            relation: Relation::TypeExtension {
                child: ty_a,
                parent: ty_b,
            },
            observed: BTreeSet::new(),
        }),
        Err(TaxonomyError::WouldCreateCycle {
            graph: CycleGraphKind::TypeExtension,
            ..
        })
    ));
    assert!(matches!(
        order_12.validate_local(&TaxonomyCommand::AddAssignment {
            id: created_rel(3, 1, 1),
            relation: Relation::TypeExtension {
                child: ty_a,
                parent: ty_a,
            },
            observed: BTreeSet::new(),
        }),
        Err(TaxonomyError::SelfCycle {
            graph: CycleGraphKind::TypeExtension,
            ..
        })
    ));

    // Independence: TagParentage A -> B on the SAME NodeIds is completely valid!
    let mut combined = order_12;
    let tag_ab_cmd = TaxonomyCommand::AddAssignment {
        id: created_rel(4, 1, 0),
        relation: Relation::TagParentage {
            child: a,
            parent: b,
        },
        observed: BTreeSet::new(),
    };
    combined.validate_local(&tag_ab_cmd).unwrap();
    combined
        .apply_taxonomy(graph_op(4, 1), &tag_ab_cmd)
        .unwrap();
    assert_eq!(combined.direct_tag_parents(a), BTreeSet::from([b]));
    assert!(combined.tag_cycle_conflicts().is_empty());
    assert_eq!(combined.type_cycle_conflicts().len(), 1);

    // Removing the winning type edge (B -> A) automatically admits the surviving candidate (A -> B).
    let observed_ba = combined.observed_additions(rel_ba);
    combined
        .apply_taxonomy(
            graph_op(5, 1),
            &TaxonomyCommand::RemoveAssignment {
                id: rel_ba,
                relation: Relation::TypeExtension {
                    child: ty_b,
                    parent: ty_a,
                },
                observed: observed_ba,
            },
        )
        .unwrap();
    assert!(combined.type_cycle_conflicts().is_empty());
    assert_eq!(combined.direct_type_parents(ty_a), BTreeSet::from([ty_b]));
    assert!(combined.direct_type_parents(ty_b).is_empty());

    // 2) 3-way concurrent cycle in TagParentage converges regardless of order.
    let t1 = (
        graph_op(1, 1),
        TaxonomyCommand::AddAssignment {
            id: created_rel(1, 1, 0),
            relation: Relation::TagParentage {
                child: a,
                parent: b,
            },
            observed: BTreeSet::new(),
        },
    );
    let t2 = (
        graph_op(2, 2),
        TaxonomyCommand::AddAssignment {
            id: created_rel(2, 2, 0),
            relation: Relation::TagParentage {
                child: b,
                parent: c,
            },
            observed: BTreeSet::new(),
        },
    );
    let t3 = (
        graph_op(3, 3),
        TaxonomyCommand::AddAssignment {
            id: created_rel(3, 3, 0),
            relation: Relation::TagParentage {
                child: c,
                parent: a,
            },
            observed: BTreeSet::new(),
        },
    );
    let forward = replay_sequence(&[t1.clone(), t2.clone(), t3.clone()]);
    let reverse = replay_sequence(&[t3, t2, t1]);
    assert_eq!(forward, reverse);
    assert_eq!(forward.tag_cycle_conflicts().len(), 1);
    assert_eq!(forward.tag_cycle_conflicts()[0].origin, graph_op(1, 1));
    assert_eq!(
        forward.tag_cycle_conflicts()[0].blocking_path,
        vec![a, b, c, a]
    );
    assert_eq!(forward.tag_ancestors(b), BTreeSet::from([c, a]));
    assert!(forward.type_cycle_conflicts().is_empty());

    // 3) Remote self-cycle arriving via replay is recorded as SelfCycle and never admitted.
    let self_cycle = replay_sequence(&[(
        graph_op(9, 1),
        TaxonomyCommand::AddAssignment {
            id: created_rel(9, 1, 0),
            relation: Relation::TagParentage {
                child: a,
                parent: a,
            },
            observed: BTreeSet::new(),
        },
    )]);
    assert!(self_cycle.direct_tag_parents(a).is_empty());
    assert_eq!(self_cycle.tag_cycle_conflicts().len(), 1);
    assert_eq!(
        self_cycle.tag_cycle_conflicts()[0].reason,
        CycleConflictReason::SelfCycle
    );
}

#[test]
fn definition_retirement_retains_assignments_and_surfaces_concurrent_define_retire() {
    let ty = TypeId::Item(node(1));
    let item = node(2);
    let rel_id = created_rel(2, 1, 0);

    let op_define = graph_op(1, 1);
    let op_assign = graph_op(2, 1);
    let op_retire = graph_op(3, 1);
    let op_concurrent_define = graph_op(3, 2);

    let mut state = TaxonomyState::new();
    state
        .apply_taxonomy(
            op_define,
            &TaxonomyCommand::DefineType {
                id: ty,
                observed: BTreeSet::new(),
            },
        )
        .unwrap();
    state
        .apply_taxonomy(
            op_assign,
            &TaxonomyCommand::AddAssignment {
                id: rel_id,
                relation: Relation::TypeMembership {
                    item,
                    member_of: ty,
                },
                observed: BTreeSet::new(),
            },
        )
        .unwrap();
    state
        .apply_taxonomy(
            op_retire,
            &TaxonomyCommand::RetireType {
                id: ty,
                observed: BTreeSet::from([op_define]),
            },
        )
        .unwrap();

    // Definition is retired, yet existing membership is preserved untouched.
    assert_eq!(
        state.type_definition(ty).unwrap().lifecycle,
        Lifecycle::Removed
    );
    assert_eq!(state.direct_types(item), BTreeSet::from([ty]));
    assert!(!state.type_record(ty).unwrap().has_conflict());

    // Concurrent restore/define without observing retire surfaces a conflict.
    let mut branch_a = state.clone();
    branch_a
        .apply_taxonomy(
            op_concurrent_define,
            &TaxonomyCommand::DefineType {
                id: ty,
                observed: BTreeSet::from([op_define]),
            },
        )
        .unwrap();
    assert!(branch_a.type_record(ty).unwrap().has_conflict());
    assert_eq!(
        branch_a.type_record(ty).unwrap().lifecycle_versions().len(),
        2
    );

    // Explicit resolution observing both versions clears the conflict.
    let observed_all: BTreeSet<_> = branch_a
        .type_record(ty)
        .unwrap()
        .lifecycle_versions()
        .into_iter()
        .map(|version| version.origin)
        .collect();
    branch_a
        .apply_taxonomy(
            graph_op(4, 1),
            &TaxonomyCommand::RetireType {
                id: ty,
                observed: observed_all,
            },
        )
        .unwrap();
    assert!(!branch_a.type_record(ty).unwrap().has_conflict());
    assert_eq!(
        branch_a.type_definition(ty).unwrap().lifecycle,
        Lifecycle::Removed
    );
}

#[test]
fn publication_envelope_round_trip_and_version_and_relation_guards() {
    let dir = tempfile::tempdir().unwrap();
    let mut store: Journal<PagedLoroStore> = Journal::open(dir.path(), 7).unwrap();
    let ty = TypeId::Item(node(10));
    let item = node(11);

    let history = store.graph_history().unwrap();
    let (cmd_id, dependencies) = history.next_graph(7).unwrap();
    let rel_id = RelationId::Created(Creation {
        operation: cmd_id,
        slot: 0,
    });
    let define = TaxonomyCommand::DefineType {
        id: ty,
        observed: BTreeSet::new(),
    };
    let assign = TaxonomyCommand::AddAssignment {
        id: rel_id,
        relation: Relation::TypeMembership {
            item,
            member_of: ty,
        },
        observed: BTreeSet::new(),
    };
    let command = Command {
        version: ENVELOPE_VERSION,
        library: LibraryId(94),
        id: cmd_id,
        dependencies,
        changes: vec![
            define.to_subchange().unwrap(),
            assign.to_subchange().unwrap(),
        ],
        legacy: Vec::new(),
    };
    store.append_graph(&command, &[]).unwrap();

    let history = store.graph_history().unwrap();
    let mut state = TaxonomyState::new();
    state.apply_history_commands(&history).unwrap();
    assert_eq!(
        state.type_definition(ty).unwrap().lifecycle,
        Lifecycle::Live
    );
    assert_eq!(state.effective_types(item), vec![ty]);

    // Unsupported payload version is rejected.
    let unknown = Subchange {
        domain: Domain::Taxonomy,
        version: TAXONOMY_PAYLOAD_VERSION + 1,
        payload: serde_json::json!({}),
    };
    assert!(TaxonomyCommand::from_subchange(&unknown).is_err());

    // Reusing an existing RelationId for a different Relation is rejected.
    let err = state
        .apply_taxonomy(
            graph_op(99, 7),
            &TaxonomyCommand::AddAssignment {
                id: rel_id,
                relation: Relation::TagMembership {
                    item,
                    tag: node(10),
                },
                observed: BTreeSet::new(),
            },
        )
        .unwrap_err();
    assert!(matches!(err, TaxonomyError::MismatchedRelation(_)));
}
