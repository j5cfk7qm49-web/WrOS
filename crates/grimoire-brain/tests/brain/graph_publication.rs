#![cfg(test)]

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use grimoire_brain::graph::edges::{EdgeCommand, EdgeId};
use grimoire_brain::graph::fields::{DiagnosticKind, EntryId, FiniteNumber, Value};
use grimoire_brain::graph::items::{
    ItemGraph, Parent, PlacementId, PreparedCommand, create_item_command, delete_item_command,
    move_placement_command, place_existing_command, remove_placement_command, restore_item_command,
    undo_command,
};
use grimoire_brain::graph::publication::{
    Command, Domain, ENVELOPE_VERSION, GraphError, History, LegacyMember, LegacyRole, Subchange,
};
use grimoire_brain::graph::query::SavedDefinition;
use grimoire_brain::graph::taxonomy::{Relation, RelationId, TypeId};
use grimoire_brain::graph::{Creation, GraphOpId, LibraryId, Lifecycle, OperationId};
use grimoire_brain::library::{Edition, EditionKey};
use grimoire_brain::loro_store::PagedLoroStore;
use grimoire_brain::model::{Builtin, Change, Edit, FieldId, NodeId, OpId, Place};
use grimoire_brain::replica::{Replica, StoreError};
use grimoire_brain::review::{CardKey, Review, cards_for_text};
use grimoire_brain::schema::SavedQuery;
use grimoire_brain::storage::StorageError;

use crate::common::Store;

const DEVICE: u64 = 17;

const LIBRARY: LibraryId = LibraryId(361);

fn id(clock: u64) -> OpId {
    OpId {
        clock,
        device: DEVICE,
    }
}

fn node(clock: u64) -> NodeId {
    NodeId::Note(id(clock))
}

fn edit(clock: u64, change: Change) -> Edit {
    Edit {
        id: id(clock),
        dependencies: (clock > 1).then(|| id(clock - 1)).into_iter().collect(),
        change,
    }
}

fn create(clock: u64, text: &str) -> Edit {
    edit(
        clock,
        Change::CreateWithText {
            place: Place::default(),
            text: text.into(),
            tag: None,
        },
    )
}

fn command(history: &History, device: u64, legacy: Vec<LegacyMember>) -> Command {
    let (mut id, dependencies) = history.next_graph(device).unwrap();
    if let Some(last) = legacy.last() {
        id.clock = id.clock.max(last.id.clock + 1);
    }
    Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id,
        dependencies,
        legacy,
        changes: vec![Subchange::encode(Domain::Items, 1, &"session 1 fixture").unwrap()],
    }
}

fn member(edit: &Edit, role: LegacyRole) -> LegacyMember {
    LegacyMember { id: edit.id, role }
}

fn replay_journal(root: &Path, replica: &mut PagedLoroStore) {
    let mut paths: Vec<_> = fs::read_dir(root.join("journal"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "update")
        })
        .collect();
    paths.sort();
    for path in paths {
        let checked = fs::read(path).unwrap();
        replica.import(&checked[32..]).unwrap();
    }
}

fn publish(disk: &mut Store, prepared: &PreparedCommand) {
    disk.append_graph(&prepared.command, &prepared.legacy)
        .unwrap();
}

fn order(graph: &ItemGraph, parent: Parent) -> Vec<NodeId> {
    graph
        .children(parent)
        .iter()
        .map(|placement| placement.child)
        .collect()
}

/// Publishes a create, a reorder and a second placement under `parent`,
/// after its only child `first`. Returns the created note.
fn publish_placements(disk: &mut Store, device: u64, parent: NodeId, first: NodeId) -> NodeId {
    let history: History = disk.graph_history().unwrap();
    let created = create_item_command(
        &history,
        LIBRARY,
        device,
        Parent::Item(parent),
        Some(PlacementId::Legacy(first)),
        "Placed by RC36".into(),
        None,
    )
    .unwrap();
    publish(disk, &created);
    let item = created.created_item.unwrap();
    let placement = created.created_placement.unwrap();
    // Go back sees each step in the order this build shows.
    let moved = move_placement_command(
        &disk.graph_history().unwrap(),
        LIBRARY,
        device,
        placement,
        Parent::Item(parent),
        None,
    )
    .unwrap();
    publish(disk, &moved);
    assert_eq!(
        disk.project().unwrap().children(Some(parent)),
        [item, first],
        "the compatible order Go back reads"
    );
    let shared = place_existing_command(
        &disk.graph_history().unwrap(),
        LIBRARY,
        device,
        item,
        Parent::Root,
        None,
    )
    .unwrap();
    publish(disk, &shared);
    item
}

fn copy_checkpoint(root: &Path, restore: &Path) {
    fs::create_dir_all(restore.join("journal")).unwrap();
    for entry in fs::read_dir(root).unwrap().map(Result::unwrap) {
        let name = entry.file_name();
        let name = name.to_str().unwrap();
        if name == "CURRENT" || name.ends_with(".snapshot") {
            fs::copy(entry.path(), restore.join(name)).unwrap();
        }
    }
}

const LIB: LibraryId = LibraryId(9232);

const DEV_A: u64 = 123;

fn history_reads<T>(work: impl FnOnce() -> T) -> (T, u64) {
    let before = PagedLoroStore::graph_history_reads_on_this_thread();
    let value = work();
    (
        value,
        PagedLoroStore::graph_history_reads_on_this_thread() - before,
    )
}

