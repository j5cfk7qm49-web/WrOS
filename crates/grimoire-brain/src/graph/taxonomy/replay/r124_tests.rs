use std::collections::{BTreeMap, BTreeSet};

use crate::graph::publication::{Command, ENVELOPE_VERSION, History};
use crate::graph::query::CancelHandle;
use crate::graph::step::{StepStatus, UNBOUNDED, run_to_completion};
use crate::graph::taxonomy::cycle::{
    CycleConflict, CycleConflictReason, EdgeCandidate, ResolvedGraph, ResolvedGraphStepper,
};
use crate::graph::taxonomy::{
    Assignment, Relation, RelationId, TagDefinition, TagId, TaxonomyCommand, TaxonomyError,
    TypeDefinition, TypeId,
};
use crate::graph::{Creation, GraphOpId, LibraryId, Lifecycle, OperationId, Version};
use crate::model::legacy::LegacyLift;
use crate::model::{NodeId, OpId};

use super::*;

/// Verbatim pre-change reference copy of `ResolvedGraph::resolve`.
fn resolve_graph_reference<N: Copy + Ord>(
    mut candidates: Vec<EdgeCandidate<N>>,
) -> ResolvedGraph<N> {
    candidates.sort_by_key(|candidate| std::cmp::Reverse((candidate.origin, candidate.id)));

    let mut graph = ResolvedGraph::default();
    for candidate in candidates {
        if candidate.child == candidate.parent {
            graph.conflicts.push(CycleConflict {
                id: candidate.id,
                child: candidate.child,
                parent: candidate.parent,
                origin: candidate.origin,
                reason: CycleConflictReason::SelfCycle,
                blocking_path: vec![candidate.child],
            });
            continue;
        }

        if let Some(mut path) = graph.find_parent_path(candidate.parent, candidate.child) {
            let mut blocking_path = Vec::with_capacity(path.len() + 1);
            blocking_path.push(candidate.child);
            blocking_path.append(&mut path);
            graph.conflicts.push(CycleConflict {
                id: candidate.id,
                child: candidate.child,
                parent: candidate.parent,
                origin: candidate.origin,
                reason: CycleConflictReason::Cycle,
                blocking_path,
            });
            continue;
        }

        graph
            .parents
            .entry(candidate.child)
            .or_default()
            .insert(candidate.parent);
        graph
            .children
            .entry(candidate.parent)
            .or_default()
            .insert(candidate.child);
        graph.admitted.push(candidate);
    }
    graph
}

/// Verbatim pre-change reference copy of `TaxonomyState::from_legacy_lift` +
/// `apply_history_commands` with eager `recompute_graphs()` on every
/// `TypeExtension` / `TagParentage` change.
fn taxonomy_replay_reference(
    lift: &LegacyLift,
    history: &History,
) -> Result<TaxonomyState, TaxonomyError> {
    let mut state = TaxonomyState::new();
    for (&id, def) in &lift.tags {
        state
            .tags
            .entry(id)
            .or_insert_with(|| DefinitionRecord::new(id))
            .seed(def.lifecycle);
    }
    for (&id, def) in &lift.companion_types {
        state
            .types
            .entry(id)
            .or_insert_with(|| DefinitionRecord::new(id))
            .seed(def.lifecycle);
    }
    for (&id, assignment) in &lift.assignments {
        state
            .assignments
            .insert(id, AssignmentRecord::from_legacy(assignment));
    }
    recompute_graphs_reference(&mut state);

    for (&id, command) in &history.commands {
        if history.graph_pending.contains(&id) {
            continue;
        }
        let op = OperationId::Graph(id);
        for subchange in &command.changes {
            if subchange.domain != Domain::Taxonomy {
                continue;
            }
            let decoded = TaxonomyCommand::from_subchange(subchange)?;
            apply_taxonomy_eager_reference(&mut state, op, &decoded)?;
        }
    }

    Ok(state)
}

