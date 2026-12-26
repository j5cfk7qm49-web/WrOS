#![cfg(test)]
//! Integration tests for Brain session 7: bounded history replay, domain
//! payload version checks, unknown envelope carrying, atomic cache generation
//! activation, reader pinning, and recovery from cache loss, concurrent saves,
//! mid-rebuild restarts, and low disk space.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{FixedOffset, TimeZone};
use grimoire_brain::graph::edges::{
    Direction, EDGE_PAYLOAD_VERSION, EdgeCommand, EdgeId, EdgeKind,
};
use grimoire_brain::graph::fields::{
    Cardinality, Choice, ChoiceId, EntryId, FIELDS_PAYLOAD_VERSION, FieldBinding, FieldCommand,
    FieldDefinition, Restrictions, StoredValue, Value, ValueKind,
};
use grimoire_brain::graph::items::{
    ItemStatus, OrderKey, PAYLOAD_VERSION as ITEM_PAYLOAD_VERSION, Parent, Placement,
    PlacementCommand, PlacementId, Position, move_placement_command,
};
use grimoire_brain::graph::projection::rebuild::{
    BoundedRebuilder, CacheHealth, GenerationBackend, GenerationManager, RebuildConfig,
    RebuildError, RebuildPhase, ReferenceBackend, SpaceBudget, SpaceChecker, StepOutcome,
    StoredIndexStatus,
};
use grimoire_brain::graph::projection::{IndexStatus, ProjectionError, ReadRevision};
use grimoire_brain::graph::publication::{
    Command, Domain, ENVELOPE_VERSION, GraphError, LegacyMember, LegacyRole, Subchange,
};
use grimoire_brain::graph::query::{CancelHandle, Limits, SavedDefinition};
use grimoire_brain::graph::taxonomy::{
    Relation, RelationId, TAXONOMY_PAYLOAD_VERSION, TagId, TaxonomyCommand, TypeId,
};
use grimoire_brain::graph::{Creation, GraphOpId, LibraryId, Lifecycle, OperationId};
use grimoire_brain::library::{Bibliography, Edition, EditionKey};
use grimoire_brain::model::{Change, Edit, FieldId, NodeId, OpId, Place};
use grimoire_brain::replica::StoreError;
use grimoire_brain::review::{CardKey, Review, cards_for_text};
use grimoire_brain::schema::SavedQuery;
use grimoire_brain::storage::StorageError;
use loro::{ExportMode, LoroDoc};
use sha2::{Digest, Sha256};

use crate::common::{Store, note_by, op_by};

const DEVICE: u64 = 42;

const LIBRARY: LibraryId = LibraryId(707);

struct MockSpaceChecker {
    available: Arc<AtomicU64>,
}

impl MockSpaceChecker {
    fn new(bytes: u64) -> (Arc<Self>, Arc<AtomicU64>) {
        let available = Arc::new(AtomicU64::new(bytes));
        (
            Arc::new(Self {
                available: Arc::clone(&available),
            }),
            available,
        )
    }
}

impl SpaceChecker for MockSpaceChecker {
    fn available_bytes(&self, _path: &Path) -> io::Result<u64> {
        Ok(self.available.load(Ordering::SeqCst))
    }
}

fn op(clock: u64) -> OpId {
    OpId {
        clock,
        device: DEVICE,
    }
}

fn node(clock: u64) -> NodeId {
    NodeId::Note(op(clock))
}

fn create_note(clock: u64, deps: BTreeSet<OpId>, text: &str) -> Edit {
    Edit {
        id: op(clock),
        dependencies: deps,
        change: Change::CreateWithText {
            place: Place::default(),
            text: text.to_string(),
            tag: None,
        },
    }
}

fn seed_journal(dir: &Path, count: u64) -> Store {
    let mut store = Store::open(dir, DEVICE).unwrap();
    let mut prev: Option<OpId> = None;
    for clock in 1..=count {
        let deps = prev.into_iter().collect();
        let edit = create_note(clock, deps, &format!("Note {clock}"));
        prev = Some(edit.id);
        store.append(edit).unwrap();
    }
    store
}

fn default_config(batch_size: usize) -> RebuildConfig {
    RebuildConfig {
        batch_size,
        default_library: LIBRARY,
        ..RebuildConfig::default()
    }
}

struct AmpleSpace;

impl SpaceChecker for AmpleSpace {
    fn available_bytes(&self, _path: &Path) -> io::Result<u64> {
        Ok(512 * 1024 * 1024)
    }
}

fn note_edit(clock: u64) -> Edit {
    Edit {
        id: op(clock),
        dependencies: if clock > 1 {
            [op(clock - 1)].into()
        } else {
            BTreeSet::new()
        },
        change: Change::CreateWithText {
            place: Place::default(),
            text: format!("Note {clock}"),
            tag: None,
        },
    }
}

fn seed(dir: &Path, count: u64) -> Store {
    let mut store = Store::open(dir, DEVICE).unwrap();
    for clock in 1..=count {
        store.append(note_edit(clock)).unwrap();
    }
    store
}

fn config(batch_size: usize) -> RebuildConfig {
    RebuildConfig {
        batch_size,
        default_library: LIBRARY,
        ..RebuildConfig::default()
    }
}

fn step_until(rebuilder: &mut BoundedRebuilder<'_, ReferenceBackend>, phase: RebuildPhase) {
    let cancel = CancelHandle::default();
    while rebuilder.phase() != phase {
        match rebuilder.step(&cancel).unwrap() {
            StepOutcome::Progressed(_) => {}
            StepOutcome::Completed(_) => panic!("finished before {phase:?}"),
        }
    }
}

#[cfg(feature = "runtime")]
use grimoire_brain::graph::projection::rebuild::SqliteBackend;

const DEVICE_A: u64 = 11;

const DEVICE_B: u64 = 22;

struct FixtureMetadata {
    nodes: Vec<NodeId>,
    editions: Vec<EditionKey>,
}