#[test]
fn legacy_lift_keeps_ids_order_aliases_and_retained_alternatives() {
    let folder = tempfile::tempdir().unwrap();
    let mut disk = Store::open(folder.path(), DEVICE).unwrap();
    let today = NodeId::Today("2026-12-11".parse().unwrap());
    disk.append(edit(
        1,
        Change::Create {
            node: today,
            place: Place::default(),
        },
    ))
    .unwrap();
    disk.append(create(2, "Named root")).unwrap();
    for (clock, text, after) in [
        (3, "Left", None),
        (4, " right", Some(node(3))),
        (5, " last", Some(node(4))),
    ] {
        disk.append(edit(
            clock,
            Change::CreateWithText {
                place: Place {
                    parent: Some(today),
                    after,
                },
                text: text.into(),
                tag: None,
            },
        ))
        .unwrap();
    }
    for (clock, present) in [(6, true), (7, false), (8, true)] {
        disk.append(edit(
            clock,
            Change::SetLink {
                node: node(2),
                target: node(4),
                present,
            },
        ))
        .unwrap();
        let lift = disk.project().unwrap().lift_legacy();
        let edge = EdgeId::Legacy {
            from: node(2),
            to: node(4),
        };
        assert_eq!(
            lift.edges[&edge].edge.lifecycle,
            if present {
                Lifecycle::Live
            } else {
                Lifecycle::Removed
            }
        );
    }
    disk.append(edit(
        9,
        Change::Join {
            left: node(3),
            right: node(4),
        },
    ))
    .unwrap();
    disk.append(edit(
        10,
        Change::EditText {
            token: id(4),
            text: " alternate".into(),
        },
    ))
    .unwrap();
    let field = FieldId::Builtin {
        tag: Builtin::Book,
        slot: 1,
    };
    let tag = NodeId::Builtin(Builtin::Book);
    disk.append(edit(
        11,
        Change::SetTag {
            node: node(3),
            tag,
            present: true,
        },
    ))
    .unwrap();
    let mut other = PagedLoroStore::new(99).unwrap();
    replay_journal(folder.path(), &mut other);
    let remote_field = OpId {
        clock: 12,
        device: 99,
    };
    let remote = other
        .append(Edit {
            id: remote_field,
            dependencies: [id(11)].into(),
            change: Change::SetField {
                node: node(3),
                field,
                value: Some("unknown year".into()),
            },
        })
        .unwrap();
    disk.append(edit(
        12,
        Change::SetField {
            node: node(3),
            field,
            value: Some("0012".into()),
        },
    ))
    .unwrap();
    disk.import(&remote).unwrap();
    let remote_text = OpId {
        clock: 13,
        device: 99,
    };
    disk.import(
        &other
            .append(Edit {
                id: remote_text,
                dependencies: [id(9)].into(),
                change: Change::EditText {
                    token: id(4),
                    text: " other".into(),
                },
            })
            .unwrap(),
    )
    .unwrap();
    let legacy_queries = [
        SavedQuery::Text("some phrase".into()),
        SavedQuery::Tagged(tag),
        SavedQuery::Field {
            field,
            value: "0012".into(),
        },
        SavedQuery::LinksTo(node(4)),
        SavedQuery::LinksFrom(node(2)),
    ];
    for (slot, query) in legacy_queries.into_iter().enumerate() {
        let clock = 13 + slot as u64;
        disk.append(edit(
            clock,
            Change::SetSearch {
                node: node(2),
                query: Some(query.clone()),
            },
        ))
        .unwrap();
        assert_eq!(
            disk.project().unwrap().lift_legacy().queries[&node(2)][0].value,
            Some(SavedDefinition::from(query))
        );
    }
    let before = disk.graph_history().unwrap().v1_snapshot().unwrap();
    disk.checkpoint().unwrap();
    drop(disk);

    let reopened = Store::open(folder.path(), 27).unwrap();
    let snapshot = reopened.project().unwrap();
    assert_eq!(snapshot, before);
    assert_eq!(snapshot.children(None), [today, node(2)]);
    assert_eq!(snapshot.children(Some(today)), [node(3), node(5)]);
    assert_eq!(snapshot.links(node(2)), [node(3)]);
    let lift = snapshot.lift_legacy();
    assert_eq!(lift.aliases[&node(4)], node(3));
    assert_eq!(lift.items[&node(3)].body, "Left other");
    assert_eq!(lift.items[&node(3)].tokens[1].id, id(4));
    assert_eq!(lift.items[&node(3)].tokens[1].alternatives.len(), 2);
    assert_eq!(
        lift.placements[&PlacementId::Legacy(node(3))]
            .position
            .parent,
        Parent::Item(today)
    );
    assert_eq!(
        lift.placements[&PlacementId::Legacy(node(5))]
            .position
            .after,
        Some(PlacementId::Legacy(node(4)))
    );
    let companion = TypeId::LegacyCompanion(tag);
    assert_eq!(lift.fields[&(companion, field)].definition.name, "Year");
    for relation in [
        Relation::TagMembership { item: node(3), tag },
        Relation::TypeMembership {
            item: node(3),
            member_of: companion,
        },
    ] {
        assert_eq!(
            lift.assignments[&RelationId::Legacy(relation)].lifecycle,
            Lifecycle::Live
        );
    }
    let entry = &lift.entries[&EntryId::Legacy {
        item: node(3),
        field,
    }];
    assert_eq!(
        entry.versions[0].value.as_ref().unwrap().typed,
        Some(Value::Number(12.0.try_into().unwrap()))
    );
    assert_eq!(
        entry.versions[1]
            .value
            .as_ref()
            .unwrap()
            .original
            .as_deref(),
        Some("unknown year")
    );
    assert_eq!(entry.versions[1].origin, OperationId::Legacy(remote_field));
    assert_eq!(
        lift.diagnostics
            .iter()
            .map(|diagnostic| diagnostic.kind)
            .collect::<BTreeSet<_>>(),
        [DiagnosticKind::ValueConflict, DiagnosticKind::Unparseable].into()
    );
}

