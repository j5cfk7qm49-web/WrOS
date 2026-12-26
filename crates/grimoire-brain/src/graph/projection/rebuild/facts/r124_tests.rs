use std::collections::{BTreeMap, BTreeSet};

use chrono::{FixedOffset, TimeZone};

use super::*;
use crate::graph::edges::{EDGE_PAYLOAD_VERSION, EdgeCommand, EdgeId, EdgeKind};
use crate::graph::fields::{
    Cardinality, Choice, ChoiceId, EntryId, FIELDS_PAYLOAD_VERSION, FieldBinding, FieldCommand,
    FieldDefinition, Restrictions, StoredValue, Value, ValueKind,
};
use crate::graph::publication::{Command, Domain, ENVELOPE_VERSION, History, Subchange};
use crate::graph::step::{UNBOUNDED, run_to_completion};
use crate::graph::taxonomy::{Relation, RelationId, TAXONOMY_PAYLOAD_VERSION, TaxonomyCommand};
use crate::graph::{Creation, GraphOpId, LibraryId, Lifecycle, OperationId};
use crate::library::{Bibliography, Edition};
use crate::model::{Change, Edit, FieldId, NodeId, OpId, Place};
use crate::review::{CardKey, Review, cards_for_text};
use crate::schema::SavedQuery;

/// Unchanged reference copy of `collect_fact_changes` preserved before
/// replacing it with streaming [`FactEmitter`].
fn collect_fact_changes_reference(domains: &ReplayedDomains) -> Vec<FactChange> {
    let items = domains.items.as_ref().unwrap();
    let edges = domains.edges.as_ref().unwrap();
    let taxonomy = domains.taxonomy.as_ref().unwrap();
    let fields = domains.fields.as_ref().unwrap();
    let snapshot = domains.snapshot.as_ref().unwrap();

    let mut facts = Vec::new();

    for (&id, item) in items.items() {
        let status = items.status(id);
        if status == ItemStatus::Missing {
            continue;
        }
        facts.push(FactChange::Item(
            id,
            Some(ItemRead {
                status,
                item: Some(item.clone()),
            }),
        ));
    }

    for (&id, placement) in items.placements() {
        facts.push(FactChange::Placement(id, Some(placement.clone())));
    }

    for (&id, record) in edges.edges() {
        facts.push(FactChange::Edge(id, Some(record.clone())));
    }

    for (id, def) in taxonomy.type_definitions() {
        facts.push(FactChange::Type(id, Some(def)));
    }
    for (id, def) in taxonomy.tag_definitions() {
        facts.push(FactChange::Tag(id, Some(def)));
    }
    let withheld: BTreeSet<_> = taxonomy
        .type_cycle_conflicts()
        .iter()
        .map(|conflict| conflict.id)
        .collect();
    for (id, assignment) in taxonomy.assignments() {
        if withheld.contains(&id) {
            continue;
        }
        facts.push(FactChange::Assignment(id, Some(assignment)));
    }

    for &field_id in &domains.field_ids {
        if let Some(def) = fields.definition(field_id) {
            facts.push(FactChange::Field(field_id, Some(def)));
        }
    }

    let taxonomy_view = ReplayTaxonomyView { taxonomy, items };

    let mut emitted_bindings = BTreeSet::new();
    for &item_id in items.items().keys() {
        for read in fields.field_reads(&taxonomy_view, item_id) {
            for binding in read.bindings {
                if emitted_bindings.insert((binding.owner, binding.field)) {
                    facts.push(FactChange::Binding(
                        binding.owner,
                        binding.field,
                        Some(binding),
                    ));
                }
            }
            if !read.validation.agreed.is_empty() || !read.validation.diagnostics.is_empty() {
                facts.push(FactChange::FieldValidation(
                    item_id,
                    read.definition.id,
                    Some(read.validation),
                ));
            }
        }
    }
    // CR250-026: then every other binding the field store holds, resolved as
    // for an item of that type alone.
    for (&owner, field_ids) in &domains.indexes.bindings_by_owner {
        for &field in field_ids {
            if emitted_bindings.contains(&(owner, field)) {
                continue;
            }
            let view = OneTypeView {
                owner,
                base: ReplayTaxonomyView { taxonomy, items },
            };
            if let Some(binding) = fields
                .effective_field(&view, PROBE_ITEM, field)
                .bindings
                .into_iter()
                .find(|binding| binding.owner == owner)
            {
                facts.push(FactChange::Binding(owner, field, Some(binding)));
            }
        }
    }
    for &entry_id in &domains.entry_ids {
        if let Some(entry) = fields.entry(entry_id) {
            facts.push(FactChange::Entry(entry_id, Some(entry)));
        }
    }

    for (key, edition) in snapshot.library_editions() {
        facts.push(FactChange::Edition(key, Some(edition.clone())));
    }

    for (&node, item) in items.items() {
        let fallback;
        let cards = match snapshot.saved_cards(node) {
            Some(saved) => saved,
            None => {
                fallback = cards_for_text(&item.body, &[], initial_card_identity(node));
                &fallback
            }
        };
        for card in cards {
            let key = CardKey { node, id: card.id };
            facts.push(FactChange::Card(key, Some(card.clone())));
        }
    }
    for (op_id, review) in snapshot.review_events() {
        if review.is_valid() {
            facts.push(FactChange::Review(op_id, Box::new(*review)));
        }
    }

    for (&node, def) in fields.saved_queries() {
        facts.push(FactChange::SavedQuery(node, Some(def.clone())));
    }

    facts
}