fn recompute_graphs_reference(state: &mut TaxonomyState) {
    let mut type_candidates = Vec::new();
    let mut tag_candidates = Vec::new();
    for record in state.assignments.values() {
        let Some(origin) = record.max_live_addition() else {
            continue;
        };
        match record.relation {
            Relation::TypeExtension { child, parent } => {
                type_candidates.push(EdgeCandidate {
                    id: record.id,
                    child,
                    parent,
                    origin,
                });
            }
            Relation::TagParentage { child, parent } => {
                tag_candidates.push(EdgeCandidate {
                    id: record.id,
                    child,
                    parent,
                    origin,
                });
            }
            Relation::TypeMembership { .. } | Relation::TagMembership { .. } => {}
        }
    }
    state.type_graph = resolve_graph_reference(type_candidates);
    state.tag_graph = resolve_graph_reference(tag_candidates);
}

fn apply_taxonomy_eager_reference(
    state: &mut TaxonomyState,
    operation: OperationId,
    command: &TaxonomyCommand,
) -> Result<(), TaxonomyError> {
    match command {
        TaxonomyCommand::DefineType { id, observed } => {
            state
                .types
                .entry(*id)
                .or_insert_with(|| DefinitionRecord::new(*id))
                .apply(operation, Lifecycle::Live, observed);
        }
        TaxonomyCommand::RetireType { id, observed } => {
            state
                .types
                .entry(*id)
                .or_insert_with(|| DefinitionRecord::new(*id))
                .apply(operation, Lifecycle::Removed, observed);
        }
        TaxonomyCommand::DefineTag { id, observed } => {
            state
                .tags
                .entry(*id)
                .or_insert_with(|| DefinitionRecord::new(*id))
                .apply(operation, Lifecycle::Live, observed);
        }
        TaxonomyCommand::RetireTag { id, observed } => {
            state
                .tags
                .entry(*id)
                .or_insert_with(|| DefinitionRecord::new(*id))
                .apply(operation, Lifecycle::Removed, observed);
        }
        TaxonomyCommand::AddAssignment {
            id,
            relation,
            observed,
        } => {
            if let Some(existing) = state.assignments.get(id)
                && existing.relation != *relation
            {
                return Err(TaxonomyError::MismatchedRelation(Box::new(
                    MismatchedRelation {
                        id: *id,
                        existing: existing.relation,
                        incoming: *relation,
                    },
                )));
            }
            let record = state
                .assignments
                .entry(*id)
                .or_insert_with(|| AssignmentRecord::new(*id, *relation));
            record.apply_add(operation, observed);
            if matches!(
                relation,
                Relation::TypeExtension { .. } | Relation::TagParentage { .. }
            ) {
                recompute_graphs_reference(state);
            }
        }
        TaxonomyCommand::RemoveAssignment {
            id,
            relation,
            observed,
        } => {
            if let Some(existing) = state.assignments.get(id)
                && existing.relation != *relation
            {
                return Err(TaxonomyError::MismatchedRelation(Box::new(
                    MismatchedRelation {
                        id: *id,
                        existing: existing.relation,
                        incoming: *relation,
                    },
                )));
            }
            let record = state
                .assignments
                .entry(*id)
                .or_insert_with(|| AssignmentRecord::new(*id, *relation));
            record.apply_remove(operation, observed);
            if matches!(
                relation,
                Relation::TypeExtension { .. } | Relation::TagParentage { .. }
            ) {
                recompute_graphs_reference(state);
            }
        }
    }
    Ok(())
}

fn op(clock: u64, device: u64) -> OpId {
    OpId { clock, device }
}

fn gop(clock: u64, device: u64) -> GraphOpId {
    GraphOpId { clock, device }
}

fn tax_cmd(
    library: LibraryId,
    id: GraphOpId,
    deps: &[OperationId],
    cmds: &[TaxonomyCommand],
) -> Command {
    Command {
        version: ENVELOPE_VERSION,
        library,
        id,
        dependencies: deps.iter().copied().collect(),
        changes: cmds
            .iter()
            .map(|c| c.to_subchange().expect("encode taxonomy command"))
            .collect(),
        legacy: Vec::new(),
    }
}

fn rel_id(clock: u64, device: u64, slot: u32) -> RelationId {
    RelationId::Created(Creation {
        operation: gop(clock, device),
        slot,
    })
}