#[test]
fn legacy_library_review_undo_and_frozen_deletions_keep_their_meaning() {
    let folder = tempfile::tempdir().unwrap();
    let mut disk = Store::open(folder.path(), DEVICE).unwrap();
    let mut edition = Edition::new(
        serde_json::from_value(serde_json::json!({"title":"Estuary","type":"book"})).unwrap(),
        42,
    );
    edition.files.push(grimoire_brain::library::Media {
        sha256: "ab".repeat(32),
        size: 700,
        kind: grimoire_brain::library::MediaKind::Pdf,
        name: "estuary.pdf".into(),
    });
    disk.append(edit(
        1,
        Change::CreateWork {
            place: Place::default(),
            edition: edition.clone(),
        },
    ))
    .unwrap();
    let text = "What changed? :: The tide";
    let cards = cards_for_text(text, &[], id(2));
    disk.append(edit(
        2,
        Change::NoteCards {
            node: node(2),
            content: Box::new(Change::CreateWithText {
                place: Place {
                    parent: Some(node(1)),
                    after: None,
                },
                text: text.into(),
                tag: None,
            }),
            cards: cards.clone(),
            added_links: [node(1)].into(),
        },
    ))
    .unwrap();
    let review = Review::capture(
        CardKey {
            node: node(2),
            id: cards[0].id,
        },
        4,
        "2026-12-11T12:00:00-08:00".parse().unwrap(),
        None,
    )
    .unwrap();
    disk.append(edit(3, Change::ReviewCard { review })).unwrap();
    let deletion = disk.project().unwrap().delete_subtree(node(1)).unwrap();
    disk.append(edit(4, deletion)).unwrap();
    disk.append(edit(
        5,
        Change::CreateWithText {
            place: Place {
                parent: Some(node(1)),
                after: None,
            },
            text: "Surviving child".into(),
            tag: None,
        },
    ))
    .unwrap();
    let hidden = disk.project().unwrap().lift_legacy();
    assert_eq!(hidden.items[&node(2)].lifecycle, Lifecycle::Removed);
    assert_eq!(hidden.items[&node(5)].lifecycle, Lifecycle::Live);
    let mut restore = edit(6, Change::Restore { deletion: id(4) });
    restore.dependencies.insert(id(4));
    disk.append(restore).unwrap();
    disk.append(edit(
        7,
        Change::EditText {
            token: id(2),
            text: "wrong".into(),
        },
    ))
    .unwrap();
    disk.append(edit(8, Change::Undo { target: id(7) }))
        .unwrap();
    disk.checkpoint().unwrap();
    drop(disk);

    let reopened = Store::open(folder.path(), DEVICE).unwrap();
    let snapshot = reopened.project().unwrap();
    assert_eq!(snapshot.body(node(2)).as_deref(), Some(text));
    assert_eq!(snapshot.children(Some(node(1))), [node(2), node(5)]);
    assert_eq!(snapshot.saved_cards(node(2)), Some(cards.as_slice()));
    assert_eq!(
        snapshot.review_events().collect::<Vec<_>>(),
        [(id(3), &review)]
    );
    assert_eq!(
        snapshot.library_editions().collect::<Vec<_>>(),
        [(
            EditionKey {
                work: node(1),
                edition: id(1)
            },
            &edition
        )]
    );
    assert_eq!(snapshot.links(node(2)), [node(1)]);
}

#[test]
fn the_checked_file_publishes_both_parts_or_neither() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let mut disk = Store::open(root, DEVICE).unwrap();
    disk.append(create(1, "Before")).unwrap();
    let legacy = create(2, "Compatible words");
    let command = command(
        &disk.graph_history().unwrap(),
        DEVICE,
        vec![member(&legacy, LegacyRole::Canonical)],
    );
    let update = root.join("journal/00000000000000000002.update");
    fs::create_dir(&update).unwrap(); // Fail the rename after the temporary file was written.
    assert!(matches!(
        disk.append_graph(&command, std::slice::from_ref(&legacy)),
        Err(StorageError::Io(_))
    ));
    assert!(matches!(
        disk.graph_history(),
        Err(StorageError::ReopenRequired)
    ));
    drop(disk);
    fs::remove_dir(update).unwrap();
    let mut disk = Store::open(root, DEVICE).unwrap();
    assert_eq!(disk.recovery().quarantined.len(), 1);
    assert!(disk.graph_history().unwrap().commands.is_empty());
    assert_eq!(disk.project().unwrap().body(node(2)), None);

    assert!(
        !disk
            .append_graph(&command, std::slice::from_ref(&legacy))
            .unwrap()
            .is_empty()
    );
    assert!(
        disk.append_graph(&command, std::slice::from_ref(&legacy))
            .unwrap()
            .is_empty()
    );
    assert_eq!(fs::read_dir(root.join("journal")).unwrap().count(), 2);
    let mut different = legacy;
    different.change = Change::Move {
        node: node(1),
        place: Place::default(),
    };
    assert!(matches!(
        disk.append_graph(&command, &[different]),
        Err(StorageError::Store(StoreError::Graph(
            GraphError::ReusedId(_)
        )))
    ));
    let history = disk.graph_history().unwrap();
    assert_eq!(history.members[&id(2)], (command.id, LegacyRole::Canonical));
    assert_eq!(
        disk.project().unwrap().body(node(2)).as_deref(),
        Some("Compatible words")
    );
}