fn build_rich_history() -> History {
    const DEV: u64 = 7;
    const LIB: LibraryId = LibraryId(77);
    let op = |clock: u64| OpId { clock, device: DEV };
    let mut legacy = BTreeMap::new();
    let mut commands = BTreeMap::new();

    let n1 = op(1);
    legacy.insert(
        n1,
        Edit {
            id: n1,
            dependencies: BTreeSet::new(),
            change: Change::CreateWithText {
                place: Place::default(),
                text: "Type owner".into(),
                tag: None,
            },
        },
    );

    let multi_text = "Study: {{c1::one}} {{c2::two}} {{c3::three}} {{c4::four}}";
    let n2 = op(2);
    legacy.insert(
        n2,
        Edit {
            id: n2,
            dependencies: [n1].into(),
            change: Change::CreateWithText {
                place: Place {
                    parent: None,
                    after: Some(NodeId::Note(n1)),
                },
                text: multi_text.into(),
                tag: None,
            },
        },
    );

    let cards = cards_for_text(multi_text, &[], n2);
    assert!(cards.len() >= 4);
    let rev = op(3);
    let offset = FixedOffset::east_opt(0).unwrap();
    legacy.insert(
        rev,
        Edit {
            id: rev,
            dependencies: [n2].into(),
            change: Change::ReviewCard {
                review: Review {
                    card: CardKey {
                        node: NodeId::Note(n2),
                        id: cards[0].id,
                    },
                    grade: 4,
                    rating_map: 1,
                    observed_at: offset.timestamp_opt(1_700_000_000, 0).unwrap(),
                    effective_at: 1_700_000_000,
                },
            },
        },
    );

    let n4 = op(4);
    let mut bib = Bibliography::new();
    bib.insert("title".into(), "Emitter Test Book".into());
    bib.insert("type".into(), "book".into());
    legacy.insert(
        n4,
        Edit {
            id: n4,
            dependencies: [rev].into(),
            change: Change::CreateWork {
                place: Place::default(),
                edition: Edition::new(bib, 1_700_000_050),
            },
        },
    );

    let n5 = op(5);
    legacy.insert(
        n5,
        Edit {
            id: n5,
            dependencies: [n4].into(),
            change: Change::SetSearch {
                node: NodeId::Note(n1),
                query: Some(SavedQuery::Text("Study".into())),
            },
        },
    );

    let ty = TypeId::Item(NodeId::Note(n1));
    let cmd1 = GraphOpId {
        clock: 10,
        device: DEV,
    };
    let f1 = FieldId::Graph(Creation {
        operation: cmd1,
        slot: 0,
    });
    let f2 = FieldId::Graph(Creation {
        operation: cmd1,
        slot: 1,
    });
    let f3 = FieldId::Graph(Creation {
        operation: cmd1,
        slot: 2,
    });
    let c1 = ChoiceId::Created(Creation {
        operation: cmd1,
        slot: 3,
    });
    commands.insert(
        cmd1,
        Command {
            version: ENVELOPE_VERSION,
            library: LIB,
            id: cmd1,
            dependencies: [OperationId::Legacy(n5)].into(),
            changes: vec![
                Subchange::encode(
                    Domain::Edges,
                    EDGE_PAYLOAD_VERSION,
                    &EdgeCommand::CreateEdge {
                        id: EdgeId::Created(Creation {
                            operation: cmd1,
                            slot: 0,
                        }),
                        from: NodeId::Note(n1),
                        to: NodeId::Note(n2),
                        kind: EdgeKind::Plain,
                        details: Some("rel".into()),
                    },
                )
                .unwrap(),
                Subchange::encode(
                    Domain::Taxonomy,
                    TAXONOMY_PAYLOAD_VERSION,
                    &TaxonomyCommand::AddAssignment {
                        id: RelationId::Created(Creation {
                            operation: cmd1,
                            slot: 0,
                        }),
                        relation: Relation::TypeMembership {
                            item: NodeId::Note(n2),
                            member_of: ty,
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
                            id: f1,
                            name: "Kind".into(),
                            kind: ValueKind::Choice,
                            restrictions: Restrictions::default(),
                            choices: vec![Choice {
                                id: c1.clone(),
                                label: "Primary".into(),
                                lifecycle: Lifecycle::Live,
                            }],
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
                            name: "Author".into(),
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
                            name: "Notes".into(),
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
                            owner: ty,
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
                            owner: ty,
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
                            owner: ty,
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
                            operation: cmd1,
                            slot: 0,
                        }),
                        item: NodeId::Note(n2),
                        field: f1,
                        value: Some(StoredValue {
                            typed: Some(Value::Choice(c1)),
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
                            operation: cmd1,
                            slot: 1,
                        }),
                        item: NodeId::Note(n2),
                        field: f2,
                        value: Some(StoredValue {
                            typed: Some(Value::Text("Ada".into())),
                            original: Some("Ada".into()),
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
                            operation: cmd1,
                            slot: 2,
                        }),
                        item: NodeId::Note(n2),
                        field: f3,
                        value: Some(StoredValue {
                            typed: Some(Value::Text("Note body".into())),
                            original: Some("Note body".into()),
                        }),
                        observed: BTreeSet::new(),
                    },
                )
                .unwrap(),
            ],
            legacy: Vec::new(),
        },
    );

    History::new(legacy, commands).unwrap()
}