fn build_section3_fixture(dir: &Path) -> FixtureMetadata {
    let mut store_a = Store::open(dir, DEVICE_A).unwrap();
    let mut shared_bytes = Vec::new();
    let mut nodes = Vec::new();
    let mut editions = Vec::new();

    let mut append_a = |store: &mut Store, edit: Edit| {
        let bytes = store.append(edit).unwrap();
        shared_bytes.push(bytes);
    };

    let n1 = op_by(DEVICE_A, 1);
    append_a(
        &mut store_a,
        Edit {
            id: n1,
            dependencies: BTreeSet::new(),
            change: Change::CreateWithText {
                place: Place::default(),
                text: "Type A item".into(),
                tag: None,
            },
        },
    );
    nodes.push(NodeId::Note(n1));

    let n2 = op_by(DEVICE_A, 2);
    append_a(
        &mut store_a,
        Edit {
            id: n2,
            dependencies: [n1].into(),
            change: Change::CreateWithText {
                place: Place {
                    parent: None,
                    after: Some(NodeId::Note(n1)),
                },
                text: "Type B item".into(),
                tag: None,
            },
        },
    );
    nodes.push(NodeId::Note(n2));

    let multi_card_text = "Cards: {{c1::alpha}} {{c2::beta}} {{c3::gamma}} {{c4::delta}}";
    let n3 = op_by(DEVICE_A, 3);
    append_a(
        &mut store_a,
        Edit {
            id: n3,
            dependencies: [n2].into(),
            change: Change::CreateWithText {
                place: Place {
                    parent: None,
                    after: Some(NodeId::Note(n2)),
                },
                text: multi_card_text.into(),
                tag: None,
            },
        },
    );
    nodes.push(NodeId::Note(n3));

    let n3_cards = cards_for_text(multi_card_text, &[], n3);
    assert!(n3_cards.len() >= 4, "expected >=4 cards on note 3");
    let rev_op = op_by(DEVICE_A, 4);
    let offset = FixedOffset::east_opt(0).unwrap();
    append_a(
        &mut store_a,
        Edit {
            id: rev_op,
            dependencies: [n3].into(),
            change: Change::ReviewCard {
                review: Review {
                    card: CardKey {
                        node: NodeId::Note(n3),
                        id: n3_cards[0].id,
                    },
                    grade: 3,
                    rating_map: 1,
                    observed_at: offset.timestamp_opt(1_700_000_000, 0).unwrap(),
                    effective_at: 1_700_000_000,
                },
            },
        },
    );

    let n5 = op_by(DEVICE_A, 5);
    append_a(
        &mut store_a,
        Edit {
            id: n5,
            dependencies: [rev_op].into(),
            change: Change::CreateWithText {
                place: Place {
                    parent: None,
                    after: Some(NodeId::Note(n3)),
                },
                text: "Deleted then restored".into(),
                tag: None,
            },
        },
    );
    nodes.push(NodeId::Note(n5));

    let del5 = op_by(DEVICE_A, 6);
    append_a(
        &mut store_a,
        Edit {
            id: del5,
            dependencies: [n5].into(),
            change: Change::Delete {
                members: [NodeId::Note(n5)].into(),
            },
        },
    );

    let rest5 = op_by(DEVICE_A, 7);
    append_a(
        &mut store_a,
        Edit {
            id: rest5,
            dependencies: [del5].into(),
            change: Change::Restore { deletion: del5 },
        },
    );

    let n8 = op_by(DEVICE_A, 8);
    append_a(
        &mut store_a,
        Edit {
            id: n8,
            dependencies: [rest5].into(),
            change: Change::CreateWithText {
                place: Place {
                    parent: None,
                    after: Some(NodeId::Note(n5)),
                },
                text: "Undo-of-undo note".into(),
                tag: None,
            },
        },
    );
    nodes.push(NodeId::Note(n8));

    let undo8 = op_by(DEVICE_A, 9);
    append_a(
        &mut store_a,
        Edit {
            id: undo8,
            dependencies: [n8].into(),
            change: Change::Undo { target: n8 },
        },
    );

    let redo8 = op_by(DEVICE_A, 10);
    append_a(
        &mut store_a,
        Edit {
            id: redo8,
            dependencies: [undo8].into(),
            change: Change::Undo { target: undo8 },
        },
    );

    let n11 = op_by(DEVICE_A, 11);
    let mut bib = Bibliography::new();
    bib.insert("title".into(), "The Great Essay".into());
    bib.insert("type".into(), "book".into());
    bib.insert("edition".into(), "1st".into());
    let edition = Edition::new(bib, 1_700_000_100);
    append_a(
        &mut store_a,
        Edit {
            id: n11,
            dependencies: [redo8].into(),
            change: Change::CreateWork {
                place: Place {
                    parent: None,
                    after: Some(NodeId::Note(n8)),
                },
                edition,
            },
        },
    );
    nodes.push(NodeId::Note(n11));
    editions.push(EditionKey {
        work: NodeId::Note(n11),
        edition: n11,
    });

    let n12 = op_by(DEVICE_A, 12);
    append_a(
        &mut store_a,
        Edit {
            id: n12,
            dependencies: [n11].into(),
            change: Change::CreateWithText {
                place: Place {
                    parent: None,
                    after: Some(NodeId::Note(n11)),
                },
                text: "Saved query note".into(),
                tag: None,
            },
        },
    );
    nodes.push(NodeId::Note(n12));

    let sq_op = op_by(DEVICE_A, 13);
    append_a(
        &mut store_a,
        Edit {
            id: sq_op,
            dependencies: [n12].into(),
            change: Change::SetSearch {
                node: NodeId::Note(n12),
                query: Some(SavedQuery::Text("alpha".into())),
            },
        },
    );

    let n14 = op_by(DEVICE_A, 14);
    append_a(
        &mut store_a,
        Edit {
            id: n14,
            dependencies: [sq_op].into(),
            change: Change::CreateWithText {
                place: Place {
                    parent: None,
                    after: Some(NodeId::Note(n12)),
                },
                text: "Doomed target".into(),
                tag: None,
            },
        },
    );
    nodes.push(NodeId::Note(n14));

    let dir_b = tempfile::tempdir().unwrap();
    let mut store_b = Store::open(dir_b.path(), DEVICE_B).unwrap();
    for bytes in &shared_bytes {
        store_b.import(bytes).unwrap();
    }

    let del14 = op_by(DEVICE_A, 15);
    let del14_bytes = store_a
        .append(Edit {
            id: del14,
            dependencies: [n14].into(),
            change: Change::Delete {
                members: [NodeId::Note(n14)].into(),
            },
        })
        .unwrap();

    let edit14_b = op_by(DEVICE_B, 15);
    let b1 = store_b
        .append(Edit {
            id: edit14_b,
            dependencies: [n14].into(),
            change: Change::EditText {
                token: n14,
                text: "Concurrent edit on deleted note".into(),
            },
        })
        .unwrap();
    let move5_b = op_by(DEVICE_B, 16);
    let b2 = store_b
        .append(Edit {
            id: move5_b,
            dependencies: [edit14_b].into(),
            change: Change::Move {
                node: NodeId::Note(n5),
                place: Place {
                    parent: None,
                    after: Some(NodeId::Note(n1)),
                },
            },
        })
        .unwrap();
    store_a.import(&b1).unwrap();
    store_a.import(&b2).unwrap();

    let hist = store_a.graph_history().unwrap();
    let prepared_move = move_placement_command(
        &hist,
        LIBRARY,
        DEVICE_A,
        PlacementId::Legacy(NodeId::Note(n3)),
        Parent::Root,
        Some(PlacementId::Legacy(NodeId::Note(n1))),
    )
    .unwrap();
    let move_bytes = store_a
        .append_graph(&prepared_move.command, &prepared_move.legacy)
        .unwrap();

    let ty_a = TypeId::Item(NodeId::Note(n1));
    let ty_b = TypeId::Item(NodeId::Note(n2));
    let tag_a: TagId = NodeId::Note(n1);
    let tag_b: TagId = NodeId::Note(n2);

    let (tax_mem_id, deps) = store_a
        .graph_history()
        .unwrap()
        .next_graph(DEVICE_A)
        .unwrap();
    let tax_mem_cmd = Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id: tax_mem_id,
        dependencies: deps,
        changes: vec![
            Subchange::encode(
                Domain::Taxonomy,
                TAXONOMY_PAYLOAD_VERSION,
                &TaxonomyCommand::AddAssignment {
                    id: RelationId::Created(Creation {
                        operation: tax_mem_id,
                        slot: 0,
                    }),
                    relation: Relation::TypeMembership {
                        item: NodeId::Note(n3),
                        member_of: ty_a,
                    },
                    observed: BTreeSet::new(),
                },
            )
            .unwrap(),
            Subchange::encode(
                Domain::Taxonomy,
                TAXONOMY_PAYLOAD_VERSION,
                &TaxonomyCommand::AddAssignment {
                    id: RelationId::Created(Creation {
                        operation: tax_mem_id,
                        slot: 1,
                    }),
                    relation: Relation::TypeMembership {
                        item: NodeId::Note(n3),
                        member_of: ty_b,
                    },
                    observed: BTreeSet::new(),
                },
            )
            .unwrap(),
        ],
        legacy: Vec::new(),
    };
    let bytes = store_a.append_graph(&tax_mem_cmd, &[]).unwrap();
    store_b.import(&del14_bytes).unwrap();
    store_b.import(&move_bytes).unwrap();
    store_b.import(&bytes).unwrap();

    let (cyc_a_id, deps_a) = store_a
        .graph_history()
        .unwrap()
        .next_graph(DEVICE_A)
        .unwrap();
    let cyc_a = Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id: cyc_a_id,
        dependencies: deps_a,
        changes: vec![
            Subchange::encode(
                Domain::Taxonomy,
                TAXONOMY_PAYLOAD_VERSION,
                &TaxonomyCommand::AddAssignment {
                    id: RelationId::Created(Creation {
                        operation: cyc_a_id,
                        slot: 0,
                    }),
                    relation: Relation::TypeExtension {
                        child: ty_a,
                        parent: ty_b,
                    },
                    observed: BTreeSet::new(),
                },
            )
            .unwrap(),
            Subchange::encode(
                Domain::Taxonomy,
                TAXONOMY_PAYLOAD_VERSION,
                &TaxonomyCommand::AddAssignment {
                    id: RelationId::Created(Creation {
                        operation: cyc_a_id,
                        slot: 1,
                    }),
                    relation: Relation::TagParentage {
                        child: tag_a,
                        parent: tag_b,
                    },
                    observed: BTreeSet::new(),
                },
            )
            .unwrap(),
        ],
        legacy: Vec::new(),
    };
    store_a.append_graph(&cyc_a, &[]).unwrap();

    let (cyc_b_id, deps_b) = store_b
        .graph_history()
        .unwrap()
        .next_graph(DEVICE_B)
        .unwrap();
    let cyc_b = Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id: cyc_b_id,
        dependencies: deps_b,
        changes: vec![
            Subchange::encode(
                Domain::Taxonomy,
                TAXONOMY_PAYLOAD_VERSION,
                &TaxonomyCommand::AddAssignment {
                    id: RelationId::Created(Creation {
                        operation: cyc_b_id,
                        slot: 0,
                    }),
                    relation: Relation::TypeExtension {
                        child: ty_b,
                        parent: ty_a,
                    },
                    observed: BTreeSet::new(),
                },
            )
            .unwrap(),
            Subchange::encode(
                Domain::Taxonomy,
                TAXONOMY_PAYLOAD_VERSION,
                &TaxonomyCommand::AddAssignment {
                    id: RelationId::Created(Creation {
                        operation: cyc_b_id,
                        slot: 1,
                    }),
                    relation: Relation::TagParentage {
                        child: tag_b,
                        parent: tag_a,
                    },
                    observed: BTreeSet::new(),
                },
            )
            .unwrap(),
        ],
        legacy: Vec::new(),
    };
    let cyc_b_bytes = store_b.append_graph(&cyc_b, &[]).unwrap();
    store_a.import(&cyc_b_bytes).unwrap();

    let (fld_id, deps) = store_a
        .graph_history()
        .unwrap()
        .next_graph(DEVICE_A)
        .unwrap();
    let f1 = FieldId::Graph(Creation {
        operation: fld_id,
        slot: 10,
    });
    let f2 = FieldId::Graph(Creation {
        operation: fld_id,
        slot: 11,
    });
    let f3 = FieldId::Graph(Creation {
        operation: fld_id,
        slot: 12,
    });
    let c_active = ChoiceId::Created(Creation {
        operation: fld_id,
        slot: 20,
    });
    let c_retired = ChoiceId::Created(Creation {
        operation: fld_id,
        slot: 21,
    });
    let fld_cmd = Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id: fld_id,
        dependencies: deps,
        changes: vec![
            Subchange::encode(
                Domain::Fields,
                FIELDS_PAYLOAD_VERSION,
                &FieldCommand::DefineField {
                    definition: FieldDefinition {
                        id: f1,
                        name: "Status".into(),
                        kind: ValueKind::Choice,
                        restrictions: Restrictions::default(),
                        choices: vec![
                            Choice {
                                id: c_active,
                                label: "Active".into(),
                                lifecycle: Lifecycle::Live,
                            },
                            Choice {
                                id: c_retired.clone(),
                                label: "Legacy".into(),
                                lifecycle: Lifecycle::Live,
                            },
                        ],
                        lifecycle: Lifecycle::Live,
                    },
                    observed: BTreeSet::new(),
                },
            )
            .unwrap(),
            Subchange::encode(
                Domain::Fields,
                FIELDS_PAYLOAD_VERSION,
                &FieldCommand::DefineField {
                    definition: FieldDefinition {
                        id: f2,
                        name: "Summary".into(),
                        kind: ValueKind::Text,
                        restrictions: Restrictions::default(),
                        choices: Vec::new(),
                        lifecycle: Lifecycle::Live,
                    },
                    observed: BTreeSet::new(),
                },
            )
            .unwrap(),
            Subchange::encode(
                Domain::Fields,
                FIELDS_PAYLOAD_VERSION,
                &FieldCommand::DefineField {
                    definition: FieldDefinition {
                        id: f3,
                        name: "OldField".into(),
                        kind: ValueKind::Text,
                        restrictions: Restrictions::default(),
                        choices: Vec::new(),
                        lifecycle: Lifecycle::Live,
                    },
                    observed: BTreeSet::new(),
                },
            )
            .unwrap(),
            Subchange::encode(
                Domain::Fields,
                FIELDS_PAYLOAD_VERSION,
                &FieldCommand::BindField {
                    binding: FieldBinding {
                        owner: ty_a,
                        field: f1,
                        cardinality: Cardinality::One,
                        essential: true,
                        shown: true,
                        restrictions: Restrictions::default(),
                    },
                    observed: BTreeSet::new(),
                },
            )
            .unwrap(),
            Subchange::encode(
                Domain::Fields,
                FIELDS_PAYLOAD_VERSION,
                &FieldCommand::BindField {
                    binding: FieldBinding {
                        owner: ty_a,
                        field: f2,
                        cardinality: Cardinality::One,
                        essential: false,
                        shown: true,
                        restrictions: Restrictions::default(),
                    },
                    observed: BTreeSet::new(),
                },
            )
            .unwrap(),
            Subchange::encode(
                Domain::Fields,
                FIELDS_PAYLOAD_VERSION,
                &FieldCommand::BindField {
                    binding: FieldBinding {
                        owner: ty_b,
                        field: f3,
                        cardinality: Cardinality::One,
                        essential: false,
                        shown: true,
                        restrictions: Restrictions::default(),
                    },
                    observed: BTreeSet::new(),
                },
            )
            .unwrap(),
            Subchange::encode(
                Domain::Fields,
                FIELDS_PAYLOAD_VERSION,
                &FieldCommand::SetEntry {
                    id: EntryId::Created(Creation {
                        operation: fld_id,
                        slot: 0,
                    }),
                    item: NodeId::Note(n3),
                    field: f1,
                    value: Some(StoredValue {
                        typed: Some(Value::Choice(c_retired.clone())),
                        original: None,
                    }),
                    observed: BTreeSet::new(),
                },
            )
            .unwrap(),
            Subchange::encode(
                Domain::Fields,
                FIELDS_PAYLOAD_VERSION,
                &FieldCommand::SetEntry {
                    id: EntryId::Created(Creation {
                        operation: fld_id,
                        slot: 1,
                    }),
                    item: NodeId::Note(n3),
                    field: f2,
                    value: Some(StoredValue {
                        typed: Some(Value::Text("hello".into())),
                        original: Some("hello".into()),
                    }),
                    observed: BTreeSet::new(),
                },
            )
            .unwrap(),
            Subchange::encode(
                Domain::Fields,
                FIELDS_PAYLOAD_VERSION,
                &FieldCommand::SetEntry {
                    id: EntryId::Created(Creation {
                        operation: fld_id,
                        slot: 2,
                    }),
                    item: NodeId::Note(n3),
                    field: f3,
                    value: Some(StoredValue {
                        typed: Some(Value::Text("kept on retired field".into())),
                        original: Some("kept on retired field".into()),
                    }),
                    observed: BTreeSet::new(),
                },
            )
            .unwrap(),
        ],
        legacy: Vec::new(),
    };
    store_a.append_graph(&fld_cmd, &[]).unwrap();

    let (ret_id, deps) = store_a
        .graph_history()
        .unwrap()
        .next_graph(DEVICE_A)
        .unwrap();
    let ret_cmd = Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id: ret_id,
        dependencies: deps,
        changes: vec![
            Subchange::encode(
                Domain::Fields,
                FIELDS_PAYLOAD_VERSION,
                &FieldCommand::RetireChoice {
                    field: f1,
                    choice: c_retired,
                    observed: [OperationId::Graph(fld_id)].into(),
                },
            )
            .unwrap(),
            Subchange::encode(
                Domain::Fields,
                FIELDS_PAYLOAD_VERSION,
                &FieldCommand::RetireField {
                    field: f3,
                    observed: [OperationId::Graph(fld_id)].into(),
                },
            )
            .unwrap(),
        ],
        legacy: Vec::new(),
    };
    store_a.append_graph(&ret_cmd, &[]).unwrap();

    let (e_cmd_id, deps) = store_a
        .graph_history()
        .unwrap()
        .next_graph(DEVICE_A)
        .unwrap();
    let e_keep = EdgeId::Created(Creation {
        operation: e_cmd_id,
        slot: 0,
    });
    let e_undo = EdgeId::Created(Creation {
        operation: e_cmd_id,
        slot: 1,
    });
    let e_deleted = EdgeId::Created(Creation {
        operation: e_cmd_id,
        slot: 2,
    });
    let edge_cmd = Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id: e_cmd_id,
        dependencies: deps,
        changes: vec![
            Subchange::encode(
                Domain::Edges,
                EDGE_PAYLOAD_VERSION,
                &EdgeCommand::CreateEdge {
                    id: e_keep,
                    from: NodeId::Note(n1),
                    to: NodeId::Note(n3),
                    kind: EdgeKind::Plain,
                    details: Some("supports".into()),
                },
            )
            .unwrap(),
            Subchange::encode(
                Domain::Edges,
                EDGE_PAYLOAD_VERSION,
                &EdgeCommand::CreateEdge {
                    id: e_undo,
                    from: NodeId::Note(n2),
                    to: NodeId::Note(n3),
                    kind: EdgeKind::Plain,
                    details: Some("will undo".into()),
                },
            )
            .unwrap(),
            Subchange::encode(
                Domain::Edges,
                EDGE_PAYLOAD_VERSION,
                &EdgeCommand::CreateEdge {
                    id: e_deleted,
                    from: NodeId::Note(n1),
                    to: NodeId::Note(n14),
                    kind: EdgeKind::Plain,
                    details: Some("to deleted".into()),
                },
            )
            .unwrap(),
        ],
        legacy: Vec::new(),
    };
    store_a.append_graph(&edge_cmd, &[]).unwrap();

    let (e_undo_id, deps) = store_a
        .graph_history()
        .unwrap()
        .next_graph(DEVICE_A)
        .unwrap();
    let edge_undo_cmd = Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id: e_undo_id,
        dependencies: deps,
        changes: vec![
            Subchange::encode(
                Domain::Edges,
                EDGE_PAYLOAD_VERSION,
                &EdgeCommand::Undo {
                    target: OperationId::Graph(e_cmd_id),
                    edge: Some(e_undo),
                },
            )
            .unwrap(),
        ],
        legacy: Vec::new(),
    };
    store_a.append_graph(&edge_undo_cmd, &[]).unwrap();

    let (pl_id, deps) = store_a
        .graph_history()
        .unwrap()
        .next_graph(DEVICE_A)
        .unwrap();
    let extra_pl = PlacementId::Created(Creation {
        operation: pl_id,
        slot: 0,
    });
    let add_pl_cmd = Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id: pl_id,
        dependencies: deps,
        changes: vec![
            Subchange::encode(
                Domain::Items,
                ITEM_PAYLOAD_VERSION,
                &PlacementCommand::Place(Placement {
                    id: extra_pl,
                    child: NodeId::Note(n8),
                    position: Position {
                        parent: Parent::Item(NodeId::Note(n1)),
                        order: OrderKey::between(None, None),
                        after: None,
                    },
                    lifecycle: Lifecycle::Live,
                }),
            )
            .unwrap(),
        ],
        legacy: Vec::new(),
    };
    store_a.append_graph(&add_pl_cmd, &[]).unwrap();

    let (rm_pl_id, deps) = store_a
        .graph_history()
        .unwrap()
        .next_graph(DEVICE_A)
        .unwrap();
    let rm_pl_cmd = Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id: rm_pl_id,
        dependencies: deps,
        changes: vec![
            Subchange::encode(
                Domain::Items,
                ITEM_PAYLOAD_VERSION,
                &PlacementCommand::Remove(extra_pl),
            )
            .unwrap(),
        ],
        legacy: Vec::new(),
    };
    store_a.append_graph(&rm_pl_cmd, &[]).unwrap();

    let (rst_pl_id, deps) = store_a
        .graph_history()
        .unwrap()
        .next_graph(DEVICE_A)
        .unwrap();
    let rst_pl_cmd = Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id: rst_pl_id,
        dependencies: deps,
        changes: vec![
            Subchange::encode(
                Domain::Items,
                ITEM_PAYLOAD_VERSION,
                &PlacementCommand::RestorePlacement {
                    id: extra_pl,
                    removal: OperationId::Graph(rm_pl_id),
                },
            )
            .unwrap(),
        ],
        legacy: Vec::new(),
    };
    store_a.append_graph(&rst_pl_cmd, &[]).unwrap();

    // Pending legacy edit & pending graph command with canonical member via out-of-order import.
    let dir_c = tempfile::tempdir().unwrap();
    let mut store_c = Store::open(dir_c.path(), 99).unwrap();
    let missing_legacy = op_by(99, 1);
    let _unimported_1 = store_c
        .append(Edit {
            id: missing_legacy,
            dependencies: BTreeSet::new(),
            change: Change::CreateWithText {
                place: Place::default(),
                text: "Unimported root on C".into(),
                tag: None,
            },
        })
        .unwrap();
    let pending_legacy = op_by(99, 2);
    let pending_legacy_bytes = store_c
        .append(Edit {
            id: pending_legacy,
            dependencies: [missing_legacy].into(),
            change: Change::CreateWithText {
                place: Place::default(),
                text: "Pending legacy note".into(),
                tag: None,
            },
        })
        .unwrap();
    store_a.import(&pending_legacy_bytes).unwrap();
    nodes.push(NodeId::Note(pending_legacy));

    let (missing_graph, deps_c1) = store_c.graph_history().unwrap().next_graph(99).unwrap();
    let unimported_graph_cmd = Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id: missing_graph,
        dependencies: deps_c1,
        changes: vec![
            Subchange::encode(
                Domain::Edges,
                EDGE_PAYLOAD_VERSION,
                &EdgeCommand::CreateEdge {
                    id: EdgeId::Created(Creation {
                        operation: missing_graph,
                        slot: 0,
                    }),
                    from: NodeId::Note(missing_legacy),
                    to: NodeId::Note(pending_legacy),
                    kind: EdgeKind::Plain,
                    details: None,
                },
            )
            .unwrap(),
        ],
        legacy: Vec::new(),
    };
    let _unimported_2 = store_c.append_graph(&unimported_graph_cmd, &[]).unwrap();

    let (base_id, deps_c2) = store_c.graph_history().unwrap().next_graph(99).unwrap();
    let pending_member = op_by(99, base_id.clock);
    let pending_cmd_id = GraphOpId {
        clock: base_id.clock + 1,
        device: 99,
    };
    let pending_cmd = Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id: pending_cmd_id,
        dependencies: deps_c2,
        changes: vec![
            Subchange::encode(
                Domain::Items,
                ITEM_PAYLOAD_VERSION,
                &PlacementCommand::Place(Placement {
                    id: PlacementId::Legacy(NodeId::Note(pending_member)),
                    child: NodeId::Note(pending_member),
                    position: Position {
                        parent: Parent::Root,
                        order: OrderKey::between(None, None),
                        after: None,
                    },
                    lifecycle: Lifecycle::Live,
                }),
            )
            .unwrap(),
        ],
        legacy: vec![LegacyMember {
            id: pending_member,
            role: LegacyRole::Canonical,
        }],
    };
    let pending_cmd_bytes = store_c
        .append_graph(
            &pending_cmd,
            &[Edit {
                id: pending_member,
                dependencies: [pending_legacy].into(),
                change: Change::CreateWithText {
                    place: Place::default(),
                    text: "Canonical member of pending command".into(),
                    tag: None,
                },
            }],
        )
        .unwrap();
    store_a.import(&pending_cmd_bytes).unwrap();
    nodes.push(NodeId::Note(pending_member));

    FixtureMetadata { nodes, editions }
}