#[test]
fn missing_dependencies_and_failed_late_members_do_not_publish() {
    let folder = tempfile::tempdir().unwrap();
    let mut disk = Store::open(folder.path(), DEVICE).unwrap();
    let make = create(1, "Staged");
    let invalid = edit(2, Change::Undo { target: id(99) });
    let mut command = command(
        &disk.graph_history().unwrap(),
        DEVICE,
        vec![
            member(&make, LegacyRole::Canonical),
            member(&invalid, LegacyRole::Mirror),
        ],
    );
    assert!(
        disk.append_graph(&command, &[make.clone(), invalid])
            .is_err()
    );
    assert!(disk.graph_history().unwrap().legacy.is_empty());
    command.legacy.pop();
    command.dependencies.insert(OperationId::Graph(GraphOpId {
        clock: 2,
        device: 99,
    }));
    assert!(matches!(
        disk.append_graph(&command, &[make]),
        Err(StorageError::Store(StoreError::Graph(GraphError::Pending(
            _
        ))))
    ));
    assert_eq!(
        fs::read_dir(folder.path().join("journal")).unwrap().count(),
        0
    );
}

#[test]
fn graph_clock_and_dependencies_are_distinct_from_v1() {
    let folder = tempfile::tempdir().unwrap();
    let mut disk = Store::open(folder.path(), DEVICE).unwrap();
    let command = command(&disk.graph_history().unwrap(), DEVICE, Vec::new());
    disk.append_graph(&command, &[]).unwrap();
    disk.append(create(1, "Old writer")).unwrap();
    let state = disk.graph_history().unwrap();
    assert_eq!(command.id.clock, id(1).clock);
    let (next, dependencies) = state.next_graph(DEVICE).unwrap();
    assert_eq!(next.clock, 2);
    assert_eq!(
        dependencies,
        [OperationId::Legacy(id(1)), OperationId::Graph(command.id)].into()
    );
    assert_eq!(state.next_legacy(DEVICE).unwrap(), (id(2), [id(1)].into()));
    assert!(!state.members.contains_key(&id(1)));
    assert!(state.graph_pending.is_empty());
    assert!(OperationId::Graph(command.id) < OperationId::Legacy(id(2)));
    assert_ne!(OperationId::Graph(command.id), OperationId::Legacy(id(1)));
}

#[test]
fn finite_graph_numbers_round_trip_and_graph_field_ids_stay_out_of_v1() {
    use grimoire_brain::graph::Creation;
    use grimoire_brain::model::ModelError;

    let num = FiniteNumber::try_from(f64::from_bits(1)).unwrap();
    assert_eq!(
        serde_json::from_str::<FiniteNumber>(&serde_json::to_string(&num).unwrap()).unwrap(),
        num
    );
    assert_eq!(FiniteNumber::try_from(-0.0), FiniteNumber::try_from(0.0));
    assert!(FiniteNumber::try_from(f64::INFINITY).is_err());

    let mut replica = PagedLoroStore::new(DEVICE).unwrap();
    let field = FieldId::Graph(Creation {
        operation: GraphOpId {
            clock: 1,
            device: DEVICE,
        },
        slot: 0,
    });
    let write = edit(
        1,
        Change::SetSearch {
            node: node(1),
            query: Some(SavedQuery::Field {
                field,
                value: "unrepresentable".into(),
            }),
        },
    );
    assert!(matches!(
        replica.append(write),
        Err(StoreError::Model(ModelError::GraphFieldInLegacyEdit))
    ));
}

#[test]
fn unknown_envelopes_survive_checkpoint_but_graph_reads_report_the_version() {
    use loro::{ExportMode, LoroDoc};
    use sha2::{Digest, Sha256};
    let folder = tempfile::tempdir().unwrap();
    let original = LoroDoc::new();
    let record = r#"{"version":82,"replacement":"future format"}"#;
    let key = format!("{:x}", Sha256::digest(record.as_bytes()));
    original
        .get_map("brain-graph-commands-v1")
        .insert(&key, record)
        .unwrap();
    let mut disk = Store::open(folder.path(), DEVICE).unwrap();
    disk.import(&original.export(ExportMode::all_updates()).unwrap())
        .unwrap();
    disk.checkpoint().unwrap();
    drop(disk);
    let disk = Store::open(folder.path(), DEVICE).unwrap();
    assert!(disk.project().is_ok());
    assert!(matches!(
        disk.graph_history(),
        Err(StorageError::Store(StoreError::Graph(
            GraphError::UnsupportedEnvelope(82)
        )))
    ));
}