fn replay_domains(history: &History) -> ReplayedDomains {
    let mut replay = DomainReplay::new();
    run_to_completion(UNBOUNDED, &CancelHandle::default(), |b, c| {
        replay.step(history, b, c)
    })
    .unwrap()
}

#[test]
fn streaming_fact_emitter_matches_whole_collection_for_every_batch_size() {
    let history = build_rich_history();
    let reference_domains = replay_domains(&history);
    let expected = collect_fact_changes_reference(&reference_domains);
    assert!(
        expected.len() > 20,
        "expected a rich fact stream, got {}",
        expected.len()
    );

    let cancel = CancelHandle::default();
    for batch_size in [1usize, 2, 5, 128] {
        let mut domains = replay_domains(&history);
        let mut emitter = FactEmitter::new();
        let mut emitted = Vec::new();
        let mut steps = 0usize;
        loop {
            let batch = emitter
                .next_batch(&mut domains, batch_size, &cancel)
                .unwrap();
            assert!(
                batch.changes.len() <= batch_size,
                "batch_size={batch_size} emitted {} changes",
                batch.changes.len()
            );
            assert!(
                batch.units <= batch_size,
                "batch_size={batch_size} reported {} units",
                batch.units
            );
            emitted.extend(batch.changes);
            steps += 1;
            if batch.done {
                break;
            }
        }
        assert_eq!(
            emitted, expected,
            "FactEmitter stream diverged from reference at batch_size={batch_size}"
        );
        assert!(domains.edges.is_none());
        assert!(domains.taxonomy.is_none());
        assert!(domains.items.is_none());
        assert!(domains.snapshot.is_none());
        assert!(domains.fields.is_none());
        if batch_size == 1 {
            assert!(
                steps >= expected.len(),
                "batch_size=1 should take at least one step per fact"
            );
        }
    }
}
