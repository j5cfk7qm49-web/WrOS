use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::graph::query::CancelHandle;
use crate::graph::step::{StepStatus, UNBOUNDED, run_to_completion};
use crate::model::{Change, Place};

const CHUNK_SIZES: [usize; 7] = [1, 2, 3, 7, 32, 128, UNBOUNDED];
const LIBRARY_A: LibraryId = LibraryId(101);
const LIBRARY_B: LibraryId = LibraryId(202);

/// Verbatim copy of the original monolithic `History::new` before round 131,
/// kept here as the ground-truth reference oracle.
fn history_new_reference(
    legacy: BTreeMap<OpId, Edit>,
    commands: BTreeMap<GraphOpId, Command>,
) -> Result<History, GraphError> {
    let mut library = None;
    let mut members = BTreeMap::new();
    let mut legacy_pending = BTreeSet::new();
    let mut graph_pending = BTreeSet::new();
    let mut legacy_tips = BTreeSet::new();
    let mut clock = 0;
    for (&id, edit) in &legacy {
        clock = clock.max(id.clock);
        if edit
            .dependencies
            .iter()
            .any(|dep| legacy_pending.contains(dep) || !legacy.contains_key(dep))
        {
            legacy_pending.insert(id);
        } else {
            for dep in &edit.dependencies {
                legacy_tips.remove(dep);
            }
            legacy_tips.insert(id);
        }
    }

    let mut tips: BTreeSet<_> = legacy_tips
        .iter()
        .copied()
        .map(OperationId::Legacy)
        .collect();
    for (&id, command) in &commands {
        command.validate()?;
        if library
            .replace(command.library)
            .is_some_and(|prior| prior != command.library)
        {
            return Err(GraphError::WrongLibrary);
        }
        clock = clock.max(id.clock);
        for member in &command.legacy {
            if members.insert(member.id, (id, member.role)).is_some() {
                return Err(GraphError::ReusedMember(member.id));
            }
        }
        let legacy_ready = |id| legacy.contains_key(id) && !legacy_pending.contains(id);
        if command
            .legacy
            .iter()
            .any(|member| !legacy_ready(&member.id))
            || command.dependencies.iter().any(|dep| match dep {
                OperationId::Legacy(id) => !legacy_ready(id),
                OperationId::Graph(id) => !commands.contains_key(id) || graph_pending.contains(id),
            })
        {
            graph_pending.insert(id);
            continue;
        }
        for dependency in &command.dependencies {
            tips.remove(dependency);
        }
        for member in &command.legacy {
            tips.remove(&OperationId::Legacy(member.id));
        }
        tips.insert(OperationId::Graph(id));
    }
    Ok(History {
        library,
        legacy,
        commands,
        members,
        legacy_pending,
        graph_pending,
        legacy_tips,
        tips,
        clock,
    })
}

fn op(clock: u64, device: u64) -> OpId {
    OpId { clock, device }
}

fn gop(clock: u64, device: u64) -> GraphOpId {
    GraphOpId { clock, device }
}

fn text_edit(clock: u64, device: u64, deps: &[OpId], text: &str) -> Edit {
    Edit {
        id: op(clock, device),
        dependencies: deps.iter().copied().collect(),
        change: Change::CreateWithText {
            place: Place::default(),
            text: text.into(),
            tag: None,
        },
    }
}

fn sample_command(
    library: LibraryId,
    id: GraphOpId,
    deps: &[OperationId],
    legacy: Vec<LegacyMember>,
) -> Command {
    Command {
        version: ENVELOPE_VERSION,
        library,
        id,
        dependencies: deps.iter().copied().collect(),
        changes: vec![Subchange::encode(Domain::Items, 1, &"fixture").unwrap()],
        legacy,
    }
}