#[test]
#[ignore = "requires WROS_BRAIN_GO_BACK_BINARY pointing to the shipped RC35 Grimoire"]
fn shipped_rc35_round_trips_journal_only_and_checkpoint_stores() {
    use std::process::Command as Process;
    let binary = std::env::var_os("WROS_BRAIN_GO_BACK_BINARY").unwrap();
    for checkpoint in [false, true] {
        let scratch = tempfile::tempdir().unwrap();
        let home = scratch.path().join("home");
        let library = home.join("Documents/Commonplace");
        let root = library.join("store");
        fs::create_dir_all(library.parent().unwrap()).unwrap();
        let seed = scratch.path().join("seed");
        let mut source = Store::open(&seed.join("store"), DEVICE).unwrap();
        source.append(create(1, "From the shipped writer")).unwrap();
        drop(source);

        let old = |args: &[&Path]| {
            let output = Process::new(&binary)
                .env("HOME", &home)
                .env("XDG_DATA_HOME", home.join("data"))
                .env("XDG_CONFIG_HOME", home.join("config"))
                .env("XDG_CACHE_HOME", home.join("cache"))
                .args(["wros", "outline"])
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{:?}: {} {}",
                args,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).unwrap()
        };
        let seed_id = node(1).external_id();
        old(&[Path::new("recover"), &seed, Path::new(&seed_id)]);
        let device = fs::read_to_string(library.join("device-id"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let mut disk = Store::open(&root, device).unwrap();
        let legacy = disk.graph_history().unwrap();
        let snapshot = legacy.v1_snapshot().unwrap();
        let today = snapshot.children(None)[0];
        assert!(matches!(today, NodeId::Today(_)));
        let original = snapshot.children(Some(today))[0];
        assert_eq!(
            snapshot.body(original).as_deref(),
            Some("From the shipped writer")
        );
        assert!(legacy.commands.is_empty());

        let fresh_device = if device == DEVICE { DEVICE + 1 } else { DEVICE };
        let mut other = PagedLoroStore::new(fresh_device).unwrap();
        replay_journal(&root, &mut other);
        let field = FieldId::Builtin {
            tag: Builtin::Book,
            slot: 1,
        };
        let (id, dependencies) = legacy.next_legacy(device).unwrap();
        for (writer, value) in [(device, "1912"), (fresh_device, "1920")] {
            let change = Edit {
                id: OpId {
                    device: writer,
                    ..id
                },
                dependencies: dependencies.clone(),
                change: Change::SetField {
                    node: original,
                    field,
                    value: Some(value.into()),
                },
            };
            if writer == device {
                disk.append(change).unwrap();
            } else {
                disk.import(&other.append(change).unwrap()).unwrap();
            }
        }
        let conflicts = disk
            .project()
            .unwrap()
            .field_alternatives(original, field)
            .into_iter()
            .map(|value| value.map(str::to_owned))
            .collect::<Vec<_>>();
        assert_eq!(conflicts.len(), 1);
        // Real placement commands, as RC36 writes them: a create after the
        // shipped note, a reorder to the top and a second placement at the
        // root. Go back reads the compatible v1 order at each step.
        let created = create_item_command(
            &disk.graph_history().unwrap(),
            LIBRARY,
            device,
            Parent::Item(today),
            Some(PlacementId::Legacy(original)),
            "Placed by RC36".into(),
            None,
        )
        .unwrap();
        disk.append_graph(&created.command, &created.legacy)
            .unwrap();
        let placed = created.created_item.unwrap();
        let moved = move_placement_command(
            &disk.graph_history().unwrap(),
            LIBRARY,
            device,
            created.created_placement.unwrap(),
            Parent::Item(today),
            None,
        )
        .unwrap();
        disk.append_graph(&moved.command, &moved.legacy).unwrap();
        assert_eq!(
            disk.project().unwrap().children(Some(today)),
            [placed, original]
        );
        let shared = place_existing_command(
            &disk.graph_history().unwrap(),
            LIBRARY,
            device,
            placed,
            Parent::Root,
            None,
        )
        .unwrap();
        disk.append_graph(&shared.command, &shared.legacy).unwrap();
        let before_go_back: BTreeSet<OpId> = disk
            .graph_history()
            .unwrap()
            .legacy
            .keys()
            .copied()
            .collect();
        if checkpoint {
            // Prune covered journal files to force the checkpoint path.
            disk.checkpoint().unwrap();
            disk.checkpoint().unwrap();
            assert_eq!(fs::read_dir(root.join("journal")).unwrap().count(), 0);
        } else {
            assert!(!root.join("CURRENT").exists());
        }
        drop(disk);

        let original_id = original.external_id();
        assert_eq!(
            old(&[Path::new("show"), &library, Path::new(&original_id)]).trim(),
            "From the shipped writer"
        );
        let placed_id = placed.external_id();
        assert_eq!(
            old(&[Path::new("show"), &library, Path::new(&placed_id)]).trim(),
            "Placed by RC36"
        );
        // RC35's own `outline list` reads the same order under Today. A
        // shared placement has no v1 member, so RC35 lists the RC36 note
        // only there, never at the top level.
        let listed = old(&[Path::new("list"), &library]);
        let lines: Vec<&str> = listed.lines().collect();
        let today_id = today.external_id();
        let at = lines
            .iter()
            .position(|line| line.starts_with(&format!("{today_id}  ")))
            .unwrap_or_else(|| panic!("no Today in RC35's list:\n{listed}"));
        let under_today: Vec<&str> = lines[at + 1..]
            .iter()
            .take_while(|line| line.starts_with("  "))
            .filter(|line| !line.starts_with("    "))
            .map(|line| line.trim_start().split("  ").next().unwrap())
            .collect();
        assert_eq!(
            &under_today[..2],
            &[placed_id.as_str(), original_id.as_str()],
            "RC35's order:\n{listed}"
        );
        assert!(
            !lines
                .iter()
                .any(|line| line.starts_with(&format!("{placed_id}  "))),
            "RC35's top level:\n{listed}"
        );
        let recovered = old(&[Path::new("recover"), &seed, Path::new(&seed_id)]);
        assert!(recovered.contains("Recovered the note"));
        old(&[Path::new("checkpoint"), &library]);
        old(&[Path::new("checkpoint"), &library]);
        assert_eq!(fs::read_dir(root.join("journal")).unwrap().count(), 0);

        let restore = scratch.path().join("isolated-restore");
        fs::create_dir_all(restore.join("journal")).unwrap();
        for entry in fs::read_dir(&root).unwrap().map(Result::unwrap) {
            let name = entry.file_name();
            let name = name.to_str().unwrap();
            if name == "CURRENT" || name.ends_with(".snapshot") {
                fs::copy(entry.path(), restore.join(name)).unwrap();
            }
        }
        let restore_device = DEVICE + if device == DEVICE + 2 { 3 } else { 2 };
        let mut restored = Store::open(&restore, restore_device).unwrap();
        let history = restored.graph_history().unwrap();
        assert_eq!(history.library, Some(LIBRARY));
        for prepared in [&created, &moved, &shared] {
            assert_eq!(history.commands[&prepared.command.id], prepared.command);
            for edit in &prepared.legacy {
                assert_eq!(history.members[&edit.id].0, prepared.command.id);
            }
        }
        // RC35's own recover edit is plain v1 history, not a graph member.
        let go_back: Vec<OpId> = history
            .legacy
            .keys()
            .copied()
            .filter(|id| !before_go_back.contains(id))
            .collect();
        assert!(!go_back.is_empty());
        assert!(go_back.iter().all(|id| !history.members.contains_key(id)));
        // RC36 still opens the Outline from what RC35 wrote.
        let graph = ItemGraph::replay(&history).expect("RC36 reads the Outline after Go back");
        let under_today: Vec<NodeId> = graph
            .children(Parent::Item(today))
            .iter()
            .map(|placement| placement.child)
            .collect();
        assert_eq!(&under_today[..2], &[placed, original]);
        assert!(
            graph
                .children(Parent::Root)
                .iter()
                .any(|placement| placement.child == placed)
        );
        let project = restored.project().unwrap();
        assert_eq!(&project.children(Some(today))[..2], &[placed, original]);
        assert_eq!(
            project
                .field_alternatives(original, field)
                .into_iter()
                .map(|value| value.map(str::to_owned))
                .collect::<Vec<_>>(),
            conflicts
        );
        let next = command(&history, restore_device, Vec::new());
        assert!(
            next.dependencies
                .contains(&OperationId::Graph(shared.command.id))
        );
        assert!(
            go_back
                .iter()
                .any(|id| next.dependencies.contains(&OperationId::Legacy(*id)))
        );
        // An envelope-only command still publishes after the restore.
        restored.append_graph(&next, &[]).unwrap();
    }
}

#[test]
fn placement_commands_replay_after_reopen_and_checkpoint_restore_r112() {
    for checkpoint in [false, true] {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("store");
        let mut disk = Store::open(&root, DEVICE).unwrap();
        let page = OpId {
            clock: 1,
            device: DEVICE,
        };
        disk.append(Edit {
            id: page,
            dependencies: Default::default(),
            change: Change::CreateWithText {
                place: Place::default(),
                text: "Page".into(),
                tag: None,
            },
        })
        .unwrap();
        let page = NodeId::Note(page);
        let first = OpId {
            clock: 2,
            device: DEVICE,
        };
        disk.append(Edit {
            id: first,
            dependencies: [OpId {
                clock: 1,
                device: DEVICE,
            }]
            .into(),
            change: Change::CreateWithText {
                place: Place {
                    parent: Some(page),
                    after: None,
                },
                text: "From the shipped writer".into(),
                tag: None,
            },
        })
        .unwrap();
        let first = NodeId::Note(first);
        let item = publish_placements(&mut disk, DEVICE, page, first);
        if checkpoint {
            disk.checkpoint().unwrap();
            disk.checkpoint().unwrap();
            assert_eq!(fs::read_dir(root.join("journal")).unwrap().count(), 0);
        } else {
            assert!(!root.join("CURRENT").exists());
        }
        drop(disk);

        // Reopen as this build does, then from the checkpoint files alone.
        let reopened = Store::open(&root, DEVICE).unwrap();
        let mut stores = vec![reopened];
        if checkpoint {
            let restore = scratch.path().join("isolated-restore");
            copy_checkpoint(&root, &restore);
            stores.push(Store::open(&restore, DEVICE + 2).unwrap());
        }
        for store in &stores {
            let history = store.graph_history().unwrap();
            assert_eq!(history.library, Some(LIBRARY));
            let graph = ItemGraph::replay(&history).expect("the Outline reads it");
            assert_eq!(order(&graph, Parent::Item(page)), [item, first]);
            assert!(order(&graph, Parent::Root).contains(&item));
            assert_eq!(store.project().unwrap().children(Some(page)), [item, first]);
        }
    }
}

/// Why the shipped fixture changed: its old Items payload was a string,
/// which the Outline cannot read once it is in the library.
#[test]
fn the_old_opaque_items_payload_stops_the_outline_r112() {
    let scratch = tempfile::tempdir().unwrap();
    let mut disk = Store::open(&scratch.path().join("store"), DEVICE).unwrap();
    let history = disk.graph_history().unwrap();
    let (id, dependencies) = history.next_graph(DEVICE).unwrap();
    let opaque = Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id,
        dependencies,
        legacy: Vec::new(),
        changes: vec![Subchange::encode(Domain::Items, 1, &"session 1 fixture").unwrap()],
    };
    disk.append_graph(&opaque, &[]).unwrap();
    assert!(ItemGraph::replay(&disk.graph_history().unwrap()).is_err());
}

