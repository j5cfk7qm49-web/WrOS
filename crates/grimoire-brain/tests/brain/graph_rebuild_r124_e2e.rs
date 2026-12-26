#![cfg(test)]
//! End-to-end tests for round-124 step 4: resumable Brain cache rebuild
//! wired into `BoundedRebuilder`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{FixedOffset, TimeZone};
use grimoire_brain::graph::edges::{
    Direction, EDGE_PAYLOAD_VERSION, EdgeCommand, EdgeId, EdgeKind,
};
use grimoire_brain::graph::fields::{
    Cardinality, Choice, ChoiceId, EntryId, FIELDS_PAYLOAD_VERSION, FieldBinding, FieldCommand,
    FieldDefinition, Restrictions, StoredValue, Value, ValueKind,
};
use grimoire_brain::graph::items::{
    OrderKey, PAYLOAD_VERSION as ITEM_PAYLOAD_VERSION, Parent, Placement, PlacementCommand,
    PlacementId, Position, move_placement_command,
};
use grimoire_brain::graph::projection::rebuild::{
    BoundedRebuilder, GenerationBackend, GenerationManager, RebuildConfig, RebuildError,
    RebuildPhase, ReferenceBackend, SpaceChecker, StepOutcome,
};
use grimoire_brain::graph::projection::{ProjectionError, ReadRevision};
use grimoire_brain::graph::publication::{
    Command, Domain, ENVELOPE_VERSION, LegacyMember, LegacyRole, Subchange,
};
use grimoire_brain::graph::query::{CancelHandle, Limits, SavedDefinition};
use grimoire_brain::graph::taxonomy::{
    Relation, RelationId, TAXONOMY_PAYLOAD_VERSION, TagId, TaxonomyCommand, TypeId,
};
use grimoire_brain::graph::{Creation, GraphOpId, LibraryId, Lifecycle, OperationId};
use grimoire_brain::library::{Bibliography, Edition, EditionKey};
use grimoire_brain::loro_store::PagedLoroStore;
use grimoire_brain::model::{Change, Edit, FieldId, NodeId, OpId, Place};
use grimoire_brain::review::{CardKey, Review, cards_for_text};
use grimoire_brain::schema::SavedQuery;
use grimoire_brain::storage::Journal;

#[cfg(feature = "runtime")]
use grimoire_brain::graph::projection::rebuild::SqliteBackend;

type Store = Journal<PagedLoroStore>;

const DEVICE_A: u64 = 11;
const DEVICE_B: u64 = 22;
const LIBRARY: LibraryId = LibraryId(1240);

struct AmpleSpace;

impl SpaceChecker for AmpleSpace {
    fn available_bytes(&self, _path: &Path) -> io::Result<u64> {
        Ok(512 * 1024 * 1024)
    }
}

fn op(device: u64, clock: u64) -> OpId {
    OpId { clock, device }
}

fn note(device: u64, clock: u64) -> NodeId {
    NodeId::Note(op(device, clock))
}

fn config(batch_size: usize) -> RebuildConfig {
    RebuildConfig {
        batch_size,
        default_library: LIBRARY,
        ..RebuildConfig::default()
    }
}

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

    let n1 = op(DEVICE_A, 1);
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

    let n2 = op(DEVICE_A, 2);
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
    let n3 = op(DEVICE_A, 3);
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
    let rev_op = op(DEVICE_A, 4);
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

    let n5 = op(DEVICE_A, 5);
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

    let del5 = op(DEVICE_A, 6);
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

    let rest5 = op(DEVICE_A, 7);
    append_a(
        &mut store_a,
        Edit {
            id: rest5,
            dependencies: [del5].into(),
            change: Change::Restore { deletion: del5 },
        },
    );

    let n8 = op(DEVICE_A, 8);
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

    let undo8 = op(DEVICE_A, 9);
    append_a(
        &mut store_a,
        Edit {
            id: undo8,
            dependencies: [n8].into(),
            change: Change::Undo { target: n8 },
        },
    );

    let redo8 = op(DEVICE_A, 10);
    append_a(
        &mut store_a,
        Edit {
            id: redo8,
            dependencies: [undo8].into(),
            change: Change::Undo { target: undo8 },
        },
    );

    let n11 = op(DEVICE_A, 11);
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

    let n12 = op(DEVICE_A, 12);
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

    let sq_op = op(DEVICE_A, 13);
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

    let n14 = op(DEVICE_A, 14);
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

    let del14 = op(DEVICE_A, 15);
    let del14_bytes = store_a
        .append(Edit {
            id: del14,
            dependencies: [n14].into(),
            change: Change::Delete {
                members: [NodeId::Note(n14)].into(),
            },
        })
        .unwrap();

    let edit14_b = op(DEVICE_B, 15);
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
    let move5_b = op(DEVICE_B, 16);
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
    let missing_legacy = op(99, 1);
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
    let pending_legacy = op(99, 2);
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
    let pending_member = op(99, base_id.clock);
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
        let id = op(DEVICE_A, clock);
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
                        from: note(DEVICE_A, idx - 1),
                        to: note(DEVICE_A, idx),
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