fn assert_read_surfaces_equal<R1: ReadRevision, R2: ReadRevision>(
    expected: &R1,
    actual: &R2,
    meta: &FixtureMetadata,
    label: &str,
) {
    assert_eq!(expected.stamp(), actual.stamp(), "{label}: stamp mismatch");
    assert_eq!(
        expected.children(Parent::Root, None, 1000).unwrap(),
        actual.children(Parent::Root, None, 1000).unwrap(),
        "{label}: root children mismatch"
    );
    for &id in &meta.nodes {
        assert_eq!(
            expected.item(id).unwrap(),
            actual.item(id).unwrap(),
            "{label}: item({id:?}) mismatch"
        );
        assert_eq!(
            expected.children(Parent::Item(id), None, 1000).unwrap(),
            actual.children(Parent::Item(id), None, 1000).unwrap(),
            "{label}: children({id:?}) mismatch"
        );
        for dir in [Direction::Outgoing, Direction::Incoming] {
            assert_eq!(
                expected.connections(id, dir, None, 1000).unwrap(),
                actual.connections(id, dir, None, 1000).unwrap(),
                "{label}: connections({id:?}, {dir:?}) mismatch"
            );
        }
        assert_eq!(
            expected.effective_types(id).unwrap(),
            actual.effective_types(id).unwrap(),
            "{label}: effective_types({id:?}) mismatch"
        );
        assert_eq!(
            expected.fields(id).unwrap(),
            actual.fields(id).unwrap(),
            "{label}: fields({id:?}) mismatch"
        );
    }
    for &key in &meta.editions {
        assert_eq!(
            expected.edition(key).unwrap(),
            actual.edition(key).unwrap(),
            "{label}: edition({key:?}) mismatch"
        );
    }
    let now = 2_000_000_000;
    assert_eq!(
        expected.due_cards(now, None).unwrap(),
        actual.due_cards(now, None).unwrap(),
        "{label}: due_cards(all) mismatch"
    );
    let subset: BTreeSet<NodeId> = meta.nodes.iter().take(4).copied().collect();
    assert_eq!(
        expected.due_cards(now, Some(&subset)).unwrap(),
        actual.due_cards(now, Some(&subset)).unwrap(),
        "{label}: due_cards(subset) mismatch"
    );

    let dummy_query = SavedDefinition::from(SavedQuery::Text("alpha".into()));
    let cancel = CancelHandle::default();
    let exp_q = expected.run_query(&dummy_query, None, Limits::default(), &cancel);
    let act_q = actual.run_query(&dummy_query, None, Limits::default(), &cancel);
    match (exp_q, act_q) {
        (Ok(a), Ok(b)) => assert_eq!(a, b, "{label}: run_query mismatch"),
        (Err(ProjectionError::NotBuiltYet(_)), Err(ProjectionError::NotBuiltYet(_))) => {}
        (a, b) => panic!("{label}: run_query mismatch: {a:?} vs {b:?}"),
    }
}