/// `Journal::append_graph` reads history once (not twice), and
/// `Journal::append_graph_with` reuses a validated `History` with zero extra
/// document reads.
#[test]
fn journal_append_graph_and_append_graph_with_history_reads_r123() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), DEV_A).unwrap();

    let (mut history, init_reads) = history_reads(|| store.graph_history().unwrap());
    assert_eq!(init_reads, 1);

    // Direct `append_graph` reads history once instead of twice.
    let prepared1 = create_item_command(
        &history,
        LIB,
        DEV_A,
        Parent::Root,
        None,
        "First".into(),
        None,
    )
    .unwrap();
    let (_, append_reads) = history_reads(|| {
        store
            .append_graph(&prepared1.command, &prepared1.legacy)
            .unwrap()
    });
    assert_eq!(append_reads, 1);
    history
        .advance_graph(prepared1.command, prepared1.legacy)
        .unwrap();

    // `append_graph_with` reuses the validated `History` with zero reads.
    let prepared2 = create_item_command(
        &history,
        LIB,
        DEV_A,
        Parent::Root,
        None,
        "Second".into(),
        None,
    )
    .unwrap();
    let (_, append_with_reads) = history_reads(|| {
        store
            .append_graph_with(&history, &prepared2.command, &prepared2.legacy)
            .unwrap()
    });
    assert_eq!(append_with_reads, 0);
    history
        .advance_graph(prepared2.command, prepared2.legacy)
        .unwrap();

    assert_eq!(history, store.graph_history().unwrap());
}