/// Rich taxonomy fixture exercising:
/// - legacy tags, companion types, and legacy assignments
/// - define/retire types and tags (including concurrent define vs retire conflict)
/// - diamond type inheritance + concurrent type-extension cycle + self-cycle
/// - tag parentage chain + concurrent tag-parentage cycle + self-cycle
/// - add then remove hierarchy edge (testing deferred vs eager recompute)
/// - pending graph command (must be skipped)
fn rich_taxonomy_fixture() -> (LegacyLift, History) {
    let lib = LibraryId(77);

    let item1 = NodeId::Note(op(1, 1));
    let item2 = NodeId::Note(op(2, 1));
    let tag_a: TagId = NodeId::Note(op(3, 1));
    let tag_b: TagId = NodeId::Note(op(4, 1));
    let tag_c: TagId = NodeId::Note(op(5, 1));

    let ty_a = TypeId::LegacyCompanion(tag_a);
    let ty_b = TypeId::LegacyCompanion(tag_b);
    let ty_c = TypeId::Item(NodeId::Note(op(6, 1)));
    let ty_d = TypeId::Item(NodeId::Note(op(7, 1)));

    let mut lift = LegacyLift::default();
    lift.tags.insert(
        tag_a,
        TagDefinition {
            id: tag_a,
            lifecycle: Lifecycle::Live,
        },
    );
    lift.tags.insert(
        tag_b,
        TagDefinition {
            id: tag_b,
            lifecycle: Lifecycle::Live,
        },
    );
    lift.companion_types.insert(
        ty_a,
        TypeDefinition {
            id: ty_a,
            lifecycle: Lifecycle::Live,
        },
    );
    lift.companion_types.insert(
        ty_b,
        TypeDefinition {
            id: ty_b,
            lifecycle: Lifecycle::Live,
        },
    );

    let leg_rel_1 = RelationId::Legacy(Relation::TagMembership {
        item: item1,
        tag: tag_a,
    });
    let leg_rel_2 = RelationId::Legacy(Relation::TypeMembership {
        item: item1,
        member_of: ty_a,
    });
    lift.assignments.insert(
        leg_rel_1,
        Assignment {
            id: leg_rel_1,
            relation: Relation::TagMembership {
                item: item1,
                tag: tag_a,
            },
            observed_additions: BTreeSet::from([OperationId::Legacy(op(10, 1))]),
            presence: vec![Version {
                origin: OperationId::Legacy(op(10, 1)),
                value: true,
            }],
            lifecycle: Lifecycle::Live,
        },
    );
    lift.assignments.insert(
        leg_rel_2,
        Assignment {
            id: leg_rel_2,
            relation: Relation::TypeMembership {
                item: item1,
                member_of: ty_a,
            },
            observed_additions: BTreeSet::from([OperationId::Legacy(op(10, 1))]),
            presence: vec![Version {
                origin: OperationId::Legacy(op(10, 1)),
                value: true,
            }],
            lifecycle: Lifecycle::Live,
        },
    );

    let g1 = gop(11, 1);
    let c1 = tax_cmd(
        lib,
        g1,
        &[],
        &[
            TaxonomyCommand::DefineType {
                id: ty_c,
                observed: BTreeSet::new(),
            },
            TaxonomyCommand::DefineType {
                id: ty_d,
                observed: BTreeSet::new(),
            },
            TaxonomyCommand::DefineTag {
                id: tag_c,
                observed: BTreeSet::new(),
            },
        ],
    );

    // Diamond type extensions: ty_d -> ty_b, ty_d -> ty_c, ty_b -> ty_a, ty_c -> ty_a
    let g2 = gop(12, 1);
    let r_db = rel_id(12, 1, 0);
    let r_dc = rel_id(12, 1, 1);
    let r_ba = rel_id(12, 1, 2);
    let r_ca = rel_id(12, 1, 3);
    let c2 = tax_cmd(
        lib,
        g2,
        &[OperationId::Graph(g1)],
        &[
            TaxonomyCommand::AddAssignment {
                id: r_db,
                relation: Relation::TypeExtension {
                    child: ty_d,
                    parent: ty_b,
                },
                observed: BTreeSet::new(),
            },
            TaxonomyCommand::AddAssignment {
                id: r_dc,
                relation: Relation::TypeExtension {
                    child: ty_d,
                    parent: ty_c,
                },
                observed: BTreeSet::new(),
            },
            TaxonomyCommand::AddAssignment {
                id: r_ba,
                relation: Relation::TypeExtension {
                    child: ty_b,
                    parent: ty_a,
                },
                observed: BTreeSet::new(),
            },
            TaxonomyCommand::AddAssignment {
                id: r_ca,
                relation: Relation::TypeExtension {
                    child: ty_c,
                    parent: ty_a,
                },
                observed: BTreeSet::new(),
            },
        ],
    );

    // Concurrent type-extension cycle (ty_a -> ty_d) + self-cycle (ty_a -> ty_a)
    let g3 = gop(13, 2);
    let r_ad_cycle = rel_id(13, 2, 0);
    let r_aa_self = rel_id(13, 2, 1);
    let c3 = tax_cmd(
        lib,
        g3,
        &[OperationId::Graph(g1)],
        &[
            TaxonomyCommand::AddAssignment {
                id: r_ad_cycle,
                relation: Relation::TypeExtension {
                    child: ty_a,
                    parent: ty_d,
                },
                observed: BTreeSet::new(),
            },
            TaxonomyCommand::AddAssignment {
                id: r_aa_self,
                relation: Relation::TypeExtension {
                    child: ty_a,
                    parent: ty_a,
                },
                observed: BTreeSet::new(),
            },
        ],
    );

    // Tag parentage chain + cycle + self-cycle
    let g4 = gop(14, 1);
    let r_tb_ta = rel_id(14, 1, 0);
    let r_tc_tb = rel_id(14, 1, 1);
    let r_ta_tc_cycle = rel_id(14, 1, 2);
    let r_ta_self = rel_id(14, 1, 3);
    let c4 = tax_cmd(
        lib,
        g4,
        &[OperationId::Graph(g2)],
        &[
            TaxonomyCommand::AddAssignment {
                id: r_tb_ta,
                relation: Relation::TagParentage {
                    child: tag_b,
                    parent: tag_a,
                },
                observed: BTreeSet::new(),
            },
            TaxonomyCommand::AddAssignment {
                id: r_tc_tb,
                relation: Relation::TagParentage {
                    child: tag_c,
                    parent: tag_b,
                },
                observed: BTreeSet::new(),
            },
            TaxonomyCommand::AddAssignment {
                id: r_ta_tc_cycle,
                relation: Relation::TagParentage {
                    child: tag_a,
                    parent: tag_c,
                },
                observed: BTreeSet::new(),
            },
            TaxonomyCommand::AddAssignment {
                id: r_ta_self,
                relation: Relation::TagParentage {
                    child: tag_a,
                    parent: tag_a,
                },
                observed: BTreeSet::new(),
            },
        ],
    );

    // Remove one edge (r_ca) and add item2 -> ty_d membership + concurrent retire/define on ty_c
    let g5 = gop(15, 1);
    let r_item2_d = rel_id(15, 1, 0);
    let c5 = tax_cmd(
        lib,
        g5,
        &[OperationId::Graph(g2), OperationId::Graph(g4)],
        &[
            TaxonomyCommand::RemoveAssignment {
                id: r_ca,
                relation: Relation::TypeExtension {
                    child: ty_c,
                    parent: ty_a,
                },
                observed: BTreeSet::from([OperationId::Graph(g2)]),
            },
            TaxonomyCommand::AddAssignment {
                id: r_item2_d,
                relation: Relation::TypeMembership {
                    item: item2,
                    member_of: ty_d,
                },
                observed: BTreeSet::new(),
            },
            TaxonomyCommand::RetireType {
                id: ty_c,
                observed: BTreeSet::from([OperationId::Graph(g1)]),
            },
        ],
    );

    // Pending graph command (missing dep gop(99, 9)): must be ignored.
    let g_pending = gop(100, 1);
    let c_pending = tax_cmd(
        lib,
        g_pending,
        &[OperationId::Graph(gop(99, 9))],
        &[TaxonomyCommand::RetireTag {
            id: tag_a,
            observed: BTreeSet::new(),
        }],
    );

    let commands: BTreeMap<GraphOpId, Command> = [c1, c2, c3, c4, c5, c_pending]
        .into_iter()
        .map(|c| (c.id, c))
        .collect();
    let history = History::new(BTreeMap::new(), commands).expect("build taxonomy history");
    (lift, history)
}