fn run_checked_rebuild<B: GenerationBackend>(
    journal_dir: &Path,
    manager: &GenerationManager<B>,
    batch_size: usize,
) -> usize {
    let space: Arc<dyn SpaceChecker> = Arc::new(AmpleSpace);
    let mut rebuilder = BoundedRebuilder::new(journal_dir, manager, config(batch_size), space);
    let cancel = CancelHandle::default();
    let mut steps = 0usize;
    loop {
        match rebuilder.step(&cancel).unwrap() {
            StepOutcome::Progressed(progress) => {
                assert!(
                    progress.units_processed <= batch_size,
                    "batch_size={batch_size} phase={:?} reported units_processed={}",
                    progress.phase,
                    progress.units_processed
                );
                steps += 1;
            }
            StepOutcome::Completed(_) => return steps + 1,
        }
    }
}

#[test]
fn cache_loss_leaves_journal_intact_and_rebuilds_cleanly() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();
    let legacy_live = cache_dir.path().join("live.sqlite");
    fs::write(&legacy_live, b"legacy-v1-must-stay-untouched").unwrap();

    let mut store = seed_journal(journal_dir.path(), 10);
    // Also append a graph command so the library ID is recorded in Loro.
    let history = store.graph_history().unwrap();
    let (cmd_id, deps) = history.next_graph(DEVICE).unwrap();
    let edge_id = EdgeId::Created(Creation {
        operation: cmd_id,
        slot: 0,
    });
    let edge_cmd = EdgeCommand::CreateEdge {
        id: edge_id,
        from: node(1),
        to: node(2),
        kind: EdgeKind::Plain,
        details: Some("supports".into()),
    };
    let cmd = Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id: cmd_id,
        dependencies: deps,
        changes: vec![Subchange::encode(Domain::Edges, EDGE_PAYLOAD_VERSION, &edge_cmd).unwrap()],
        legacy: Vec::new(),
    };
    store.append_graph(&cmd, &[]).unwrap();
    let expected_tips = store.graph_history().unwrap().tips().clone();
    drop(store);

    let (space, _) = MockSpaceChecker::new(512 * 1024 * 1024);
    let backend = ReferenceBackend::new();
    let manager = GenerationManager::open(cache_dir.path(), backend.clone()).unwrap();
    assert_eq!(manager.health(Some(LIBRARY)), CacheHealth::Missing);

    let mut rebuilder = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(4),
        space.clone(),
    );
    let report = rebuilder
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    assert_eq!(report.record.library, LIBRARY);
    assert_eq!(report.record.frontier, expected_tips);

    // 1. Complete cache loss: delete `<cache_root>/graph-v1/`.
    fs::remove_dir_all(manager.graph_cache_dir()).unwrap();
    assert_eq!(manager.health(Some(LIBRARY)), CacheHealth::Missing);

    // Journal is completely intact and readable.
    let reopened_journal = Store::open(journal_dir.path(), DEVICE).unwrap();
    assert_eq!(
        reopened_journal.graph_history().unwrap().tips(),
        &expected_tips
    );
    drop(reopened_journal);

    // Rebuild from the intact journal into a fresh GenerationManager.
    let recovered = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();
    let mut rebuilder = BoundedRebuilder::new(
        journal_dir.path(),
        &recovered,
        default_config(4),
        space.clone(),
    );
    let rebuilt = rebuilder
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    assert_eq!(rebuilt.record.frontier, expected_tips);

    let read = recovered.open_read().unwrap();
    assert_eq!(read.stamp().revision.library, LIBRARY);
    assert_eq!(read.stamp().status, IndexStatus::Current);
    assert_eq!(read.item(node(1)).unwrap().status, ItemStatus::Live);
    assert_eq!(
        read.item(node(1)).unwrap().item.as_ref().unwrap().body,
        "Note 1"
    );
    let edges = read
        .connections(node(1), Direction::Outgoing, None, 10)
        .unwrap();
    assert_eq!(edges.rows.len(), 1);
    assert_eq!(edges.rows[0].edge.id, edge_id);

    // 2. Corrupt ACTIVE manifest -> detected as Corrupt, journal intact, rebuild recovers.
    fs::write(recovered.graph_cache_dir().join("ACTIVE"), b"corrupt-bytes").unwrap();
    assert!(matches!(
        recovered.health(Some(LIBRARY)),
        CacheHealth::Corrupt(_)
    ));
    let mut rebuilder =
        BoundedRebuilder::new(journal_dir.path(), &recovered, default_config(4), space);
    let after_corrupt = rebuilder
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    assert_eq!(after_corrupt.record.frontier, expected_tips);
    assert!(matches!(
        recovered.health(Some(LIBRARY)),
        CacheHealth::Healthy(_)
    ));

    // Legacy v1 cache file was never touched.
    assert_eq!(
        fs::read(&legacy_live).unwrap(),
        b"legacy-v1-must-stay-untouched"
    );
}

#[test]
fn concurrent_rebuild_and_save_keeps_journal_intact_and_catches_up() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();

    // Keep the live writer open (holding writer.lock) throughout the rebuild!
    let mut writer = seed_journal(journal_dir.path(), 12);

    let (space, _) = MockSpaceChecker::new(512 * 1024 * 1024);
    let backend = ReferenceBackend::new();
    let manager = GenerationManager::open(cache_dir.path(), backend).unwrap();

    // Build an initial active generation G1 so we also prove G1 stays readable
    // during the concurrent rebuild.
    let mut initial = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(4),
        space.clone(),
    );
    let g1 = initial.run_to_completion(&CancelHandle::default()).unwrap();
    let pinned_g1 = manager.open_read().unwrap();
    assert_eq!(pinned_g1.generation(), g1.record.generation);

    // Start a second rebuild while the writer concurrently saves new notes.
    let mut rebuilder =
        BoundedRebuilder::new(journal_dir.path(), &manager, default_config(4), space);
    let cancel = CancelHandle::default();

    // Step past PinJournal and into LoadingUpdates / ScanningLegacyPages.
    let first_step = rebuilder.step(&cancel).unwrap();
    assert!(matches!(first_step, StepOutcome::Progressed(_)));
    let second_step = rebuilder.step(&cancel).unwrap();
    assert!(matches!(second_step, StepOutcome::Progressed(_)));

    // Concurrent saves while rebuild is mid-flight!
    let mut prev = op(12);
    for clock in 13..=16 {
        let edit = create_note(clock, [prev].into(), &format!("Concurrent note {clock}"));
        prev = edit.id;
        writer.append(edit).unwrap();
    }

    // Prior generation G1 still sees the original 12 notes and no partial state.
    assert_eq!(pinned_g1.item(node(12)).unwrap().status, ItemStatus::Live);
    assert_eq!(
        pinned_g1.item(node(16)).unwrap().status,
        ItemStatus::Missing
    );

    // Finish the rebuild: it catches up with clocks 13..=16 before activating G2.
    let report = rebuilder.run_to_completion(&cancel).unwrap();
    assert!(report.catch_up_rounds >= 1);
    assert_eq!(
        report.record.status,
        grimoire_brain::graph::projection::rebuild::StoredIndexStatus::Current
    );
    assert_eq!(
        &report.record.frontier,
        writer.graph_history().unwrap().tips()
    );

    // New readers immediately see the concurrent saves in G2.
    let read_g2 = manager.open_read().unwrap();
    assert_ne!(read_g2.generation(), pinned_g1.generation());
    assert_eq!(read_g2.item(node(16)).unwrap().status, ItemStatus::Live);
    assert_eq!(
        read_g2.item(node(16)).unwrap().item.as_ref().unwrap().body,
        "Concurrent note 16"
    );

    // Old reader pinned to G1 STILL reads G1 cleanly without interference.
    assert_eq!(
        pinned_g1.item(node(16)).unwrap().status,
        ItemStatus::Missing
    );
    assert_eq!(pinned_g1.item(node(12)).unwrap().status, ItemStatus::Live);
}

#[test]
fn restart_mid_rebuild_cleans_staging_and_preserves_prior_generation() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();

    let mut store = seed_journal(journal_dir.path(), 8);
    let (space, _) = MockSpaceChecker::new(512 * 1024 * 1024);
    let backend = ReferenceBackend::new();
    let manager = GenerationManager::open(cache_dir.path(), backend.clone()).unwrap();

    // Activate generation 1.
    let g1 = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(4),
        space.clone(),
    )
    .run_to_completion(&CancelHandle::default())
    .unwrap();
    assert_eq!(g1.record.generation.0, 1);

    // Append more edits to the journal.
    let edit9 = create_note(9, [op(8)].into(), "Note 9 after G1");
    store.append(edit9).unwrap();
    let expected_after = store.graph_history().unwrap().tips().clone();
    drop(store);

    // Begin a rebuild, step until StagingFacts has created staging files, then
    // simulate an abrupt crash by writing stray crash artifacts and dropping
    // both the rebuilder and manager without activating.
    let mut rebuilder = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(2),
        space.clone(),
    );
    let cancel = CancelHandle::default();
    while rebuilder.phase() != RebuildPhase::StagingFacts {
        assert!(matches!(
            rebuilder.step(&cancel).unwrap(),
            StepOutcome::Progressed(_)
        ));
    }
    // Step once inside StagingFacts so staging file is populated.
    assert!(matches!(
        rebuilder.step(&cancel).unwrap(),
        StepOutcome::Progressed(_)
    ));

    // Simulate crash leftovers that Drop wouldn't have cleaned in a power cut:
    // a stray `ACTIVE.new`, a partial staging file, and an orphaned gen file.
    let active_new = manager.graph_cache_dir().join("ACTIVE.new");
    let staging_leftover = manager
        .staging_dir()
        .join("gen-00000000000000000002.staging.ref");
    let orphan_gen = manager
        .generations_dir()
        .join("gen-00000000000000000002.ref");
    drop(rebuilder);
    drop(manager);
    fs::write(&active_new, b"half-written").unwrap();
    fs::write(&staging_leftover, b"partial-staging").unwrap();
    fs::write(&orphan_gen, b"orphaned-gen").unwrap();
    assert!(
        staging_leftover.exists(),
        "leftover staging file must exist immediately before restart"
    );

    // Restart: reopen GenerationManager.
    let restarted = GenerationManager::open(cache_dir.path(), backend).unwrap();
    // Stray crash artifacts are cleaned up.
    assert!(!restarted.graph_cache_dir().join("ACTIVE.new").exists());
    assert_eq!(fs::read_dir(restarted.staging_dir()).unwrap().count(), 0);
    assert!(
        !restarted
            .generations_dir()
            .join("gen-00000000000000000002.ref")
            .exists()
    );

    // Prior generation G1 is still active and readable!
    assert_eq!(
        restarted.active_record().unwrap().generation,
        g1.record.generation
    );
    let read_g1 = restarted.open_read().unwrap();
    assert_eq!(read_g1.item(node(8)).unwrap().status, ItemStatus::Live);
    assert_eq!(read_g1.item(node(9)).unwrap().status, ItemStatus::Missing);
    drop(read_g1);

    // Journal is completely intact, and a retry rebuild activates cleanly.
    let retry = BoundedRebuilder::new(journal_dir.path(), &restarted, default_config(4), space)
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    assert_eq!(retry.record.frontier, expected_after);
    let read_new = restarted.open_read().unwrap();
    assert_eq!(read_new.item(node(9)).unwrap().status, ItemStatus::Live);
}