/// Incrementally advancing `History` with `advance_legacy` and `advance_graph`
/// produces the exact same `History` as a fresh full `graph_history()` read
/// after a mix of plain v1 edits and graph commands.
#[test]
fn advanced_history_equals_fresh_full_read_after_mixed_edits_r123() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), DEV_A).unwrap();
    let mut advanced = store.graph_history().unwrap();

    let append_v1 = |store: &mut Store,
                     advanced: &mut grimoire_brain::graph::publication::History,
                     change: Change| {
        let (id, dependencies) = advanced.next_legacy(DEV_A).unwrap();
        let edit = Edit {
            id,
            dependencies,
            change,
        };
        store.append(edit.clone()).unwrap();
        advanced.advance_legacy(edit).unwrap();
        assert_eq!(*advanced, store.graph_history().unwrap());
        id
    };

    let append_cmd = |store: &mut Store,
                      advanced: &mut grimoire_brain::graph::publication::History,
                      command: Command,
                      legacy: Vec<Edit>| {
        store
            .append_graph_with(advanced, &command, &legacy)
            .unwrap();
        advanced.advance_graph(command, legacy).unwrap();
        assert_eq!(*advanced, store.graph_history().unwrap());
    };

    // Plain v1 creates, text edits, move, link, delete, restore, undo.
    let a_op = append_v1(
        &mut store,
        &mut advanced,
        Change::CreateWithText {
            place: Place::default(),
            text: "A".into(),
            tag: None,
        },
    );
    let a = NodeId::Note(a_op);
    let b_op = append_v1(
        &mut store,
        &mut advanced,
        Change::CreateWithText {
            place: Place {
                parent: None,
                after: Some(a),
            },
            text: "B".into(),
            tag: None,
        },
    );
    let b = NodeId::Note(b_op);
    let tok = append_v1(
        &mut store,
        &mut advanced,
        Change::InsertText {
            node: a,
            after: Some(a_op),
            text: " updated".into(),
        },
    );
    let _ = append_v1(
        &mut store,
        &mut advanced,
        Change::EditText {
            token: tok,
            text: " edited".into(),
        },
    );
    let del_op = append_v1(
        &mut store,
        &mut advanced,
        Change::Delete {
            members: BTreeSet::from([b]),
        },
    );
    let _ = append_v1(
        &mut store,
        &mut advanced,
        Change::Restore { deletion: del_op },
    );

    // Graph create, place existing, move, remove, delete, restore, undo.
    let created = create_item_command(
        &advanced,
        LIB,
        DEV_A,
        Parent::Root,
        Some(PlacementId::Legacy(a)),
        "C".into(),
        None,
    )
    .unwrap();
    let c = created.created_item.unwrap();
    let c_place = created.created_placement.unwrap();
    append_cmd(&mut store, &mut advanced, created.command, created.legacy);

    // Interleave another plain v1 edit after graph commands exist.
    let _ = append_v1(
        &mut store,
        &mut advanced,
        Change::SetLink {
            node: a,
            target: c,
            present: true,
        },
    );

    let placed = place_existing_command(&advanced, LIB, DEV_A, c, Parent::Item(b), None).unwrap();
    let extra_place = placed.created_placement.unwrap();
    append_cmd(&mut store, &mut advanced, placed.command, placed.legacy);

    let moved = move_placement_command(
        &advanced,
        LIB,
        DEV_A,
        c_place,
        Parent::Root,
        Some(PlacementId::Legacy(b)),
    )
    .unwrap();
    append_cmd(&mut store, &mut advanced, moved.command, moved.legacy);

    let removed = remove_placement_command(&advanced, LIB, DEV_A, extra_place).unwrap();
    let remove_id = removed.command.id;
    append_cmd(&mut store, &mut advanced, removed.command, removed.legacy);

    let undone = undo_command(&advanced, LIB, DEV_A, OperationId::Graph(remove_id)).unwrap();
    append_cmd(&mut store, &mut advanced, undone.command, undone.legacy);

    let deleted = delete_item_command(&advanced, LIB, DEV_A, c).unwrap();
    let delete_id = deleted.command.id;
    append_cmd(&mut store, &mut advanced, deleted.command, deleted.legacy);

    let restored =
        restore_item_command(&advanced, LIB, DEV_A, c, OperationId::Graph(delete_id)).unwrap();
    append_cmd(&mut store, &mut advanced, restored.command, restored.legacy);

    // Graph edge command (triggers the EdgeState check in prepare_graph_with).
    let (edge_cmd_id, edge_deps) = advanced.next_graph(DEV_A).unwrap();
    let edge_cmd = Command {
        version: ENVELOPE_VERSION,
        library: LIB,
        id: edge_cmd_id,
        dependencies: edge_deps,
        changes: vec![
            EdgeCommand::CreateKind {
                id: Creation {
                    operation: edge_cmd_id,
                    slot: 0,
                },
                label: "Supports".into(),
            }
            .to_subchange()
            .unwrap(),
        ],
        legacy: Vec::new(),
    };
    append_cmd(&mut store, &mut advanced, edge_cmd, Vec::new());

    // Final graph replay from the incrementally advanced history matches a
    // fresh full read of the journal.
    let fresh = store.graph_history().unwrap();
    assert_eq!(advanced, fresh);
    assert_eq!(
        ItemGraph::replay(&advanced).unwrap(),
        ItemGraph::replay(&fresh).unwrap()
    );
}

