//! CR250-026: a field bound to a type that no item has yet must still reach
//! the cache, because bindings were only found through items.

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::graph::fields::{
    Cardinality, FIELDS_PAYLOAD_VERSION, FieldBinding, FieldCommand, FieldDefinition, Restrictions,
    ValueKind,
};
use crate::graph::publication::{Command, Domain, ENVELOPE_VERSION, History, Subchange};
use crate::graph::step::{UNBOUNDED, run_to_completion};
use crate::graph::taxonomy::{Relation, RelationId, TAXONOMY_PAYLOAD_VERSION, TaxonomyCommand};
use crate::graph::{Creation, GraphOpId, LibraryId, Lifecycle, OperationId};
use crate::model::{Change, Edit, FieldId, NodeId, OpId, Place};

const DEV: u64 = 5;
const LIB: LibraryId = LibraryId(55);

fn op(clock: u64) -> OpId {
    OpId { clock, device: DEV }
}

fn note(clock: u64, text: &str, after: Option<u64>) -> Edit {
    Edit {
        id: op(clock),
        dependencies: after.map(op).into_iter().collect(),
        change: Change::CreateWithText {
            place: Place {
                parent: None,
                after: after.map(|c| NodeId::Note(op(c))),
            },
            text: text.into(),
            tag: None,
        },
    }
}

fn define(field: FieldId, name: &str) -> Subchange {
    Subchange::encode(
        Domain::Fields,
        FIELDS_PAYLOAD_VERSION,
        &FieldCommand::DefineField {
            definition: FieldDefinition {
                id: field,
                name: name.into(),
                kind: ValueKind::Text,
                restrictions: Restrictions::default(),
                choices: Vec::new(),
                lifecycle: Lifecycle::Live,
            },
            observed: BTreeSet::new(),
        },
    )
    .unwrap()
}

fn define_type(id: TypeId) -> Subchange {
    Subchange::encode(
        Domain::Taxonomy,
        TAXONOMY_PAYLOAD_VERSION,
        &TaxonomyCommand::DefineType {
            id,
            observed: BTreeSet::new(),
        },
    )
    .unwrap()
}

fn bind(owner: TypeId, field: FieldId, essential: bool) -> FieldBinding {
    FieldBinding {
        owner,
        field,
        cardinality: Cardinality::One,
        essential,
        shown: true,
        restrictions: Restrictions::default(),
    }
}

fn bind_change(binding: FieldBinding) -> Subchange {
    Subchange::encode(
        Domain::Fields,
        FIELDS_PAYLOAD_VERSION,
        &FieldCommand::BindField {
            binding,
            observed: BTreeSet::new(),
        },
    )
    .unwrap()
}

/// Notes 1 ("Person") and 2 ("Place") act as types. Note 3 is a Person.
/// "Born" is bound to Person, "Founded" to Place, which no item has.
fn history() -> (History, TypeId, TypeId, FieldId, FieldId) {
    let mut legacy = BTreeMap::new();
    for edit in [
        note(1, "Person", None),
        note(2, "Place", Some(1)),
        note(3, "Invented Ada", Some(2)),
    ] {
        legacy.insert(edit.id, edit);
    }
    let person = TypeId::Item(NodeId::Note(op(1)));
    let place = TypeId::Item(NodeId::Note(op(2)));
    let cmd = GraphOpId {
        clock: 10,
        device: DEV,
    };
    let born = FieldId::Graph(Creation {
        operation: cmd,
        slot: 0,
    });
    let founded = FieldId::Graph(Creation {
        operation: cmd,
        slot: 1,
    });
    let mut commands = BTreeMap::new();
    commands.insert(
        cmd,
        Command {
            version: ENVELOPE_VERSION,
            library: LIB,
            id: cmd,
            dependencies: [OperationId::Legacy(op(3))].into(),
            changes: vec![
                define_type(person),
                define_type(place),
                Subchange::encode(
                    Domain::Taxonomy,
                    TAXONOMY_PAYLOAD_VERSION,
                    &TaxonomyCommand::AddAssignment {
                        id: RelationId::Created(Creation {
                            operation: cmd,
                            slot: 0,
                        }),
                        relation: Relation::TypeMembership {
                            item: NodeId::Note(op(3)),
                            member_of: person,
                        },
                        observed: BTreeSet::new(),
                    },
                )
                .unwrap(),
                define(born, "Born"),
                define(founded, "Founded"),
                bind_change(bind(person, born, false)),
                bind_change(bind(place, founded, true)),
            ],
            legacy: Vec::new(),
        },
    );
    (
        History::new(legacy, commands).unwrap(),
        person,
        place,
        born,
        founded,
    )
}

fn emit_all(history: &History, batch_size: usize) -> Vec<FactChange> {
    let mut replay = DomainReplay::new();
    let mut domains = run_to_completion(UNBOUNDED, &CancelHandle::default(), |b, c| {
        replay.step(history, b, c)
    })
    .unwrap();
    let mut emitter = FactEmitter::new();
    let mut facts = Vec::new();
    loop {
        let batch = emitter
            .next_batch(&mut domains, batch_size, &CancelHandle::default())
            .unwrap();
        assert!(batch.changes.len() <= batch_size);
        facts.extend(batch.changes);
        if batch.done {
            break;
        }
    }
    facts
}

#[test]
fn a_binding_on_a_type_no_item_has_yet_is_emitted() {
    let (history, person, place, born, founded) = history();
    for batch_size in [1, 3, 128] {
        let facts = emit_all(&history, batch_size);
        let bindings: Vec<_> = facts
            .iter()
            .filter_map(|fact| match fact {
                // Built-in companion types carry their own lifted bindings;
                // only the invented types matter here.
                FactChange::Binding(owner @ TypeId::Item(_), field, Some(binding)) => {
                    Some((*owner, *field, binding.clone()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            bindings,
            vec![
                (person, born, bind(person, born, false)),
                (place, founded, bind(place, founded, true)),
            ],
            "batch_size={batch_size}"
        );
    }
}