#[test]
fn low_space_before_and_during_rebuild_leaves_journal_and_prior_generation_intact() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();

    let mut store = seed_journal(journal_dir.path(), 10);
    let (space, available) = MockSpaceChecker::new(512 * 1024 * 1024);
    let backend = ReferenceBackend::new();
    let manager = GenerationManager::open(cache_dir.path(), backend).unwrap();

    // Activate initial generation G1.
    let g1 = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(4),
        space.clone(),
    )
    .run_to_completion(&CancelHandle::default())
    .unwrap();

    // Add more edits to trigger a second rebuild.
    store
        .append(create_note(11, [op(10)].into(), "Note 11"))
        .unwrap();
    let expected_tips = store.graph_history().unwrap().tips().clone();
    drop(store);

    // Case 1: Low space BEFORE staging starts.
    available.store(1024, Ordering::SeqCst);
    let mut low_before = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(4),
        space.clone(),
    );
    let err = low_before
        .run_to_completion(&CancelHandle::default())
        .unwrap_err();
    assert!(matches!(err, RebuildError::LowSpace { .. }));
    assert_eq!(fs::read_dir(manager.staging_dir()).unwrap().count(), 0);
    assert_eq!(
        manager.active_record().unwrap().generation,
        g1.record.generation
    );

    // Case 2: Space drops mid-rebuild during StagingFacts.
    available.store(512 * 1024 * 1024, Ordering::SeqCst);
    let mut low_mid = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(2),
        space.clone(),
    );
    let cancel = CancelHandle::default();
    while low_mid.phase() != RebuildPhase::StagingFacts {
        assert!(matches!(
            low_mid.step(&cancel).unwrap(),
            StepOutcome::Progressed(_)
        ));
    }
    // Stage one batch, then drop free space below threshold.
    assert!(matches!(
        low_mid.step(&cancel).unwrap(),
        StepOutcome::Progressed(_)
    ));
    available.store(512, Ordering::SeqCst);
    let err = low_mid.run_to_completion(&cancel).unwrap_err();
    assert!(matches!(err, RebuildError::LowSpace { .. }));
    assert_eq!(fs::read_dir(manager.staging_dir()).unwrap().count(), 0);

    // Prior generation G1 is still readable and active.
    let read_g1 = manager.open_read().unwrap();
    assert_eq!(read_g1.generation(), g1.record.generation);
    assert_eq!(read_g1.item(node(10)).unwrap().status, ItemStatus::Live);
    assert_eq!(read_g1.item(node(11)).unwrap().status, ItemStatus::Missing);
    drop(read_g1);

    // Case 3: Staging budget cap exceeded.
    available.store(512 * 1024 * 1024, Ordering::SeqCst);
    let mut tiny_budget_cfg = default_config(4);
    tiny_budget_cfg.space_budget = SpaceBudget {
        min_free_bytes: 1024,
        max_staging_bytes: 512,
    };
    let err = BoundedRebuilder::new(journal_dir.path(), &manager, tiny_budget_cfg, space.clone())
        .run_to_completion(&cancel)
        .unwrap_err();
    assert!(matches!(err, RebuildError::StagingBudgetExceeded { .. }));
    assert_eq!(fs::read_dir(manager.staging_dir()).unwrap().count(), 0);

    // Case 4: Space recovers -> rebuild succeeds and journal is completely intact.
    let recovered = BoundedRebuilder::new(journal_dir.path(), &manager, default_config(4), space)
        .run_to_completion(&cancel)
        .unwrap();
    assert_eq!(recovered.record.frontier, expected_tips);
    let read_new = manager.open_read().unwrap();
    assert_eq!(read_new.item(node(11)).unwrap().status, ItemStatus::Live);
}

#[test]
fn large_rebuild_yields_regularly_with_strictly_bounded_steps() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();

    // Representative large journal: 500 notes so every phase spans many steps.
    const NOTE_COUNT: u64 = 500;
    const BATCH_SIZE: usize = 32;
    let store = seed_journal(journal_dir.path(), NOTE_COUNT);
    let expected_tips = store.graph_history().unwrap().tips().clone();
    drop(store);

    let (space, _) = MockSpaceChecker::new(512 * 1024 * 1024);
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();
    let mut rebuilder = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(BATCH_SIZE),
        space,
    );
    let cancel = CancelHandle::default();

    let mut steps = 0usize;
    let mut max_units = 0usize;
    let mut saw_loading = 0usize;
    let mut saw_scanning = 0usize;
    let mut saw_staging = 0usize;
    let mut input_loop_ticks = 0usize;

    let report = loop {
        // Simulated input loop tick between bounded rebuild steps.
        input_loop_ticks += 1;
        match rebuilder.step(&cancel).unwrap() {
            StepOutcome::Progressed(progress) => {
                steps += 1;
                assert!(
                    progress.units_processed <= BATCH_SIZE,
                    "step {steps} in {:?} processed {} units > batch_size {BATCH_SIZE}",
                    progress.phase,
                    progress.units_processed
                );
                max_units = max_units.max(progress.units_processed);
                match progress.phase {
                    RebuildPhase::LoadingUpdates => saw_loading += 1,
                    RebuildPhase::ScanningLegacyPages => saw_scanning += 1,
                    RebuildPhase::StagingFacts => saw_staging += 1,
                    _ => {}
                }
            }
            StepOutcome::Completed(report) => break report,
        }
    };

    // Each major phase yielded multiple times so the input loop ran freely.
    assert!(
        saw_loading >= 15,
        "expected >=15 loading steps, got {saw_loading}"
    );
    assert!(
        saw_scanning >= 15,
        "expected >=15 scanning steps, got {saw_scanning}"
    );
    assert!(
        saw_staging >= 30,
        "expected >=30 staging steps, got {saw_staging}"
    );
    assert!(steps >= 60);
    assert_eq!(input_loop_ticks, steps + 1);
    assert!(max_units <= BATCH_SIZE);
    assert_eq!(report.record.frontier, expected_tips);
    assert_eq!(report.legacy_edits_scanned, NOTE_COUNT as usize);

    // Verify full data fidelity in the activated generation.
    let read = manager.open_read().unwrap();
    assert_eq!(read.item(node(1)).unwrap().status, ItemStatus::Live);
    assert_eq!(
        read.item(node(NOTE_COUNT)).unwrap().status,
        ItemStatus::Live
    );
    assert_eq!(
        read.item(node(NOTE_COUNT))
            .unwrap()
            .item
            .as_ref()
            .unwrap()
            .body,
        format!("Note {NOTE_COUNT}")
    );
}

#[test]
fn activation_is_all_or_nothing_and_retires_prior_generation_after_readers_drop() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();

    let mut store = seed_journal(journal_dir.path(), 5);
    let (space, _) = MockSpaceChecker::new(512 * 1024 * 1024);
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();

    // Activate G1.
    let g1 = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(4),
        space.clone(),
    )
    .run_to_completion(&CancelHandle::default())
    .unwrap();
    let g1_path = manager.generation_path(&g1.record.filename);
    assert!(g1_path.is_file());

    // Pin a reader on G1.
    let reader_g1 = manager.open_read().unwrap();
    assert_eq!(manager.active_reader_count(g1.record.generation), 1);

    // Append new edits.
    store
        .append(create_note(6, [op(5)].into(), "Note 6"))
        .unwrap();
    drop(store);

    // 1. Injected failure right before atomic ACTIVE commit -> all-or-nothing!
    let mut fail_cfg = default_config(4);
    fail_cfg.fail_activation_before_commit = true;
    let err = BoundedRebuilder::new(journal_dir.path(), &manager, fail_cfg, space.clone())
        .run_to_completion(&CancelHandle::default())
        .unwrap_err();
    assert!(matches!(err, RebuildError::ActivationAborted(_)));
    assert_eq!(
        manager.active_record().unwrap().generation,
        g1.record.generation
    );
    let still_g1 = manager.open_read().unwrap();
    assert_eq!(still_g1.generation(), g1.record.generation);
    assert_eq!(still_g1.item(node(6)).unwrap().status, ItemStatus::Missing);
    drop(still_g1);

    // 2. Normal activation of G2 while reader_g1 is still alive!
    let g2 = BoundedRebuilder::new(journal_dir.path(), &manager, default_config(4), space)
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    assert!(g2.record.generation > g1.record.generation);

    // New readers see G2.
    let reader_g2 = manager.open_read().unwrap();
    assert_eq!(reader_g2.generation(), g2.record.generation);
    assert_eq!(reader_g2.item(node(6)).unwrap().status, ItemStatus::Live);

    // Pinned G1 reader still sees G1, and G1's file has NOT been deleted yet!
    assert_eq!(reader_g1.item(node(5)).unwrap().status, ItemStatus::Live);
    assert_eq!(reader_g1.item(node(6)).unwrap().status, ItemStatus::Missing);
    assert!(g1_path.is_file());

    // Dropping the last G1 reader automatically retires G1's files from disk.
    drop(reader_g1);
    assert!(!g1_path.exists());
    assert!(manager.generation_path(&g2.record.filename).is_file());
}

#[test]
fn unsupported_domain_payload_version_rejected_before_applying_revision() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();

    let mut store = seed_journal(journal_dir.path(), 3);
    let (space, _) = MockSpaceChecker::new(512 * 1024 * 1024);
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();

    // Activate initial valid G1.
    let g1 = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(4),
        space.clone(),
    )
    .run_to_completion(&CancelHandle::default())
    .unwrap();

    // Append a graph command carrying an unsupported Domain::Edges payload version (99).
    let history = store.graph_history().unwrap();
    let (cmd_id, deps) = history.next_graph(DEVICE).unwrap();
    let future_cmd = Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id: cmd_id,
        dependencies: deps,
        changes: vec![Subchange {
            domain: Domain::Edges,
            version: 99,
            payload: serde_json::json!({"future_field": true}),
        }],
        legacy: Vec::new(),
    };
    store.append_graph(&future_cmd, &[]).unwrap();
    drop(store);

    let err = BoundedRebuilder::new(journal_dir.path(), &manager, default_config(4), space)
        .run_to_completion(&CancelHandle::default())
        .unwrap_err();
    assert!(matches!(
        err,
        RebuildError::UnsupportedPayload {
            command,
            domain: Domain::Edges,
            version: 99,
            supported: EDGE_PAYLOAD_VERSION,
        } if command == cmd_id
    ));

    // Prior generation G1 remains active and readable, staging is clean, and
    // journal still holds the command untouched.
    assert_eq!(
        manager.active_record().unwrap().generation,
        g1.record.generation
    );
    assert_eq!(fs::read_dir(manager.staging_dir()).unwrap().count(), 0);
    let reopened = Store::open(journal_dir.path(), DEVICE).unwrap();
    assert!(
        reopened
            .graph_history()
            .unwrap()
            .commands
            .contains_key(&cmd_id)
    );
}