/// Fixture with ready legacy edits, pending legacy edits (missing dep and
/// transitive pending dep), ready graph commands with Canonical / Mirror /
/// CompatibilityOnly members, and pending graph commands (missing legacy
/// member, missing graph dependency, transitive pending graph dependency, and
/// canonical member whose parent command is pending).
fn rich_history_fixture() -> (BTreeMap<OpId, Edit>, BTreeMap<GraphOpId, Command>) {
    let mut legacy = BTreeMap::new();
    let mut commands = BTreeMap::new();

    // Ready legacy chain across two devices.
    let e1 = text_edit(1, 1, &[], "root one");
    let e2 = text_edit(2, 1, &[e1.id], "child two");
    let e3 = text_edit(2, 2, &[e1.id], "branch three");
    let e4 = text_edit(3, 1, &[e2.id, e3.id], "merged four");
    // Canonical, mirror, and compatibility-only members for ready commands.
    let e5 = text_edit(4, 1, &[e4.id], "canonical member");
    let e6 = text_edit(5, 1, &[e5.id], "mirror member");
    let e7 = text_edit(6, 2, &[e4.id], "compat member");
    // Canonical member whose parent command will be pending (missing graph dep).
    let e8 = text_edit(7, 2, &[e7.id], "member of pending command");
    // Pending legacy edits: missing dependency and transitive pending.
    let missing_legacy = op(1, 99);
    let e9 = text_edit(8, 3, &[missing_legacy], "pending direct");
    let e10 = text_edit(9, 3, &[e9.id], "pending transitive");
    // Ready legacy edit that a pending command depends on.
    let e11 = text_edit(10, 1, &[e6.id], "extra tip");

    for edit in [e1, e2, e3, e4, e5, e6, e7, e8, e9, e10, e11] {
        legacy.insert(edit.id, edit);
    }

    // Ready command 1 with Canonical + Mirror members.
    let c1 = sample_command(
        LIBRARY_A,
        gop(7, 1),
        &[OperationId::Legacy(op(3, 1))],
        vec![
            LegacyMember {
                id: op(4, 1),
                role: LegacyRole::Canonical,
            },
            LegacyMember {
                id: op(5, 1),
                role: LegacyRole::Mirror,
            },
        ],
    );
    // Ready command 2 with CompatibilityOnly member depending on c1.
    let c2 = sample_command(
        LIBRARY_A,
        gop(8, 2),
        &[OperationId::Graph(c1.id)],
        vec![LegacyMember {
            id: op(6, 2),
            role: LegacyRole::CompatibilityOnly,
        }],
    );
    // Pending command 3: missing graph dependency, owns canonical member op(7, 2).
    let missing_graph = gop(2, 88);
    let c3 = sample_command(
        LIBRARY_A,
        gop(9, 2),
        &[OperationId::Graph(missing_graph)],
        vec![LegacyMember {
            id: op(7, 2),
            role: LegacyRole::Canonical,
        }],
    );
    // Pending command 4: depends on pending command c3.
    let c4 = sample_command(
        LIBRARY_A,
        gop(10, 2),
        &[OperationId::Graph(c3.id)],
        Vec::new(),
    );
    // Pending command 5: depends on pending legacy edit op(8, 3).
    let c5 = sample_command(
        LIBRARY_A,
        gop(11, 3),
        &[OperationId::Legacy(op(8, 3))],
        Vec::new(),
    );
    // Pending command 6: missing legacy member.
    let c6 = sample_command(
        LIBRARY_A,
        gop(12, 4),
        &[],
        vec![LegacyMember {
            id: op(11, 4),
            role: LegacyRole::Canonical,
        }],
    );

    for cmd in [c1, c2, c3, c4, c5, c6] {
        commands.insert(cmd.id, cmd);
    }

    (legacy, commands)
}

#[test]
fn history_builder_matches_new_across_chunk_sizes() {
    let (legacy, commands) = rich_history_fixture();
    let expected = history_new_reference(legacy.clone(), commands.clone()).unwrap();

    // Sanity check that the fixture actually exercises pending sets and members.
    assert!(!expected.legacy_pending.is_empty());
    assert!(!expected.graph_pending.is_empty());
    assert!(!expected.members.is_empty());

    let cancel = CancelHandle::default();
    for budget in CHUNK_SIZES {
        let mut builder = HistoryBuilder::new(legacy.clone(), commands.clone());
        let mut steps = 0usize;
        let actual = run_to_completion(budget, &cancel, |b, c| {
            steps += 1;
            let status = builder.step(b, c)?;
            match &status {
                StepStatus::More { units } | StepStatus::Done { units, .. } => {
                    assert!(
                        *units <= b,
                        "HistoryBuilder exceeded budget {b}: did {units} units"
                    );
                }
            }
            Ok::<_, GraphError>(status)
        })
        .unwrap();

        assert_eq!(
            actual, expected,
            "HistoryBuilder diverged from History::new reference at budget {budget}"
        );
        if budget == 1 {
            let total_entries = legacy.len() + commands.len();
            assert!(
                steps >= total_entries,
                "at budget 1, expected at least {total_entries} steps, got {steps}"
            );
        }
    }

    // Empty history edge case across all chunk sizes.
    let empty_expected = history_new_reference(BTreeMap::new(), BTreeMap::new()).unwrap();
    for budget in CHUNK_SIZES {
        let mut builder = HistoryBuilder::new(BTreeMap::new(), BTreeMap::new());
        let actual = run_to_completion(budget, &cancel, |b, c| builder.step(b, c)).unwrap();
        assert_eq!(actual, empty_expected);
    }

    // WrongLibrary error across chunk sizes.
    let mut wrong_lib_commands = BTreeMap::new();
    let wl1 = sample_command(LIBRARY_A, gop(2, 1), &[], Vec::new());
    let wl2 = sample_command(LIBRARY_B, gop(3, 1), &[], Vec::new());
    wrong_lib_commands.insert(wl1.id, wl1);
    wrong_lib_commands.insert(wl2.id, wl2);
    assert!(matches!(
        history_new_reference(BTreeMap::new(), wrong_lib_commands.clone()),
        Err(GraphError::WrongLibrary)
    ));
    for budget in CHUNK_SIZES {
        let mut builder = HistoryBuilder::new(BTreeMap::new(), wrong_lib_commands.clone());
        let err = run_to_completion(budget, &cancel, |b, c| builder.step(b, c)).unwrap_err();
        assert!(
            matches!(err, GraphError::WrongLibrary),
            "expected WrongLibrary at budget {budget}, got {err:?}"
        );
    }

    // ReusedMember error across chunk sizes.
    let shared_edit = text_edit(1, 1, &[], "shared");
    let mut reused_legacy = BTreeMap::new();
    reused_legacy.insert(shared_edit.id, shared_edit.clone());
    let mut reused_commands = BTreeMap::new();
    let r1 = sample_command(
        LIBRARY_A,
        gop(2, 1),
        &[],
        vec![LegacyMember {
            id: shared_edit.id,
            role: LegacyRole::Canonical,
        }],
    );
    let r2 = sample_command(
        LIBRARY_A,
        gop(3, 1),
        &[],
        vec![LegacyMember {
            id: shared_edit.id,
            role: LegacyRole::Mirror,
        }],
    );
    reused_commands.insert(r1.id, r1);
    reused_commands.insert(r2.id, r2);
    assert!(matches!(
        history_new_reference(reused_legacy.clone(), reused_commands.clone()),
        Err(GraphError::ReusedMember(id)) if id == shared_edit.id
    ));
    for budget in CHUNK_SIZES {
        let mut builder = HistoryBuilder::new(reused_legacy.clone(), reused_commands.clone());
        let err = run_to_completion(budget, &cancel, |b, c| builder.step(b, c)).unwrap_err();
        assert!(
            matches!(err, GraphError::ReusedMember(id) if id == shared_edit.id),
            "expected ReusedMember at budget {budget}, got {err:?}"
        );
    }
}