#[test]
fn taxonomy_stepper_matches_replay_and_withholds_same_cycles() {
    let (lift, history) = rich_taxonomy_fixture();
    let expected = taxonomy_replay_reference(&lift, &history).expect("reference taxonomy replay");

    // Sanity: fixture actually triggers both type and tag cycle conflicts.
    assert!(
        !expected.type_cycle_conflicts().is_empty(),
        "fixture must contain type cycle conflicts"
    );
    assert!(
        !expected.tag_cycle_conflicts().is_empty(),
        "fixture must contain tag cycle conflicts"
    );

    for budget in [1, 2, 3, 7, 32, 128, UNBOUNDED] {
        let mut stepper = TaxonomyReplayStepper::new();
        let cancel = CancelHandle::default();
        let actual = run_to_completion(budget, &cancel, |b, c| {
            stepper.step(Some(&lift), Some(&history), b, c)
        })
        .expect("taxonomy stepper");
        assert_eq!(
            actual, expected,
            "TaxonomyReplayStepper diverged from eager reference at budget={budget}"
        );
        assert_eq!(
            actual.type_cycle_conflicts(),
            expected.type_cycle_conflicts()
        );
        assert_eq!(actual.tag_cycle_conflicts(), expected.tag_cycle_conflicts());
    }

    // Monolithic wrappers must also match reference.
    let mut wrapped = TaxonomyState::from_legacy_lift(&lift);
    wrapped
        .apply_history_commands(&history)
        .expect("wrapped apply_history_commands");
    assert_eq!(wrapped, expected);
}