#[test]
fn unknown_graph_envelope_is_carried_and_reported_at_activation_never_dropped() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();

    let mut store = seed_journal(journal_dir.path(), 4);
    let (space, _) = MockSpaceChecker::new(512 * 1024 * 1024);
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();

    // Activate initial valid G1.
    let g1 = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(4),
        space.clone(),
    )
    .run_to_completion(&CancelHandle::default())
    .unwrap();

    // Import a future graph envelope (version 82) into brain-graph-commands-v1
    // and checkpoint the journal so it must survive both journal & checkpoint.
    let raw_record = r#"{"version":82,"replacement":"future format"}"#;
    let key = format!("{:x}", Sha256::digest(raw_record.as_bytes()));
    let future_doc = LoroDoc::new();
    future_doc
        .get_map("brain-graph-commands-v1")
        .insert(&key, raw_record)
        .unwrap();
    store
        .import(&future_doc.export(ExportMode::all_updates()).unwrap())
        .unwrap();
    store.checkpoint().unwrap();
    drop(store);

    // Step the rebuilder: unknown envelope is carried during scanning and
    // reported at activation, never dropped.
    let mut rebuilder =
        BoundedRebuilder::new(journal_dir.path(), &manager, default_config(4), space);
    let cancel = CancelHandle::default();
    let mut saw_activating_phase = false;
    let err = loop {
        if rebuilder.phase() == RebuildPhase::Activating {
            saw_activating_phase = true;
            // Carried before activation!
            assert_eq!(rebuilder.unknown_envelopes().len(), 1);
            assert_eq!(rebuilder.unknown_envelopes()[0].version, 82);
            assert_eq!(rebuilder.unknown_envelopes()[0].raw_json, raw_record);
        }
        match rebuilder.step(&cancel) {
            Ok(StepOutcome::Progressed(_)) => {}
            Ok(StepOutcome::Completed(_)) => {
                panic!("activation must report unknown graph envelope instead of succeeding");
            }
            Err(err) => break err,
        }
    };
    assert!(saw_activating_phase);
    match err {
        RebuildError::UnknownEnvelopes { envelopes, .. } => {
            assert_eq!(envelopes.len(), 1);
            assert_eq!(envelopes[0].key, key);
            assert_eq!(envelopes[0].version, 82);
            assert_eq!(envelopes[0].raw_json, raw_record);
        }
        other => panic!("expected UnknownEnvelopes, got {other:?}"),
    }

    // Prior generation G1 remains active and readable, staging is clean.
    assert_eq!(
        manager.active_record().unwrap().generation,
        g1.record.generation
    );
    assert_eq!(fs::read_dir(manager.staging_dir()).unwrap().count(), 0);

    // The journal still carries the unknown envelope untouched (never dropped).
    let reopened = Store::open(journal_dir.path(), DEVICE).unwrap();
    assert!(matches!(
        reopened.graph_history(),
        Err(StorageError::Store(StoreError::Graph(
            GraphError::UnsupportedEnvelope(82)
        )))
    ));
}

#[test]
fn cancellation_mid_rebuild_cleans_staging_and_preserves_prior_generation() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();

    let mut store = seed_journal(journal_dir.path(), 10);
    let (space, _) = MockSpaceChecker::new(512 * 1024 * 1024);
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();

    let g1 = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(4),
        space.clone(),
    )
    .run_to_completion(&CancelHandle::default())
    .unwrap();

    store
        .append(create_note(11, [op(10)].into(), "Note 11"))
        .unwrap();
    drop(store);

    let cancel = CancelHandle::default();
    let mut rebuilder =
        BoundedRebuilder::new(journal_dir.path(), &manager, default_config(2), space);
    while rebuilder.phase() != RebuildPhase::StagingFacts {
        assert!(matches!(
            rebuilder.step(&cancel).unwrap(),
            StepOutcome::Progressed(_)
        ));
    }
    cancel.clone().cancel();
    let err = rebuilder.step(&cancel).unwrap_err();
    assert!(matches!(err, RebuildError::Cancelled));
    assert_eq!(fs::read_dir(manager.staging_dir()).unwrap().count(), 0);
    assert_eq!(
        manager.active_record().unwrap().generation,
        g1.record.generation
    );
}

#[test]
fn graph_placement_commands_rebuild_into_projection_with_shared_children() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();

    let mut store = seed_journal(journal_dir.path(), 3);
    let history = store.graph_history().unwrap();
    let (cmd_id, deps) = history.next_graph(DEVICE).unwrap();
    let extra_placement_id = PlacementId::Created(Creation {
        operation: cmd_id,
        slot: 0,
    });
    let place_cmd = PlacementCommand::Place(Placement {
        id: extra_placement_id,
        child: node(2),
        position: Position {
            parent: Parent::Item(node(1)),
            after: None,
            order: OrderKey(vec![1]),
        },
        lifecycle: Lifecycle::Live,
    });
    let cmd = Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id: cmd_id,
        dependencies: deps,
        changes: vec![Subchange::encode(Domain::Items, 1, &place_cmd).unwrap()],
        legacy: Vec::new(),
    };
    store.append_graph(&cmd, &[]).unwrap();
    drop(store);

    let (space, _) = MockSpaceChecker::new(512 * 1024 * 1024);
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();
    let report = BoundedRebuilder::new(journal_dir.path(), &manager, default_config(4), space)
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    assert_eq!(report.graph_commands_scanned, 1);

    let read = manager.open_read().unwrap();
    let children = read.children(Parent::Item(node(1)), None, 10).unwrap();
    assert_eq!(children.rows.len(), 1);
    assert_eq!(children.rows[0].id, extra_placement_id);
    assert_eq!(children.rows[0].child, node(2));

    let root_children = read.children(Parent::Root, None, 10).unwrap();
    assert!(
        root_children
            .rows
            .iter()
            .any(|p| p.id == PlacementId::Legacy(node(2)) && p.child == node(2)),
        "note 2 must keep its original root placement: {:?}",
        root_children.rows
    );
}

#[cfg(feature = "runtime")]
mod sqlite_rebuild_tests {
    use super::*;
    use grimoire_brain::graph::projection::rebuild::SqliteBackend;

    #[test]
    fn sqlite_generation_activation_pinning_and_restart_recovery() {
        let journal_dir = tempfile::tempdir().unwrap();
        let cache_dir = tempfile::tempdir().unwrap();

        let mut store = seed_journal(journal_dir.path(), 6);
        let (space, _) = MockSpaceChecker::new(512 * 1024 * 1024);
        let manager = GenerationManager::open(cache_dir.path(), SqliteBackend).unwrap();

        let g1 = BoundedRebuilder::new(
            journal_dir.path(),
            &manager,
            default_config(3),
            space.clone(),
        )
        .run_to_completion(&CancelHandle::default())
        .unwrap();
        let g1_path = manager.generation_path(&g1.record.filename);
        assert!(g1_path.is_file());

        // Pin a real SQLite WAL snapshot reader on G1.
        let read_g1 = manager.open_read().unwrap();
        assert_eq!(read_g1.item(node(6)).unwrap().status, ItemStatus::Live);

        // Append note 7 and activate G2 while read_g1 stays open.
        store
            .append(create_note(7, [op(6)].into(), "Note 7"))
            .unwrap();
        drop(store);

        let g2 = BoundedRebuilder::new(journal_dir.path(), &manager, default_config(3), space)
            .run_to_completion(&CancelHandle::default())
            .unwrap();
        assert!(g2.record.generation > g1.record.generation);

        let read_g2 = manager.open_read().unwrap();
        assert_eq!(read_g2.item(node(7)).unwrap().status, ItemStatus::Live);
        assert_eq!(read_g1.item(node(7)).unwrap().status, ItemStatus::Missing);
        assert!(g1_path.is_file());

        drop(read_g1);
        assert!(!g1_path.exists());
        drop(read_g2);
        drop(manager);

        // Cold restart with a brand-new GenerationManager<SqliteBackend> reads G2 directly from disk.
        let reopened = GenerationManager::open(cache_dir.path(), SqliteBackend).unwrap();
        assert!(matches!(
            reopened.health(Some(LIBRARY)),
            CacheHealth::Healthy(_)
        ));
        let after_restart = reopened.open_read().unwrap();
        assert_eq!(
            after_restart.item(node(7)).unwrap().status,
            ItemStatus::Live
        );
    }
}

/// 4906663229: when `ACTIVE` is renamed into place but syncing its directory
/// fails, the generation `ACTIVE` names must stay, and a reopened manager must
/// still open the cache.
#[test]
fn a_failed_directory_sync_after_the_active_rename_keeps_the_named_generation() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();
    let mut store = seed(journal_dir.path(), 3);
    let space: Arc<dyn SpaceChecker> = Arc::new(AmpleSpace);
    // The reference backend keeps generations in memory; a clone shares them.
    let backend = ReferenceBackend::new();
    let manager = GenerationManager::open(cache_dir.path(), backend.clone()).unwrap();
    let g1 = BoundedRebuilder::new(journal_dir.path(), &manager, config(4), space.clone())
        .run_to_completion(&CancelHandle::default())
        .unwrap();

    store.append(note_edit(4)).unwrap();
    drop(store);

    let mut failing = config(4);
    failing.fail_activation_manifest_sync = true;
    let err = BoundedRebuilder::new(journal_dir.path(), &manager, failing, space)
        .run_to_completion(&CancelHandle::default())
        .unwrap_err();
    assert!(matches!(err, RebuildError::Io(_)), "{err:?}");

    // `ACTIVE` names the new generation, and its file is still there.
    let CacheHealth::Healthy(active) = manager.health(Some(LIBRARY)) else {
        panic!("cache unhealthy: {:?}", manager.health(Some(LIBRARY)));
    };
    assert!(active.generation > g1.record.generation);
    assert!(manager.generation_path(&active.filename).is_file());
    // The running manager agrees with `ACTIVE`.
    assert_eq!(
        manager.active_record().unwrap().generation,
        active.generation
    );
    let read = manager.open_read().unwrap();
    assert_eq!(read.item(node(4)).unwrap().status, ItemStatus::Live);
    drop(read);
    drop(manager);

    // A reopened manager follows `ACTIVE` and opens the cache.
    let reopened = GenerationManager::open(cache_dir.path(), backend).unwrap();
    let read = reopened.open_read().unwrap();
    assert_eq!(read.generation(), active.generation);
    assert_eq!(read.item(node(4)).unwrap().status, ItemStatus::Live);
}