#[test]
fn history_builder_stops_on_cancel_mid_legacy_and_mid_commands() {
    let (legacy, commands) = rich_history_fixture();
    let expected = history_new_reference(legacy.clone(), commands.clone()).unwrap();

    // First, count total steps at budget 1 so we can cancel at every point
    // across both Legacy and Commands sub-stages.
    let uncancelled = CancelHandle::default();
    let mut probe = HistoryBuilder::new(legacy.clone(), commands.clone());
    let mut total_steps = 0usize;
    let _ = run_to_completion(1, &uncancelled, |b, c| {
        total_steps += 1;
        probe.step(b, c)
    })
    .unwrap();
    assert!(
        total_steps >= legacy.len() + commands.len(),
        "expected step count >= entries ({}), got {total_steps}",
        legacy.len() + commands.len()
    );

    // Cancel at every single step boundary (covers start, mid-legacy,
    // legacy->commands boundary, mid-commands, and just before completion).
    for cancel_after in 0..total_steps {
        let mut builder = HistoryBuilder::new(legacy.clone(), commands.clone());
        for _ in 0..cancel_after {
            let status = builder.step(1, &uncancelled).unwrap();
            assert!(
                matches!(status, StepStatus::More { units } if units <= 1),
                "expected More before step {cancel_after}, got {status:?}"
            );
        }

        let cancelled = CancelHandle::default();
        cancelled.cancel();
        let stopped = builder.step(32, &cancelled).unwrap();
        assert!(
            matches!(stopped, StepStatus::More { units } if units <= 1),
            "expected cancel at step {cancel_after} to stop within 1 unit with More, got {stopped:?}"
        );

        // Resume to completion with a fresh handle and verify exact equivalence.
        let resumed = run_to_completion(3, &uncancelled, |b, c| builder.step(b, c)).unwrap();
        assert_eq!(
            resumed, expected,
            "resumed HistoryBuilder diverged after cancel at step {cancel_after}"
        );
    }
}

#[test]
fn v1_snapshot_recomputes_readiness_after_direct_legacy_mutation() {
    use crate::model::NodeId;

    let parent_edit = text_edit(1, 1, &[], "parent note");
    let parent_node = NodeId::Note(parent_edit.id);
    let child_edit = Edit {
        id: op(2, 1),
        dependencies: BTreeSet::from([parent_edit.id]),
        change: Change::CreateWithText {
            place: Place {
                parent: Some(parent_node),
                after: None,
            },
            text: "child note".into(),
            tag: None,
        },
    };
    let child_node = NodeId::Note(child_edit.id);

    // Build a History missing the parent edit, so the child starts pending.
    let mut legacy = BTreeMap::new();
    legacy.insert(child_edit.id, child_edit.clone());
    let mut history = History::new(legacy, BTreeMap::new()).unwrap();
    assert!(history.legacy_pending.contains(&child_edit.id));

    let before = history.v1_snapshot().unwrap();
    assert!(before.pending().contains(&child_edit.id));
    assert!(!before.is_visible(child_node));

    // Mutate the public `legacy` map directly to supply the missing parent.
    history.legacy.insert(parent_edit.id, parent_edit);

    let after = history.v1_snapshot().unwrap();
    let fresh = History::new(history.legacy.clone(), BTreeMap::new())
        .unwrap()
        .v1_snapshot()
        .unwrap();

    assert!(after.pending().is_empty());
    assert!(after.is_visible(child_node));
    assert_eq!(after.body(child_node).as_deref(), Some("child note"));
    assert_eq!(after, fresh);
}