#[test]
fn taxonomy_stepper_respects_budget_and_cancels_inside_every_substage() {
    let (lift, history) = rich_taxonomy_fixture();
    let expected = taxonomy_replay_reference(&lift, &history).expect("reference taxonomy replay");

    let mut probe = TaxonomyReplayStepper::new();
    let no_cancel = CancelHandle::default();
    let mut stage_steps: Vec<(&'static str, usize)> = Vec::new();
    let mut total_steps = 0usize;
    loop {
        let stage = probe.stage_name();
        match probe
            .step(Some(&lift), Some(&history), 1, &no_cancel)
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
                assert_eq!(value, expected);
                break;
            }
        }
    }

    let expected_stages = [
        "SeedLegacyTags",
        "SeedLegacyCompanionTypes",
        "SeedLegacyAssignments",
        "ApplyCommands",
        "CollectGraphCandidates",
        "ResolveTypeGraph",
        "ResolveTagGraph",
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
            let mut stepper = TaxonomyReplayStepper::new();
            for _ in 0..cancel_at {
                match stepper
                    .step(Some(&lift), Some(&history), 1, &no_cancel)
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
                .step(Some(&lift), Some(&history), 7, &cancel)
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
                stepper.step(Some(&lift), Some(&history), b, c)
            })
            .expect("resume after cancel");
            assert_eq!(
                resumed, expected,
                "resumed TaxonomyReplayStepper diverged after cancel in {stage_name} at step {cancel_at}"
            );
        }
    }
}