/// 4906675950: a note saved during the rebuild and then folded into a
/// checkpoint (its update file pruned) must still reach a cache marked
/// `Current`.
#[test]
fn checkpointed_saves_during_a_rebuild_are_caught_up() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();
    let mut writer = seed(journal_dir.path(), 5);
    let space: Arc<dyn SpaceChecker> = Arc::new(AmpleSpace);
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();

    let mut rebuilder = BoundedRebuilder::new(journal_dir.path(), &manager, config(4), space);
    step_until(&mut rebuilder, RebuildPhase::ScanningLegacyPages);

    // A save, then two checkpoints: the second prunes the save's update file.
    writer.append(note_edit(6)).unwrap();
    writer.checkpoint().unwrap();
    writer.checkpoint().unwrap();

    let report = rebuilder
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    let read = manager.open_read().unwrap();
    let saved = read.item(node(6)).unwrap().status == ItemStatus::Live;
    assert!(
        saved || report.record.status == StoredIndexStatus::Updating,
        "the cache omits note 6 but is marked {:?}",
        report.record.status
    );
    assert!(saved, "note 6 should be caught up");
    assert_eq!(report.record.status, StoredIndexStatus::Current);
}

/// 4906675955: a save that lands after the catch-up check and before
/// activation must not leave a cache that omits it marked `Current`.
#[test]
fn a_save_between_the_catch_up_check_and_activation_is_not_reported_current() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();
    let mut writer = seed(journal_dir.path(), 5);
    let space: Arc<dyn SpaceChecker> = Arc::new(AmpleSpace);
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();

    let mut rebuilder =
        BoundedRebuilder::new(journal_dir.path(), &manager, config(4), space.clone());
    step_until(&mut rebuilder, RebuildPhase::Activating);
    writer.append(note_edit(6)).unwrap();
    let report = rebuilder
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    let read = manager.open_read().unwrap();
    assert_eq!(read.item(node(6)).unwrap().status, ItemStatus::Live);
    assert_eq!(report.record.status, StoredIndexStatus::Current);
    drop(read);

    // With no catch-up rounds left, the cache is published as `Updating`.
    let mut no_rounds = config(4);
    no_rounds.catch_up_rounds = 0;
    let mut rebuilder = BoundedRebuilder::new(journal_dir.path(), &manager, no_rounds, space);
    step_until(&mut rebuilder, RebuildPhase::Activating);
    writer.append(note_edit(7)).unwrap();
    let report = rebuilder
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    let read = manager.open_read().unwrap();
    assert_eq!(read.item(node(7)).unwrap().status, ItemStatus::Missing);
    assert_eq!(report.record.status, StoredIndexStatus::Updating);
}

/// Two devices make type A extend B and B extend A at the same time. The cycle
/// check withholds one link, so the rebuilt index has to leave it out of
/// inheritance: an item typed A must not also count as B.
fn concurrent_type_cycle_journal(dir: &Path) -> grimoire_brain::graph::taxonomy::RelationId {
    use grimoire_brain::graph::publication::{Command, Domain, ENVELOPE_VERSION, Subchange};
    use grimoire_brain::graph::taxonomy::{
        Relation, RelationId, TAXONOMY_PAYLOAD_VERSION, TaxonomyCommand, TypeId,
    };
    use grimoire_brain::graph::{Creation, GraphOpId};

    let mut store = Store::open(dir, DEVICE).unwrap();
    let mut shared = Vec::new();
    for clock in 1..=3 {
        shared.push(store.append(note_edit(clock)).unwrap());
    }
    let ty_a = TypeId::Item(node(1));
    let ty_b = TypeId::Item(node(2));
    let command = |id: GraphOpId, deps: BTreeSet<_>, relation: Relation| Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id,
        dependencies: deps,
        changes: vec![
            Subchange::encode(
                Domain::Taxonomy,
                TAXONOMY_PAYLOAD_VERSION,
                &TaxonomyCommand::AddAssignment {
                    id: RelationId::Created(Creation {
                        operation: id,
                        slot: 0,
                    }),
                    relation,
                    observed: BTreeSet::new(),
                },
            )
            .unwrap(),
        ],
        legacy: Vec::new(),
    };
    let (typed, deps) = store.graph_history().unwrap().next_graph(DEVICE).unwrap();
    shared.push(
        store
            .append_graph(
                &command(
                    typed,
                    deps,
                    Relation::TypeMembership {
                        item: node(3),
                        member_of: ty_a,
                    },
                ),
                &[],
            )
            .unwrap(),
    );
    // A second device with the same history: both extensions are concurrent.
    let other_dir = tempfile::tempdir().unwrap();
    let mut other = Store::open(other_dir.path(), DEVICE + 1).unwrap();
    for bytes in &shared {
        other.import(bytes).unwrap();
    }
    let (ours, deps) = store.graph_history().unwrap().next_graph(DEVICE).unwrap();
    store
        .append_graph(
            &command(
                ours,
                deps,
                Relation::TypeExtension {
                    child: ty_a,
                    parent: ty_b,
                },
            ),
            &[],
        )
        .unwrap();
    let (theirs, deps) = other
        .graph_history()
        .unwrap()
        .next_graph(DEVICE + 1)
        .unwrap();
    assert_eq!(theirs.clock, ours.clock);
    let bytes = other
        .append_graph(
            &command(
                theirs,
                deps,
                Relation::TypeExtension {
                    child: ty_b,
                    parent: ty_a,
                },
            ),
            &[],
        )
        .unwrap();
    store.import(&bytes).unwrap();
    RelationId::Created(Creation {
        operation: ours,
        slot: 0,
    })
}

#[test]
fn a_withheld_type_extension_is_not_inherited_after_a_rebuild() {
    use grimoire_brain::graph::taxonomy::TypeId;

    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();
    concurrent_type_cycle_journal(journal_dir.path());
    let space: Arc<dyn SpaceChecker> = Arc::new(AmpleSpace);
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();
    BoundedRebuilder::new(journal_dir.path(), &manager, config(4), space)
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    let read = manager.open_read().unwrap();
    // The later device's B -> A wins; A -> B is withheld, so A has no parent.
    assert_eq!(
        read.effective_types(node(3)).unwrap(),
        vec![TypeId::Item(node(1))]
    );
}

#[cfg(feature = "runtime")]
#[test]
fn a_withheld_type_extension_is_not_inherited_in_the_sqlite_index() {
    use grimoire_brain::graph::projection::rebuild::SqliteBackend;
    use grimoire_brain::graph::taxonomy::TypeId;

    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();
    concurrent_type_cycle_journal(journal_dir.path());
    let space: Arc<dyn SpaceChecker> = Arc::new(AmpleSpace);
    let manager = GenerationManager::open(cache_dir.path(), SqliteBackend).unwrap();
    BoundedRebuilder::new(journal_dir.path(), &manager, config(4), space)
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    let read = manager.open_read().unwrap();
    assert_eq!(
        read.effective_types(node(3)).unwrap(),
        vec![TypeId::Item(node(1))]
    );
}

/// 4906658511: domain replay runs one domain per step, and a cancel between
/// those steps stops the rebuild before the next domain, with nothing
/// activated.
#[test]
fn domain_replay_takes_several_steps_and_stops_between_them_when_cancelled() {
    let journal_dir = tempfile::tempdir().unwrap();
    drop(seed(journal_dir.path(), 3));
    let space: Arc<dyn SpaceChecker> = Arc::new(AmpleSpace);

    let cache_dir = tempfile::tempdir().unwrap();
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();
    let mut rebuilder =
        BoundedRebuilder::new(journal_dir.path(), &manager, config(4), space.clone());
    step_until(&mut rebuilder, RebuildPhase::ReplayingDomains);
    let cancel = CancelHandle::default();
    let mut replay_steps = 0;
    while rebuilder.phase() == RebuildPhase::ReplayingDomains {
        match rebuilder.step(&cancel).unwrap() {
            StepOutcome::Progressed(progress) => {
                assert_eq!(progress.phase, RebuildPhase::ReplayingDomains);
                assert!(progress.units_processed <= 4);
            }
            StepOutcome::Completed(_) => panic!("finished during domain replay"),
        }
        replay_steps += 1;
    }
    // History and library check, snapshot, lift, items, edges, taxonomy, fields.
    assert!(
        replay_steps >= 6,
        "expected >= 6 replay steps, got {replay_steps}"
    );
    assert_eq!(rebuilder.phase(), RebuildPhase::StagingFacts);

    // At batch size 1, domain replay steps must grow with library size.
    let small_steps = {
        let cache_dir = tempfile::tempdir().unwrap();
        let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();
        let mut rebuilder =
            BoundedRebuilder::new(journal_dir.path(), &manager, config(1), space.clone());
        step_until(&mut rebuilder, RebuildPhase::ReplayingDomains);
        let mut steps = 0usize;
        while rebuilder.phase() == RebuildPhase::ReplayingDomains {
            match rebuilder.step(&cancel).unwrap() {
                StepOutcome::Progressed(p) => assert!(p.units_processed <= 1),
                StepOutcome::Completed(_) => panic!("finished during domain replay"),
            }
            steps += 1;
        }
        steps
    };
    let large_dir = tempfile::tempdir().unwrap();
    drop(seed(large_dir.path(), 15));
    let large_steps = {
        let cache_dir = tempfile::tempdir().unwrap();
        let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();
        let mut rebuilder =
            BoundedRebuilder::new(large_dir.path(), &manager, config(1), space.clone());
        step_until(&mut rebuilder, RebuildPhase::ReplayingDomains);
        let mut steps = 0usize;
        while rebuilder.phase() == RebuildPhase::ReplayingDomains {
            match rebuilder.step(&cancel).unwrap() {
                StepOutcome::Progressed(p) => assert!(p.units_processed <= 1),
                StepOutcome::Completed(_) => panic!("finished during domain replay"),
            }
            if steps == 0 {
                assert_eq!(
                    rebuilder.phase(),
                    RebuildPhase::ReplayingDomains,
                    "first batch-1 replay step must leave remaining replay work"
                );
            }
            steps += 1;
        }
        steps
    };
    assert!(
        large_steps >= small_steps + 12,
        "expected replay steps at batch 1 to grow by at least the 12 added items: small={small_steps}, large={large_steps}"
    );

    let cache_dir = tempfile::tempdir().unwrap();
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();
    let mut rebuilder = BoundedRebuilder::new(journal_dir.path(), &manager, config(4), space);
    step_until(&mut rebuilder, RebuildPhase::ReplayingDomains);
    for _ in 0..3 {
        rebuilder.step(&CancelHandle::default()).unwrap();
        assert_eq!(rebuilder.phase(), RebuildPhase::ReplayingDomains);
    }
    let cancel = CancelHandle::default();
    cancel.cancel();
    let err = rebuilder.step(&cancel).unwrap_err();
    assert!(matches!(err, RebuildError::Cancelled), "{err:?}");
    assert_eq!(rebuilder.phase(), RebuildPhase::Finished);
    assert!(manager.active_record().is_none());
}