#[cfg(feature = "runtime")]
mod runtime_counts {
    use std::fs;
    use std::path::Path;

    use grimoire_brain::bounded_store::PagedBrain;
    use grimoire_brain::graph::items::PlacementId;
    use grimoire_brain::model::Place;

    use super::history_reads;

    const DEVICE: u64 = 123;
    const OTHER: u64 = 456;

    fn updates(root: &Path) -> Vec<Vec<u8>> {
        let mut paths: Vec<_> = fs::read_dir(root.join("journal"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "update"))
            .collect();
        paths.sort();
        paths
            .into_iter()
            .map(|path| fs::read(path).unwrap()[32..].to_vec())
            .collect()
    }

    /// One Outline placement edit reads the journal history at most once when
    /// cold and zero times once warm, while reload and import still run full
    /// validation.
    #[test]
    fn outline_placement_edit_reads_history_once_r123() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("store");
        let mut brain = PagedBrain::open(&root, DEVICE).unwrap();
        let a = brain.create_note_with_text(Place::default(), "A").unwrap();
        let b = brain.create_note_with_text(Place::default(), "B").unwrap();
        let c = brain.create_note_with_text(Place::default(), "C").unwrap();
        brain.place_existing(c, Some(a), None).unwrap();
        drop(brain);

        // Cold open + first placement edit: exactly 1 full history read.
        let mut brain = PagedBrain::open(&root, DEVICE).unwrap();
        let (_, cold_reads) = history_reads(|| {
            brain
                .move_placement(PlacementId::Legacy(b), None, None)
                .unwrap()
        });
        assert_eq!(
            cold_reads, 1,
            "cold placement edit should read history once, not re-read in prepare_graph"
        );

        // Subsequent placement edits on a warm cache: 0 full history reads.
        let (placed, warm_place_reads) =
            history_reads(|| brain.place_existing(b, Some(a), None).unwrap());
        assert_eq!(
            warm_place_reads, 0,
            "warm place_existing should reuse cached history"
        );

        let (removed, warm_remove_reads) =
            history_reads(|| brain.remove_placement(placed.placement.unwrap()).unwrap());
        assert_eq!(
            warm_remove_reads, 0,
            "warm remove_placement should reuse cached history"
        );

        let (_, warm_undo_reads) =
            history_reads(|| brain.undo_change(removed.undo.unwrap()).unwrap());
        assert_eq!(
            warm_undo_reads, 0,
            "warm undo_change should reuse cached history"
        );

        // Import from another device invalidates the cached history, so the
        // next graph read performs full validation (1 read).
        let peer_dir = tempfile::tempdir().unwrap();
        let peer_root = peer_dir.path().join("peer");
        let mut peer = PagedBrain::open(&peer_root, OTHER).unwrap();
        for update in updates(&root) {
            peer.import(&update).unwrap();
        }
        let before_count = updates(&peer_root).len();
        peer.create_note_with_text(Place::default(), "From peer")
            .unwrap();
        let peer_updates = updates(&peer_root);
        for update in &peer_updates[before_count..] {
            brain.import(update).unwrap();
        }
        let (_, post_import_reads) =
            history_reads(|| brain.outline_children(None, 0, 120).unwrap());
        assert_eq!(
            post_import_reads, 1,
            "import must trigger full history validation on the next graph read"
        );

        // Reloading from disk starts cold and validates once on the next edit.
        drop(brain);
        let mut reloaded = PagedBrain::open(&root, DEVICE).unwrap();
        let (_, reload_reads) = history_reads(|| {
            reloaded
                .move_placement(PlacementId::Legacy(b), None, Some(PlacementId::Legacy(a)))
                .unwrap()
        });
        assert_eq!(
            reload_reads, 1,
            "reload must trigger full history validation on the next edit"
        );
    }
}