#[test]
fn resolved_graph_stepper_matches_reference_across_chunk_sizes_and_cancels() {
    let candidates = vec![
        EdgeCandidate {
            id: rel_id(1, 1, 0),
            child: 1u32,
            parent: 2u32,
            origin: OperationId::Graph(gop(1, 1)),
        },
        EdgeCandidate {
            id: rel_id(2, 1, 0),
            child: 2,
            parent: 3,
            origin: OperationId::Graph(gop(2, 1)),
        },
        EdgeCandidate {
            id: rel_id(3, 1, 0),
            child: 3,
            parent: 1,
            origin: OperationId::Graph(gop(3, 1)),
        },
        EdgeCandidate {
            id: rel_id(4, 1, 0),
            child: 2,
            parent: 2,
            origin: OperationId::Graph(gop(4, 1)),
        },
        EdgeCandidate {
            id: rel_id(5, 1, 0),
            child: 4,
            parent: 3,
            origin: OperationId::Graph(gop(5, 1)),
        },
    ];
    let expected = resolve_graph_reference(candidates.clone());

    for budget in [1, 2, 3, 7, 32, 128, UNBOUNDED] {
        let mut stepper = ResolvedGraphStepper::new(candidates.clone());
        let cancel = CancelHandle::default();
        let actual = run_to_completion(budget, &cancel, |b, c| stepper.step(b, c)).unwrap();
        assert_eq!(
            actual, expected,
            "ResolvedGraphStepper diverged at budget={budget}"
        );
    }

    // Cancel midway and resume.
    let mut stepper = ResolvedGraphStepper::new(candidates);
    let no_cancel = CancelHandle::default();
    let StepStatus::More { units } = stepper.step(2, &no_cancel).unwrap() else {
        panic!("expected More after 2 units");
    };
    assert_eq!(units, 2);

    let cancel = CancelHandle::default();
    cancel.cancel();
    let StepStatus::More { units } = stepper.step(5, &cancel).unwrap() else {
        panic!("expected More on cancel");
    };
    assert!(units <= 1);

    let resumed = run_to_completion(2, &no_cancel, |b, c| stepper.step(b, c)).unwrap();
    assert_eq!(resumed, expected);
}

#[test]
fn apply_history_commands_recomputes_graphs_before_returning_error() {
    let library = LibraryId(77);
    let type_parent = TypeId::Item(NodeId::Note(op(1, 1)));
    let type_child = TypeId::Item(NodeId::Note(op(2, 1)));
    let tag_parent: TagId = NodeId::Note(op(3, 1));
    let tag_child: TagId = NodeId::Note(op(4, 1));
    let type_rel = rel_id(1, 1, 4);
    let tag_rel = rel_id(1, 1, 5);

    let cmd1 = tax_cmd(
        library,
        gop(1, 1),
        &[],
        &[
            TaxonomyCommand::AddAssignment {
                id: type_rel,
                relation: Relation::TypeExtension {
                    child: type_child,
                    parent: type_parent,
                },
                observed: BTreeSet::new(),
            },
            TaxonomyCommand::AddAssignment {
                id: tag_rel,
                relation: Relation::TagParentage {
                    child: tag_child,
                    parent: tag_parent,
                },
                observed: BTreeSet::new(),
            },
        ],
    );
    // Second command fails with MismatchedRelation on `type_rel`.
    let cmd2 = tax_cmd(
        library,
        gop(2, 1),
        &[OperationId::Graph(gop(1, 1))],
        &[TaxonomyCommand::AddAssignment {
            id: type_rel,
            relation: Relation::TypeExtension {
                child: type_parent,
                parent: type_child,
            },
            observed: BTreeSet::new(),
        }],
    );

    let mut commands = BTreeMap::new();
    commands.insert(cmd1.id, cmd1);
    commands.insert(cmd2.id, cmd2);
    let history = History::new(BTreeMap::new(), commands).expect("build history");

    let mut state = TaxonomyState::new();
    let err = state
        .apply_history_commands(&history)
        .expect_err("second taxonomy command must fail");
    assert!(
        matches!(err, TaxonomyError::MismatchedRelation(_)),
        "expected MismatchedRelation, got {err:?}"
    );

    // Partial state must keep the first command's assignments AND its resolved hierarchy graphs.
    assert_eq!(
        state.assignment(type_rel).map(|a| a.lifecycle),
        Some(Lifecycle::Live)
    );
    assert_eq!(
        state.assignment(tag_rel).map(|a| a.lifecycle),
        Some(Lifecycle::Live)
    );
    assert_eq!(
        state.direct_type_parents(type_child),
        BTreeSet::from([type_parent])
    );
    assert_eq!(
        state.type_ancestors(type_child),
        BTreeSet::from([type_parent])
    );
    assert_eq!(
        state.direct_tag_parents(tag_child),
        BTreeSet::from([tag_parent])
    );
    assert_eq!(
        state.tag_ancestors(tag_child),
        BTreeSet::from([tag_parent])
    );
}