#[test]
fn bounded_rebuilder_equivalence_across_batch_sizes_reference_and_sqlite() {
    let journal_dir = tempfile::tempdir().unwrap();
    let meta = build_section3_fixture(journal_dir.path());

    let base_cache = tempfile::tempdir().unwrap();
    let base_mgr = GenerationManager::open(base_cache.path(), ReferenceBackend::new()).unwrap();
    run_checked_rebuild(journal_dir.path(), &base_mgr, 100_000);
    let baseline = base_mgr.open_read().unwrap();

    assert!(
        !meta.editions.is_empty(),
        "fixture must include at least one edition"
    );
    for &key in &meta.editions {
        let edition = baseline
            .edition(key)
            .unwrap()
            .unwrap_or_else(|| panic!("fixture edition {key:?} missing from baseline rebuild"));
        assert_eq!(
            edition.bibliography.get("edition").and_then(|v| v.as_str()),
            Some("1st"),
            "fixture edition bibliography mismatch for {key:?}"
        );
    }

    for batch in [1usize, 2, 7, 128] {
        let cache_dir = tempfile::tempdir().unwrap();
        let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();
        run_checked_rebuild(journal_dir.path(), &manager, batch);
        let read = manager.open_read().unwrap();
        assert_read_surfaces_equal(&baseline, &read, &meta, &format!("reference batch={batch}"));
    }

    #[cfg(feature = "runtime")]
    {
        let sql_base_cache = tempfile::tempdir().unwrap();
        let sql_base_mgr = GenerationManager::open(sql_base_cache.path(), SqliteBackend).unwrap();
        run_checked_rebuild(journal_dir.path(), &sql_base_mgr, 100_000);
        let sql_baseline = sql_base_mgr.open_read().unwrap();
        assert_read_surfaces_equal(
            &baseline,
            &sql_baseline,
            &meta,
            "reference vs sqlite baseline",
        );

        for batch in [1usize, 2, 7, 128] {
            let cache_dir = tempfile::tempdir().unwrap();
            let manager = GenerationManager::open(cache_dir.path(), SqliteBackend).unwrap();
            run_checked_rebuild(journal_dir.path(), &manager, batch);
            let read = manager.open_read().unwrap();
            assert_read_surfaces_equal(
                &sql_baseline,
                &read,
                &meta,
                &format!("sqlite batch={batch}"),
            );
        }
    }
}

fn snapshot_dir_tree(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut out = BTreeMap::new();
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let rel = path.strip_prefix(base).unwrap().to_path_buf();
            let file_type = entry.file_type().unwrap();
            if file_type.is_dir() {
                out.insert(rel, None);
                walk(base, &path, out);
            } else {
                out.insert(rel, Some(fs::read(&path).unwrap()));
            }
        }
    }
    walk(root, root, &mut out);
    out
}

fn check_cancel_at_every_step<B: GenerationBackend>(
    journal_dir: &Path,
    probe_node: NodeId,
    make_backend: impl Fn() -> B,
    label: &str,
) {
    let space: Arc<dyn SpaceChecker> = Arc::new(AmpleSpace);

    let cache_dir = tempfile::tempdir().unwrap();
    let manager = GenerationManager::open(cache_dir.path(), make_backend()).unwrap();
    let prior_report = BoundedRebuilder::new(journal_dir, &manager, config(128), space.clone())
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    let pinned_prior = manager.open_read().unwrap();
    let expected_item = pinned_prior.item(probe_node).unwrap();
    let active_bytes_before = fs::read(manager.graph_cache_dir().join("ACTIVE")).unwrap();
    let gens_before = snapshot_dir_tree(&manager.graph_cache_dir().join("generations"));

    let probe_cache = tempfile::tempdir().unwrap();
    let probe_mgr = GenerationManager::open(probe_cache.path(), make_backend()).unwrap();
    let total_steps = run_checked_rebuild(journal_dir, &probe_mgr, 7);
    assert!(
        total_steps > 10,
        "{label}: expected >10 steps, got {total_steps}"
    );

    let writer_lock = journal_dir.join("writer.lock");
    let _ = fs::remove_file(&writer_lock);
    let journal_before = snapshot_dir_tree(journal_dir);

    for cancel_at in 0..total_steps {
        let mut rebuilder = BoundedRebuilder::new(journal_dir, &manager, config(7), space.clone());
        let cancel = CancelHandle::default();
        let mut saw_staging = false;
        for _ in 0..cancel_at {
            if matches!(
                rebuilder.phase(),
                RebuildPhase::StagingFacts
                    | RebuildPhase::CheckingCatchUp
                    | RebuildPhase::Activating
            ) {
                saw_staging = true;
            }
            match rebuilder.step(&cancel).unwrap() {
                StepOutcome::Progressed(_) => {}
                StepOutcome::Completed(_) => {
                    panic!("{label}: completed early before cancel_at={cancel_at}")
                }
            }
        }
        if matches!(
            rebuilder.phase(),
            RebuildPhase::StagingFacts | RebuildPhase::CheckingCatchUp | RebuildPhase::Activating
        ) {
            saw_staging = true;
        }
        cancel.cancel();
        let err = rebuilder.step(&cancel).unwrap_err();
        assert!(
            matches!(err, RebuildError::Cancelled),
            "{label}: cancel_at={cancel_at} expected Cancelled, got {err:?}"
        );
        assert_eq!(
            rebuilder.phase(),
            RebuildPhase::Finished,
            "{label}: cancel_at={cancel_at} phase should be Finished"
        );

        let staging_entries: Vec<_> = fs::read_dir(manager.graph_cache_dir().join("staging"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert!(
            staging_entries.is_empty(),
            "{label}: cancel_at={cancel_at} left staging files: {staging_entries:?}"
        );
        if !saw_staging {
            assert!(
                !writer_lock.exists(),
                "{label}: cancel_at={cancel_at} created writer.lock before staging"
            );
        }
        assert_eq!(
            fs::read(manager.graph_cache_dir().join("ACTIVE")).unwrap(),
            active_bytes_before,
            "{label}: cancel_at={cancel_at} modified ACTIVE"
        );
        assert_eq!(
            snapshot_dir_tree(&manager.graph_cache_dir().join("generations")),
            gens_before,
            "{label}: cancel_at={cancel_at} modified generations/"
        );
        assert_eq!(
            manager.active_record().unwrap(),
            prior_report.record,
            "{label}: cancel_at={cancel_at} changed active record"
        );
        assert_eq!(pinned_prior.generation(), prior_report.record.generation);
        assert_eq!(
            pinned_prior.item(probe_node).unwrap(),
            expected_item,
            "{label}: cancel_at={cancel_at} changed pinned_prior read"
        );
        let reopened_read = manager.open_read().unwrap();
        assert_eq!(
            reopened_read.item(probe_node).unwrap(),
            expected_item,
            "{label}: cancel_at={cancel_at} changed reopened read"
        );
        assert_eq!(
            snapshot_dir_tree(journal_dir),
            journal_before,
            "{label}: cancel_at={cancel_at} modified journal"
        );
    }
}

#[test]
fn cancel_at_every_step_leaves_nothing_staged_and_journal_untouched() {
    let journal_dir = tempfile::tempdir().unwrap();
    let meta = build_section3_fixture(journal_dir.path());
    let probe_node = meta.nodes[0];

    check_cancel_at_every_step(
        journal_dir.path(),
        probe_node,
        ReferenceBackend::new,
        "reference",
    );

    #[cfg(feature = "runtime")]
    check_cancel_at_every_step(journal_dir.path(), probe_node, || SqliteBackend, "sqlite");
}

fn seed_scalable_library(dir: &Path, count: u64) {
    let mut store = Store::open(dir, DEVICE_A).unwrap();
    let mut prev: Option<OpId> = None;
    for clock in 1..=count {
        let id = op_by(DEVICE_A, clock);
        let deps = prev.into_iter().collect();
        store
            .append(Edit {
                id,
                dependencies: deps,
                change: Change::CreateWithText {
                    place: Place {
                        parent: None,
                        after: prev.map(NodeId::Note),
                    },
                    text: format!("Note {clock} with {{{{c1::card {clock}}}}}"),
                    tag: None,
                },
            })
            .unwrap();
        prev = Some(id);
    }
    for idx in (2..=count).step_by(5) {
        let (cmd_id, deps) = store.graph_history().unwrap().next_graph(DEVICE_A).unwrap();
        let cmd = Command {
            version: ENVELOPE_VERSION,
            library: LIBRARY,
            id: cmd_id,
            dependencies: deps,
            changes: vec![
                Subchange::encode(
                    Domain::Edges,
                    EDGE_PAYLOAD_VERSION,
                    &EdgeCommand::CreateEdge {
                        id: EdgeId::Created(Creation {
                            operation: cmd_id,
                            slot: 0,
                        }),
                        from: note_by(DEVICE_A, idx - 1),
                        to: note_by(DEVICE_A, idx),
                        kind: EdgeKind::Plain,
                        details: None,
                    },
                )
                .unwrap(),
            ],
            legacy: Vec::new(),
        };
        store.append_graph(&cmd, &[]).unwrap();
    }
}

fn count_phase_steps(journal_dir: &Path, batch_size: usize) -> (usize, usize) {
    let cache_dir = tempfile::tempdir().unwrap();
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();
    let space: Arc<dyn SpaceChecker> = Arc::new(AmpleSpace);
    let mut rebuilder = BoundedRebuilder::new(journal_dir, &manager, config(batch_size), space);
    let cancel = CancelHandle::default();
    let mut replay_steps = 0usize;
    let mut staging_steps = 0usize;
    loop {
        match rebuilder.step(&cancel).unwrap() {
            StepOutcome::Progressed(p) => {
                assert!(
                    p.units_processed <= batch_size,
                    "batch_size={batch_size} phase={:?} units_processed={}",
                    p.phase,
                    p.units_processed
                );
                match p.phase {
                    RebuildPhase::ReplayingDomains => {
                        if replay_steps == 0 && batch_size == 1 {
                            assert_eq!(
                                rebuilder.phase(),
                                RebuildPhase::ReplayingDomains,
                                "first batch-1 replay step must leave work for the next call"
                            );
                        }
                        replay_steps += 1;
                    }
                    RebuildPhase::StagingFacts => {
                        if staging_steps == 0 && batch_size == 1 {
                            assert_eq!(
                                rebuilder.phase(),
                                RebuildPhase::StagingFacts,
                                "first batch-1 staging step must leave work for the next call"
                            );
                        }
                        staging_steps += 1;
                    }
                    _ => {}
                }
            }
            StepOutcome::Completed(_) => return (replay_steps, staging_steps),
        }
    }
}

#[test]
fn large_library_domain_replay_and_staging_scale_with_batch_size() {
    let small_dir = tempfile::tempdir().unwrap();
    seed_scalable_library(small_dir.path(), 10);

    let large_dir = tempfile::tempdir().unwrap();
    seed_scalable_library(large_dir.path(), 120);

    let (small_replay_b1, small_stage_b1) = count_phase_steps(small_dir.path(), 1);
    let (large_replay_b1, large_stage_b1) = count_phase_steps(large_dir.path(), 1);
    let (large_replay_b32, large_stage_b32) = count_phase_steps(large_dir.path(), 32);

    assert!(
        large_replay_b1 > small_replay_b1 * 4,
        "domain replay steps must grow with library size at batch 1: small={small_replay_b1}, large={large_replay_b1}"
    );
    assert!(
        large_replay_b1 > large_replay_b32 * 4,
        "domain replay steps must shrink with larger batch size: b1={large_replay_b1}, b32={large_replay_b32}"
    );
    assert!(
        large_stage_b1 > small_stage_b1 * 4,
        "staging steps must grow with library size at batch 1: small={small_stage_b1}, large={large_stage_b1}"
    );
    assert!(
        large_stage_b1 > large_stage_b32 * 4,
        "staging steps must shrink with larger batch size: b1={large_stage_b1}, b32={large_stage_b32}"
    );
}
