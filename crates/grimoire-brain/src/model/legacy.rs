//! Interpret the shipped v1 replay as stable graph records. Legacy moves,
//! split/join, Undo, frozen deletions and their restores use v1 replay rules.

use crate::graph::edges::{Edge, EdgeAlternatives, EdgeId, EdgeKind, EdgeRecord};
use crate::graph::fields::{
    Cardinality, Choice, ChoiceId, Diagnostic, DiagnosticKind, EntryId, FieldBinding,
    FieldDefinition, FieldEntry, FiniteNumber, Restrictions, StoredValue, Value, ValueKind,
};
use crate::graph::items::{Item, OrderKey, Parent, Placement, PlacementId, Position, TextToken};
use crate::graph::query::SavedDefinition;
use crate::graph::taxonomy::{
    Assignment, Relation, RelationId, TagDefinition, TypeDefinition, TypeId,
};
use crate::graph::{Lifecycle, OperationId, Version};
use crate::schema::FieldKind;

use super::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LegacyLift {
    pub items: BTreeMap<NodeId, Item>,
    pub placements: BTreeMap<PlacementId, Placement>,
    pub edges: BTreeMap<EdgeId, EdgeRecord>,
    pub aliases: BTreeMap<NodeId, NodeId>,
    pub tags: BTreeMap<NodeId, TagDefinition>,
    pub companion_types: BTreeMap<TypeId, TypeDefinition>,
    pub assignments: BTreeMap<RelationId, Assignment>,
    pub fields: BTreeMap<(TypeId, FieldId), LegacyField>,
    pub entries: BTreeMap<EntryId, FieldEntry>,
    pub diagnostics: Vec<Diagnostic>,
    pub queries: BTreeMap<NodeId, Vec<Version<Option<SavedDefinition>>>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegacyField {
    pub definition: FieldDefinition,
    pub binding: FieldBinding,
    pub versions: Vec<Version<FieldSpec>>,
    pub history: Vec<Version<FieldSpec>>,
}

impl Snapshot {
    /// A small-fixture reference lift. The snapshot itself remains the v1
    /// compatibility view and carries original Library and Review records.
    pub fn lift_legacy(&self) -> LegacyLift {
        let mut stepper = LegacyLiftStepper::new();
        let Ok(lift) = run_to_completion(UNBOUNDED, &CancelHandle::default(), |budget, cancel| {
            stepper.step(self, budget, cancel)
        });
        lift
    }
}

#[derive(Debug)]
enum LegacyLiftStage {
    Aliases {
        cursor: Option<NodeId>,
    },
    Order {
        parent_cursor: Option<Option<NodeId>>,
        sibling_index: usize,
    },
    NodesPass1 {
        cursor: Option<NodeId>,
    },
    Tags {
        cursor: Option<NodeId>,
    },
    NodesPass2 {
        cursor: Option<NodeId>,
    },
    Done,
}

/// Resumable, budgeted lifter from a v1 [`Snapshot`] to [`LegacyLift`].
#[derive(Debug)]
pub(crate) struct LegacyLiftStepper {
    stage: LegacyLiftStage,
    tags: BTreeSet<NodeId>,
    lift: LegacyLift,
}

impl LegacyLiftStepper {
    pub(crate) fn new() -> Self {
        Self {
            stage: LegacyLiftStage::Aliases { cursor: None },
            tags: Builtin::ALL.into_iter().map(NodeId::Builtin).collect(),
            lift: LegacyLift::default(),
        }
    }

    pub(crate) fn step(
        &mut self,
        snapshot: &Snapshot,
        budget: usize,
        cancel: &CancelHandle,
    ) -> Result<StepStatus<LegacyLift>, Infallible> {
        assert!(budget >= 1, "a step budget must be at least 1");
        let mut units = 0usize;
        loop {
            if cancel.is_cancelled() || units >= budget {
                return Ok(StepStatus::More { units });
            }
            match self.stage {
                LegacyLiftStage::Aliases { cursor } => {
                    let range = match cursor {
                        None => snapshot.aliases.range(..),
                        Some(last) => snapshot
                            .aliases
                            .range((Bound::Excluded(last), Bound::Unbounded)),
                    };
                    let mut next_cursor = cursor;
                    let mut stopped = false;
                    for (&from, &to) in range {
                        if cancel.is_cancelled() || units >= budget {
                            stopped = true;
                            break;
                        }
                        self.lift.aliases.insert(from, to);
                        next_cursor = Some(from);
                        units += 1;
                    }
                    if stopped {
                        self.stage = LegacyLiftStage::Aliases {
                            cursor: next_cursor,
                        };
                        return Ok(StepStatus::More { units });
                    }
                    self.stage = LegacyLiftStage::Order {
                        parent_cursor: None,
                        sibling_index: 0,
                    };
                }
                LegacyLiftStage::Order {
                    parent_cursor,
                    mut sibling_index,
                } => {
                    let parent = match parent_cursor {
                        None => match snapshot.order.iter().next() {
                            Some((&first_parent, _)) => first_parent,
                            None => {
                                self.stage = LegacyLiftStage::NodesPass1 { cursor: None };
                                continue;
                            }
                        },
                        Some(current) => current,
                    };
                    if let Some(siblings) = snapshot.order.get(&parent) {
                        while sibling_index < siblings.len() {
                            if cancel.is_cancelled() || units >= budget {
                                self.stage = LegacyLiftStage::Order {
                                    parent_cursor: Some(parent),
                                    sibling_index,
                                };
                                return Ok(StepStatus::More { units });
                            }
                            let child = siblings[sibling_index];
                            let id = PlacementId::Legacy(child);
                            self.lift.placements.insert(
                                id,
                                Placement {
                                    id,
                                    child,
                                    position: Position {
                                        parent: parent.map_or(Parent::Root, Parent::Item),
                                        after: sibling_index.checked_sub(1).map(|previous| {
                                            PlacementId::Legacy(siblings[previous])
                                        }),
                                        order: OrderKey(vec![sibling_index as u64 + 1]),
                                    },
                                    lifecycle: lifecycle(!snapshot.aliases.contains_key(&child)),
                                },
                            );
                            sibling_index += 1;
                            units += 1;
                        }
                    }
                    match snapshot
                        .order
                        .range((Bound::Excluded(parent), Bound::Unbounded))
                        .next()
                    {
                        Some((&next_parent, _)) => {
                            self.stage = LegacyLiftStage::Order {
                                parent_cursor: Some(next_parent),
                                sibling_index: 0,
                            };
                        }
                        None => {
                            self.stage = LegacyLiftStage::NodesPass1 { cursor: None };
                        }
                    }
                }
                LegacyLiftStage::NodesPass1 { cursor } => {
                    let range = match cursor {
                        None => snapshot.nodes.range(..),
                        Some(last) => snapshot
                            .nodes
                            .range((Bound::Excluded(last), Bound::Unbounded)),
                    };
                    let mut next_cursor = cursor;
                    let mut stopped = false;
                    for (&id, note) in range {
                        if cancel.is_cancelled() || units >= budget {
                            stopped = true;
                            break;
                        }
                        if note.created || !note.text.is_empty() {
                            self.lift.items.insert(
                                id,
                                Item {
                                    id,
                                    lifecycle: lifecycle(
                                        note.created
                                            && !snapshot.hidden.contains(&id)
                                            && !snapshot.aliases.contains_key(&id),
                                    ),
                                    body: snapshot.body(id).unwrap_or_default(),
                                    tokens: note
                                        .text
                                        .iter()
                                        .map(|&token_id| {
                                            let token = &snapshot.tokens[&token_id];
                                            TextToken {
                                                id: token_id,
                                                present: token.present,
                                                alternatives: versions(&token.text, String::clone),
                                            }
                                        })
                                        .collect(),
                                },
                            );
                        }
                        for (&to, presence) in &note.links {
                            let edge_id = EdgeId::Legacy { from: id, to };
                            self.lift.edges.insert(
                                edge_id,
                                EdgeRecord {
                                    edge: Edge {
                                        id: edge_id,
                                        from: id,
                                        to,
                                        kind: EdgeKind::Plain,
                                        details: None,
                                        lifecycle: lifecycle(presence.present()),
                                    },
                                    alternatives: EdgeAlternatives {
                                        presence: versions(presence, |value| *value),
                                        ..EdgeAlternatives::default()
                                    },
                                },
                            );
                        }
                        if !note.query.0.is_empty() {
                            self.lift.queries.insert(
                                id,
                                versions(&note.query, |query| query.clone().map(Into::into)),
                            );
                        }
                        self.tags.extend(note.tags.keys().copied());
                        if !note.schema.is_empty() {
                            self.tags.insert(id);
                        }
                        next_cursor = Some(id);
                        units += 1;
                    }
                    if stopped {
                        self.stage = LegacyLiftStage::NodesPass1 {
                            cursor: next_cursor,
                        };
                        return Ok(StepStatus::More { units });
                    }
                    self.stage = LegacyLiftStage::Tags { cursor: None };
                }
                LegacyLiftStage::Tags { cursor } => {
                    let mut next_cursor = cursor;
                    let mut stopped = false;
                    loop {
                        let next_tag = match next_cursor {
                            None => self.tags.iter().next().copied(),
                            Some(last) => self
                                .tags
                                .range((Bound::Excluded(last), Bound::Unbounded))
                                .next()
                                .copied(),
                        };
                        let Some(tag) = next_tag else {
                            break;
                        };
                        if cancel.is_cancelled() || units >= budget {
                            stopped = true;
                            break;
                        }
                        let state = lifecycle(!snapshot.hidden.contains(&tag));
                        self.lift.tags.insert(
                            tag,
                            TagDefinition {
                                id: tag,
                                lifecycle: state,
                            },
                        );
                        let defaults = default_fields(tag);
                        let specs = snapshot.fields_for_tag(tag);
                        if !specs.is_empty() {
                            let owner = TypeId::LegacyCompanion(tag);
                            self.lift.companion_types.insert(
                                owner,
                                TypeDefinition {
                                    id: owner,
                                    lifecycle: state,
                                },
                            );
                            for (field, spec) in specs {
                                let versions = snapshot
                                    .nodes
                                    .get(&tag)
                                    .and_then(|note| note.schema.get(&field))
                                    .map_or_else(Vec::new, |specs| {
                                        versions(specs, FieldSpec::clone)
                                    });
                                let mut history = Vec::new();
                                if let Some(default_spec) = defaults.get(&field) {
                                    history.push(Version {
                                        origin: OperationId::Legacy(OpId {
                                            clock: 0,
                                            device: 0,
                                        }),
                                        value: default_spec.clone(),
                                    });
                                }
                                if let Some(specs) = snapshot
                                    .nodes
                                    .get(&tag)
                                    .and_then(|note| note.schema_history.get(&field))
                                {
                                    history.extend(specs.iter().map(|(&id, spec)| Version {
                                        origin: OperationId::Legacy(id),
                                        value: spec.clone(),
                                    }));
                                }
                                self.lift.fields.insert(
                                    (owner, field),
                                    LegacyField {
                                        definition: field_definition(field, &spec, state),
                                        binding: FieldBinding {
                                            owner,
                                            field,
                                            cardinality: Cardinality::One,
                                            essential: spec.required,
                                            shown: true,
                                            restrictions: Restrictions::default(),
                                        },
                                        versions,
                                        history,
                                    },
                                );
                            }
                        }
                        next_cursor = Some(tag);
                        units += 1;
                    }
                    if stopped {
                        self.stage = LegacyLiftStage::Tags {
                            cursor: next_cursor,
                        };
                        return Ok(StepStatus::More { units });
                    }
                    self.tags.clear();
                    self.stage = LegacyLiftStage::NodesPass2 { cursor: None };
                }
                LegacyLiftStage::NodesPass2 { cursor } => {
                    let range = match cursor {
                        None => snapshot.nodes.range(..),
                        Some(last) => snapshot
                            .nodes
                            .range((Bound::Excluded(last), Bound::Unbounded)),
                    };
                    let mut next_cursor = cursor;
                    let mut stopped = false;
                    for (&item, note) in range {
                        if cancel.is_cancelled() || units >= budget {
                            stopped = true;
                            break;
                        }
                        for (&tag, value) in &note.tags {
                            lift_assignment(
                                &mut self.lift,
                                Relation::TagMembership { item, tag },
                                value,
                            );
                            let member_of = TypeId::LegacyCompanion(tag);
                            if self.lift.companion_types.contains_key(&member_of) {
                                lift_assignment(
                                    &mut self.lift,
                                    Relation::TypeMembership { item, member_of },
                                    value,
                                );
                            }
                        }
                        let mut specs = BTreeMap::new();
                        // v1 chose the first matching tag.
                        for (field, spec) in snapshot
                            .tags(item)
                            .flat_map(|tag| snapshot.fields_for_tag(tag))
                        {
                            specs.entry(field).or_insert(spec);
                        }
                        for (&field, values) in &note.fields {
                            let id = EntryId::Legacy { item, field };
                            let versions = versions(values, |raw| {
                                raw.as_ref().map(|raw| StoredValue {
                                    original: Some(raw.clone()),
                                    typed: specs
                                        .get(&field)
                                        .and_then(|spec| legacy_value(field, &spec.kind, raw)),
                                })
                            });
                            for (present, kind) in [
                                (versions.len() > 1, DiagnosticKind::ValueConflict),
                                (
                                    versions.iter().any(|version| {
                                        version
                                            .value
                                            .as_ref()
                                            .is_some_and(|value| value.typed.is_none())
                                    }),
                                    DiagnosticKind::Unparseable,
                                ),
                            ] {
                                if present {
                                    self.lift.diagnostics.push(Diagnostic {
                                        item,
                                        field,
                                        entry: Some(id),
                                        kind,
                                    });
                                }
                            }
                            self.lift.entries.insert(
                                id,
                                FieldEntry {
                                    id,
                                    item,
                                    field,
                                    versions,
                                },
                            );
                        }
                        next_cursor = Some(item);
                        units += 1;
                    }
                    if stopped {
                        self.stage = LegacyLiftStage::NodesPass2 {
                            cursor: next_cursor,
                        };
                        return Ok(StepStatus::More { units });
                    }
                    self.stage = LegacyLiftStage::Done;
                    return Ok(StepStatus::Done {
                        value: std::mem::take(&mut self.lift),
                        units,
                    });
                }
                LegacyLiftStage::Done => {
                    unreachable!("LegacyLiftStepper::step called after completion")
                }
            }
        }
    }
}

fn lifecycle(live: bool) -> Lifecycle {
    if live {
        Lifecycle::Live
    } else {
        Lifecycle::Removed
    }
}

fn versions<T, U>(values: &Values<T>, lift: impl Fn(&T) -> U) -> Vec<Version<U>> {
    values
        .0
        .iter()
        .map(|(id, value)| Version {
            origin: OperationId::Legacy(*id),
            value: lift(value),
        })
        .collect()
}

fn lift_assignment(lift: &mut LegacyLift, relation: Relation, values: &Values<bool>) {
    let id = RelationId::Legacy(relation);
    lift.assignments.insert(
        id,
        Assignment {
            id,
            relation,
            observed_additions: values
                .0
                .iter()
                .filter_map(|&(id, present)| present.then_some(OperationId::Legacy(id)))
                .collect(),
            presence: versions(values, |present| *present),
            lifecycle: lifecycle(values.present()),
        },
    );
}

pub(crate) fn field_definition(
    id: FieldId,
    spec: &FieldSpec,
    lifecycle: Lifecycle,
) -> FieldDefinition {
    let mut choices = Vec::new();
    let mut restrictions = Restrictions::default();
    let kind = match &spec.kind {
        FieldKind::Text => ValueKind::Text,
        FieldKind::Number => ValueKind::Number,
        FieldKind::Date => ValueKind::Date,
        FieldKind::Link => ValueKind::Link,
        FieldKind::Url => ValueKind::Url,
        FieldKind::File => ValueKind::FileHash,
        FieldKind::Choice(labels) => {
            let mut seen = BTreeSet::new();
            for label in labels.iter().filter(|label| seen.insert(*label)) {
                choices.push(Choice {
                    id: ChoiceId::Legacy {
                        field: id,
                        label: label.clone(),
                    },
                    label: label.clone(),
                    lifecycle,
                });
            }
            restrictions.permitted = Some(
                choices
                    .iter()
                    .map(|choice| Value::Choice(choice.id.clone()))
                    .collect(),
            );
            ValueKind::Choice
        }
    };
    FieldDefinition {
        id,
        name: spec.name.clone(),
        kind,
        restrictions,
        choices,
        lifecycle,
    }
}

fn legacy_value(field: FieldId, kind: &FieldKind, raw: &str) -> Option<Value> {
    if !kind.accepts(raw) {
        return None;
    }
    Some(match kind {
        FieldKind::Text => Value::Text(raw.into()),
        FieldKind::Number => Value::Number(FiniteNumber::try_from(raw.parse::<f64>().ok()?).ok()?),
        FieldKind::Date => Value::Date(raw.parse().ok()?),
        FieldKind::Link => Value::Link(raw.parse().ok()?),
        FieldKind::Url => Value::Url(raw.into()),
        FieldKind::Choice(_) => Value::Choice(ChoiceId::Legacy {
            field,
            label: raw.into(),
        }),
        FieldKind::File => {
            let mut hash = [0; 32];
            for (index, byte) in hash.iter_mut().enumerate() {
                *byte = u8::from_str_radix(&raw[index * 2..index * 2 + 2], 16).ok()?;
            }
            Value::FileHash(hash)
        }
    })
}
