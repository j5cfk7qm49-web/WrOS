use std::collections::{BTreeMap, BTreeSet};

use chrono::DateTime;

use super::legacy::{LegacyField, LegacyLift, LegacyLiftStepper, field_definition};
use super::*;
use crate::graph::edges::{Edge, EdgeAlternatives, EdgeId, EdgeKind, EdgeRecord};
use crate::graph::fields::{
    Cardinality, Diagnostic, DiagnosticKind, EntryId, FieldBinding, FieldEntry, FiniteNumber,
    Restrictions, StoredValue, Value,
};
use crate::graph::items::{Item, OrderKey, Parent, Placement, PlacementId, Position, TextToken};
use crate::graph::publication::History;
use crate::graph::query::CancelHandle;
use crate::graph::step::{StepStatus, UNBOUNDED, run_to_completion};
use crate::graph::taxonomy::{
    Assignment, Relation, RelationId, TagDefinition, TypeDefinition, TypeId,
};
use crate::graph::{GraphOpId, Lifecycle, OperationId, Version};
use crate::library::{Edition, EditionKey, Media, MediaKind};
use crate::review::{CardKey, Review, cards_for_text};
use crate::schema::{FieldKind, FieldSpec, SavedQuery, default_fields};

pub(crate) const CHUNK_SIZES: [usize; 7] = [1, 2, 3, 7, 32, 128, UNBOUNDED];

/// Verbatim copy of the original monolithic `Model::snapshot` before round 131.
fn model_snapshot_reference(model: &Model) -> Snapshot {
    let mut pending = BTreeSet::new();
    let mut view = Snapshot::default();
    #[cfg(feature = "runtime")]
    {
        view.frontier.clock = model.edits.last_key_value().map_or(0, |(id, _)| id.clock);
    }
    for (&id, edit) in &model.edits {
        if edit
            .dependencies
            .iter()
            .any(|dependency| pending.contains(dependency) || !model.edits.contains_key(dependency))
        {
            pending.insert(id);
        } else {
            #[cfg(feature = "runtime")]
            view.frontier.observe(id, &edit.dependencies);
        }
    }
    let ready = || model.edits.iter().filter(|(id, _)| !pending.contains(*id));
    let mut undone = BTreeSet::new();
    let mut restored = BTreeSet::new();
    for (&id, edit) in ready().rev() {
        if undone.contains(&id) {
            continue;
        }
        match edit.change {
            Change::Undo { target } => {
                undone.insert(target);
            }
            Change::Restore { deletion } => {
                restored.insert(deletion);
            }
            _ => {}
        }
    }
    let deletions: Vec<_> = ready()
        .filter(|(id, _)| !undone.contains(*id) && !restored.contains(*id))
        .filter_map(|(id, edit)| match &edit.change {
            Change::Delete { members } => Some((*id, members)),
            _ => None,
        })
        .collect();
    view.hidden.extend(
        deletions
            .iter()
            .flat_map(|(_, members)| members.iter().copied()),
    );

    for (&id, edit) in ready() {
        let active = !undone.contains(&id);
        let blocked = |node| {
            deletions.iter().any(|(deletion, members)| {
                members.contains(&node) && !model.depends_on(*deletion, id)
            })
        };
        let content: &Change = if let Change::NoteCards {
            node,
            content,
            cards,
            added_links,
        } = &edit.change
        {
            if active {
                view.card_sets
                    .entry(*node)
                    .or_default()
                    .assign(model, id, cards.clone());
                for target in added_links {
                    view.nodes
                        .entry(*node)
                        .or_default()
                        .links
                        .entry(*target)
                        .or_default()
                        .assign(model, id, true);
                }
            }
            content
        } else {
            &edit.change
        };
        if let Change::ReviewCard { review } = content {
            view.reviews.insert(id, *review);
        }
        match content {
            Change::Create { node, place } => view.create(*node, *place, active),
            Change::CreateWork { place, edition } => {
                let node = NodeId::Note(id);
                view.create(node, *place, active);
                view.insert_text(id, node, None, edition.title().to_owned(), active);
                if active {
                    view.nodes
                        .entry(node)
                        .or_default()
                        .tags
                        .entry(NodeId::Builtin(edition.source_tag()))
                        .or_default()
                        .assign(model, id, true);
                    let key = EditionKey {
                        work: node,
                        edition: id,
                    };
                    view.editions
                        .entry(key)
                        .or_default()
                        .assign(model, id, edition.clone());
                }
            }
            Change::CreateWithText { place, text, tag } => {
                let node = NodeId::Note(id);
                view.create(node, *place, active);
                view.insert_text(id, node, None, text.clone(), active);
                if active && let Some(tag) = tag {
                    view.nodes
                        .entry(node)
                        .or_default()
                        .tags
                        .entry(*tag)
                        .or_default()
                        .assign(model, id, true);
                }
            }
            Change::InsertText { node, after, text } => {
                view.insert_text(id, *node, *after, text.clone(), active);
            }
            Change::Split { right, .. } if !active => {
                view.nodes.entry(*right).or_default();
            }
            _ if !active => {}
            Change::Move { node, place } => {
                view.move_node(*node, *place);
            }
            Change::Split { at, right } => {
                if let Some(owner) = view.tokens.get(at).map(|token| token.owner)
                    && !blocked(owner)
                {
                    view.split(owner, *at, *right);
                } else {
                    view.nodes.entry(*right).or_default();
                }
            }
            Change::Join { left, right } => {
                let owner = view.resolve(*left);
                if !blocked(owner) && !blocked(*right) {
                    view.join(owner, *right);
                }
            }
            Change::EditText { token, text } => {
                if let Some(token) = view.tokens.get_mut(token) {
                    token.text.assign(model, id, text.clone());
                }
            }
            Change::SetField { node, field, value } => {
                view.nodes
                    .entry(*node)
                    .or_default()
                    .fields
                    .entry(*field)
                    .or_default()
                    .assign(model, id, value.clone());
            }
            Change::SetTag { node, tag, present } => {
                view.nodes
                    .entry(*node)
                    .or_default()
                    .tags
                    .entry(*tag)
                    .or_default()
                    .assign(model, id, *present);
            }
            Change::DefineField { tag, field, spec } => {
                let note = view.nodes.entry(*tag).or_default();
                note.schema
                    .entry(*field)
                    .or_default()
                    .assign(model, id, spec.clone());
                note.schema_history
                    .entry(*field)
                    .or_default()
                    .insert(id, spec.clone());
            }
            Change::SetLink {
                node,
                target,
                present,
            } => view
                .nodes
                .entry(*node)
                .or_default()
                .links
                .entry(*target)
                .or_default()
                .assign(model, id, *present),
            Change::SetSearch { node, query } => {
                view.nodes
                    .entry(*node)
                    .or_default()
                    .query
                    .assign(model, id, query.clone())
            }
            Change::PutEdition { key, edition } => {
                view.editions
                    .entry(*key)
                    .or_default()
                    .assign(model, id, edition.clone())
            }
            _ => {}
        }
    }
    view.pending = pending;
    #[cfg(feature = "runtime")]
    {
        view.frontier.complete = view.pending.is_empty();
    }
    view
}

/// Verbatim copy of the original monolithic `History::v1_snapshot` before round 131.
fn v1_snapshot_reference(history: &History) -> Result<Snapshot, ModelError> {
    let mut model = Model::default();
    for edit in history.legacy.values() {
        model.insert(edit.clone())?;
    }
    Ok(model_snapshot_reference(&model))
}

fn ref_lifecycle(live: bool) -> Lifecycle {
    if live {
        Lifecycle::Live
    } else {
        Lifecycle::Removed
    }
}

fn ref_versions<T, U>(values: &Values<T>, lift: impl Fn(&T) -> U) -> Vec<Version<U>> {
    values
        .0
        .iter()
        .map(|(id, value)| Version {
            origin: OperationId::Legacy(*id),
            value: lift(value),
        })
        .collect()
}

fn ref_lift_assignment(lift: &mut LegacyLift, relation: Relation, values: &Values<bool>) {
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
            presence: ref_versions(values, |present| *present),
            lifecycle: ref_lifecycle(values.present()),
        },
    );
}

fn ref_legacy_value(field: FieldId, kind: &FieldKind, raw: &str) -> Option<Value> {
    if !kind.accepts(raw) {
        return None;
    }
    Some(match kind {
        FieldKind::Text => Value::Text(raw.into()),
        FieldKind::Number => Value::Number(FiniteNumber::try_from(raw.parse::<f64>().ok()?).ok()?),
        FieldKind::Date => Value::Date(raw.parse().ok()?),
        FieldKind::Link => Value::Link(raw.parse().ok()?),
        FieldKind::Url => Value::Url(raw.into()),
        FieldKind::Choice(_) => Value::Choice(crate::graph::fields::ChoiceId::Legacy {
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

/// Verbatim copy of the original monolithic `Snapshot::lift_legacy` before round 131.
fn lift_legacy_reference(snapshot: &Snapshot) -> LegacyLift {
    let mut lift = LegacyLift {
        aliases: snapshot.aliases.clone(),
        ..LegacyLift::default()
    };
    for (parent, siblings) in &snapshot.order {
        for (index, &child) in siblings.iter().enumerate() {
            let id = PlacementId::Legacy(child);
            lift.placements.insert(
                id,
                Placement {
                    id,
                    child,
                    position: Position {
                        parent: parent.map_or(Parent::Root, Parent::Item),
                        after: index
                            .checked_sub(1)
                            .map(|previous| PlacementId::Legacy(siblings[previous])),
                        order: OrderKey(vec![index as u64 + 1]),
                    },
                    lifecycle: ref_lifecycle(!snapshot.aliases.contains_key(&child)),
                },
            );
        }
    }

    let mut tags: BTreeSet<_> = Builtin::ALL.into_iter().map(NodeId::Builtin).collect();
    for (&id, note) in &snapshot.nodes {
        if note.created || !note.text.is_empty() {
            lift.items.insert(
                id,
                Item {
                    id,
                    lifecycle: ref_lifecycle(
                        note.created
                            && !snapshot.hidden.contains(&id)
                            && !snapshot.aliases.contains_key(&id),
                    ),
                    body: snapshot.body(id).unwrap_or_default(),
                    tokens: note
                        .text
                        .iter()
                        .map(|&id| {
                            let token = &snapshot.tokens[&id];
                            TextToken {
                                id,
                                present: token.present,
                                alternatives: ref_versions(&token.text, String::clone),
                            }
                        })
                        .collect(),
                },
            );
        }
        for (&to, presence) in &note.links {
            let edge_id = EdgeId::Legacy { from: id, to };
            lift.edges.insert(
                edge_id,
                EdgeRecord {
                    edge: Edge {
                        id: edge_id,
                        from: id,
                        to,
                        kind: EdgeKind::Plain,
                        details: None,
                        lifecycle: ref_lifecycle(presence.present()),
                    },
                    alternatives: EdgeAlternatives {
                        presence: ref_versions(presence, |value| *value),
                        ..EdgeAlternatives::default()
                    },
                },
            );
        }
        if !note.query.0.is_empty() {
            lift.queries.insert(
                id,
                ref_versions(&note.query, |query| query.clone().map(Into::into)),
            );
        }
        tags.extend(note.tags.keys().copied());
        if !note.schema.is_empty() {
            tags.insert(id);
        }
    }

    for tag in tags {
        let state = ref_lifecycle(!snapshot.hidden.contains(&tag));
        lift.tags.insert(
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
            lift.companion_types.insert(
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
                    .map_or_else(Vec::new, |specs| ref_versions(specs, FieldSpec::clone));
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
                lift.fields.insert(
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
    }

    for (&item, note) in &snapshot.nodes {
        for (&tag, value) in &note.tags {
            ref_lift_assignment(&mut lift, Relation::TagMembership { item, tag }, value);
            let member_of = TypeId::LegacyCompanion(tag);
            if lift.companion_types.contains_key(&member_of) {
                ref_lift_assignment(
                    &mut lift,
                    Relation::TypeMembership { item, member_of },
                    value,
                );
            }
        }
        let mut specs = BTreeMap::new();
        for (field, spec) in snapshot
            .tags(item)
            .flat_map(|tag| snapshot.fields_for_tag(tag))
        {
            specs.entry(field).or_insert(spec);
        }
        for (&field, values) in &note.fields {
            let id = EntryId::Legacy { item, field };
            let versions = ref_versions(values, |raw| {
                raw.as_ref().map(|raw| StoredValue {
                    original: Some(raw.clone()),
                    typed: specs
                        .get(&field)
                        .and_then(|spec| ref_legacy_value(field, &spec.kind, raw)),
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
                    lift.diagnostics.push(Diagnostic {
                        item,
                        field,
                        entry: Some(id),
                        kind,
                    });
                }
            }
            lift.entries.insert(
                id,
                FieldEntry {
                    id,
                    item,
                    field,
                    versions,
                },
            );
        }
    }
    lift
}

pub(crate) fn op(clock: u64, device: u64) -> OpId {
    OpId { clock, device }
}

fn note_id(clock: u64, device: u64) -> NodeId {
    NodeId::Note(op(clock, device))
}

fn make_edit(clock: u64, device: u64, deps: &[OpId], change: Change) -> Edit {
    Edit {
        id: op(clock, device),
        dependencies: deps.iter().copied().collect(),
        change,
    }
}

/// Comprehensive fixture exercising notes, splits, joins (aliases), deletions,
/// restores, undos (including undo of undo), tags, fields (with conflicts and
/// unparseable diagnostics), links, editions, cards, reviews, saved queries,
/// and pending edits.
fn rich_legacy_history() -> History {
    let mut legacy = BTreeMap::new();
    let mut push = |e: Edit| {
        legacy.insert(e.id, e);
    };

    let today = NodeId::Today("2026-12-15".parse().unwrap());
    let e1 = make_edit(
        1,
        1,
        &[],
        Change::Create {
            node: today,
            place: Place::default(),
        },
    );
    let e2 = make_edit(
        2,
        1,
        &[e1.id],
        Change::CreateWithText {
            place: Place {
                parent: Some(today),
                after: None,
            },
            text: "First note".into(),
            tag: None,
        },
    );
    let e3 = make_edit(
        3,
        1,
        &[e2.id],
        Change::InsertText {
            node: note_id(2, 1),
            after: Some(e2.id),
            text: " split tail".into(),
        },
    );
    let e4 = make_edit(
        4,
        1,
        &[e3.id],
        Change::EditText {
            token: e3.id,
            text: " edited tail".into(),
        },
    );
    let split_right = note_id(5, 1);
    let e5 = make_edit(
        5,
        1,
        &[e4.id],
        Change::Split {
            at: e3.id,
            right: split_right,
        },
    );
    // Child under split_right that will be reparented on Join.
    let e6 = make_edit(
        6,
        1,
        &[e5.id],
        Change::CreateWithText {
            place: Place {
                parent: Some(split_right),
                after: None,
            },
            text: "Child before join".into(),
            tag: None,
        },
    );
    // Join split_right back into note(2, 1) -> creates alias split_right -> note(2, 1).
    let e7 = make_edit(
        7,
        1,
        &[e6.id],
        Change::Join {
            left: note_id(2, 1),
            right: split_right,
        },
    );
    // Custom tag + DefineField (Number + Choice) + SetTag + concurrent conflicting/unparseable SetField.
    let tag_node = note_id(8, 1);
    let e8 = make_edit(
        8,
        1,
        &[e7.id],
        Change::CreateWithText {
            place: Place::default(),
            text: "TagNote".into(),
            tag: None,
        },
    );
    let year_field = FieldId::Custom(op(9, 1));
    let e9 = make_edit(
        9,
        1,
        &[e8.id],
        Change::DefineField {
            tag: tag_node,
            field: year_field,
            spec: FieldSpec {
                name: "Year".into(),
                kind: FieldKind::Number,
                required: true,
            },
        },
    );
    let status_field = FieldId::Custom(op(10, 1));
    let e10 = make_edit(
        10,
        1,
        &[e9.id],
        Change::DefineField {
            tag: tag_node,
            field: status_field,
            spec: FieldSpec {
                name: "Status".into(),
                kind: FieldKind::Choice(vec!["Draft".into(), "Done".into(), "Draft".into()]),
                required: false,
            },
        },
    );
    let e11 = make_edit(
        11,
        1,
        &[e10.id],
        Change::SetTag {
            node: note_id(2, 1),
            tag: tag_node,
            present: true,
        },
    );
    let e12 = make_edit(
        12,
        1,
        &[e11.id],
        Change::SetField {
            node: note_id(2, 1),
            field: year_field,
            value: Some("2026".into()),
        },
    );
    // Concurrent remote edit on same field with unparseable value -> ValueConflict + Unparseable.
    let e12_remote = make_edit(
        12,
        2,
        &[e11.id],
        Change::SetField {
            node: note_id(2, 1),
            field: year_field,
            value: Some("not-a-year".into()),
        },
    );
    let e13 = make_edit(
        13,
        1,
        &[e12.id],
        Change::SetField {
            node: note_id(2, 1),
            field: status_field,
            value: Some("Draft".into()),
        },
    );
    // Links (including to joined node) and saved query.
    let e14 = make_edit(
        14,
        1,
        &[e13.id],
        Change::SetLink {
            node: tag_node,
            target: split_right,
            present: true,
        },
    );
    let e15 = make_edit(
        15,
        1,
        &[e14.id],
        Change::SetSearch {
            node: tag_node,
            query: Some(SavedQuery::Tagged(tag_node)),
        },
    );
    // CreateWork + PutEdition.
    let mut edition1 = Edition::new(
        serde_json::from_value(serde_json::json!({"title": "Estuary", "type": "book"})).unwrap(),
        42,
    );
    edition1.files.push(Media {
        sha256: "ab".repeat(32),
        size: 512,
        kind: MediaKind::Pdf,
        name: "estuary.pdf".into(),
    });
    let e16 = make_edit(
        16,
        1,
        &[e15.id],
        Change::CreateWork {
            place: Place::default(),
            edition: edition1.clone(),
        },
    );
    let mut edition2 = edition1;
    edition2.label = "2nd".into();
    let e17 = make_edit(
        17,
        1,
        &[e16.id],
        Change::PutEdition {
            key: EditionKey {
                work: note_id(16, 1),
                edition: e16.id,
            },
            edition: edition2,
        },
    );
    // NoteCards + ReviewCard (and an Undo of ReviewCard to verify grades stay append-only).
    let card_text = "What is the tide? :: Rising";
    let cards = cards_for_text(card_text, &[], op(18, 1));
    let first_card_key = CardKey {
        node: note_id(18, 1),
        id: cards[0].id,
    };
    let e18 = make_edit(
        18,
        1,
        &[e17.id],
        Change::NoteCards {
            node: note_id(18, 1),
            content: Box::new(Change::CreateWithText {
                place: Place {
                    parent: Some(note_id(16, 1)),
                    after: None,
                },
                text: card_text.into(),
                tag: None,
            }),
            cards,
            added_links: [note_id(16, 1)].into(),
        },
    );
    let review = Review::capture(
        first_card_key,
        3,
        DateTime::parse_from_rfc3339("2026-12-15T12:00:00Z").unwrap(),
        None,
    )
    .unwrap();
    let e19 = make_edit(19, 1, &[e18.id], Change::ReviewCard { review });
    // Undo of a create, then Undo of that Undo (restores the create!).
    let e20 = make_edit(
        20,
        1,
        &[e19.id],
        Change::CreateWithText {
            place: Place::default(),
            text: "Undone then redone".into(),
            tag: Some(NodeId::Builtin(Builtin::Concept)),
        },
    );
    let e21 = make_edit(21, 1, &[e20.id], Change::Undo { target: e20.id });
    let e22 = make_edit(22, 1, &[e21.id], Change::Undo { target: e21.id });
    // Delete + Restore pair, and an active Delete with a concurrent blocked Split.
    let e23 = make_edit(
        23,
        1,
        &[e22.id],
        Change::CreateWithText {
            place: Place::default(),
            text: "Deleted then restored".into(),
            tag: None,
        },
    );
    let e24 = make_edit(
        24,
        1,
        &[e23.id],
        Change::Delete {
            members: [note_id(23, 1)].into(),
        },
    );
    let e25 = make_edit(25, 1, &[e24.id], Change::Restore { deletion: e24.id });
    let e26 = make_edit(
        26,
        1,
        &[e25.id],
        Change::CreateWithText {
            place: Place::default(),
            text: "Deleted target".into(),
            tag: None,
        },
    );
    let e27 = make_edit(
        27,
        1,
        &[e26.id],
        Change::InsertText {
            node: note_id(26, 1),
            after: Some(e26.id),
            text: " extra".into(),
        },
    );
    // Device 1 deletes note(26, 1) without observing device 2's concurrent Split.
    let e28 = make_edit(
        28,
        1,
        &[e27.id],
        Change::Delete {
            members: [note_id(26, 1)].into(),
        },
    );
    let e28_concurrent_split = make_edit(
        28,
        2,
        &[e27.id],
        Change::Split {
            at: e27.id,
            right: note_id(28, 2),
        },
    );
    // Move a note to exercise Change::Move.
    let e29 = make_edit(
        29,
        1,
        &[e28.id],
        Change::Move {
            node: note_id(23, 1),
            place: Place {
                parent: Some(today),
                after: Some(note_id(2, 1)),
            },
        },
    );
    // Pending edit whose dependency is missing.
    let e30_pending = make_edit(
        30,
        3,
        &[op(1, 99)],
        Change::CreateWithText {
            place: Place::default(),
            text: "Pending note".into(),
            tag: None,
        },
    );

    for e in [
        e1,
        e2,
        e3,
        e4,
        e5,
        e6,
        e7,
        e8,
        e9,
        e10,
        e11,
        e12,
        e12_remote,
        e13,
        e14,
        e15,
        e16,
        e17,
        e18,
        e19,
        e20,
        e21,
        e22,
        e23,
        e24,
        e25,
        e26,
        e27,
        e28,
        e28_concurrent_split,
        e29,
        e30_pending,
    ] {
        push(e);
    }

    History::new(legacy, BTreeMap::<GraphOpId, _>::new()).unwrap()
}

#[test]
fn snapshot_and_lift_steppers_match_monolithic_across_chunk_sizes() {
    let history = rich_legacy_history();
    let expected_snapshot = v1_snapshot_reference(&history).unwrap();
    let expected_lift = lift_legacy_reference(&expected_snapshot);

    // Sanity check that the fixture exercises rich snapshot & lift features.
    assert!(!expected_snapshot.pending().is_empty());
    assert!(!expected_lift.aliases.is_empty());
    assert!(!expected_lift.diagnostics.is_empty());
    assert!(!expected_lift.queries.is_empty());
    assert!(expected_snapshot.library_editions().next().is_some());
    assert!(expected_snapshot.review_events().next().is_some());

    let cancel = CancelHandle::default();
    for budget in CHUNK_SIZES {
        let mut snap_stepper = SnapshotStepper::new();
        let mut snap_steps = 0usize;
        let actual_snapshot = run_to_completion(budget, &cancel, |b, c| {
            snap_steps += 1;
            let status = snap_stepper.step(&history, b, c)?;
            match &status {
                StepStatus::More { units } | StepStatus::Done { units, .. } => {
                    assert!(
                        *units <= b,
                        "SnapshotStepper exceeded budget {b}: did {units} units"
                    );
                }
            }
            Ok::<_, ModelError>(status)
        })
        .unwrap();
        assert_eq!(
            actual_snapshot, expected_snapshot,
            "SnapshotStepper diverged from reference at budget {budget}"
        );
        if budget == 1 {
            assert!(
                snap_steps >= history.legacy.len(),
                "SnapshotStepper at budget 1 should take >= {} steps, got {snap_steps}",
                history.legacy.len()
            );
        }

        let mut lift_stepper = LegacyLiftStepper::new();
        let mut lift_steps = 0usize;
        let actual_lift = run_to_completion(budget, &cancel, |b, c| {
            lift_steps += 1;
            let status = lift_stepper.step(&actual_snapshot, b, c)?;
            match &status {
                StepStatus::More { units } | StepStatus::Done { units, .. } => {
                    assert!(
                        *units <= b,
                        "LegacyLiftStepper exceeded budget {b}: did {units} units"
                    );
                }
            }
            Ok::<_, std::convert::Infallible>(status)
        })
        .unwrap();
        assert_eq!(
            actual_lift, expected_lift,
            "LegacyLiftStepper diverged from reference at budget {budget}"
        );
        if budget == 1 {
            assert!(
                lift_steps >= expected_snapshot.nodes.len(),
                "LegacyLiftStepper at budget 1 should take >= {} steps, got {lift_steps}",
                expected_snapshot.nodes.len()
            );
        }
    }

    // Empty history / snapshot edge case across chunk sizes.
    let empty_history = History::new(BTreeMap::new(), BTreeMap::new()).unwrap();
    let empty_snapshot_ref = v1_snapshot_reference(&empty_history).unwrap();
    let empty_lift_ref = lift_legacy_reference(&empty_snapshot_ref);
    for budget in CHUNK_SIZES {
        let mut snap_stepper = SnapshotStepper::new();
        let snap = run_to_completion(budget, &cancel, |b, c| {
            snap_stepper.step(&empty_history, b, c)
        })
        .unwrap();
        assert_eq!(snap, empty_snapshot_ref);
        let mut lift_stepper = LegacyLiftStepper::new();
        let lift =
            run_to_completion(budget, &cancel, |b, c| lift_stepper.step(&snap, b, c)).unwrap();
        assert_eq!(lift, empty_lift_ref);
    }

    // Invalid legacy edit error propagation across chunk sizes.
    let bad_edit = make_edit(
        1,
        1,
        &[op(1, 1)], // clock >= self.id.clock -> InvalidDependency
        Change::Create {
            node: note_id(1, 1),
            place: Place::default(),
        },
    );
    let mut bad_legacy = BTreeMap::new();
    bad_legacy.insert(bad_edit.id, bad_edit);
    let bad_history = History::new(bad_legacy, BTreeMap::new()).unwrap();
    assert_eq!(
        v1_snapshot_reference(&bad_history),
        Err(ModelError::InvalidDependency)
    );
    for budget in CHUNK_SIZES {
        let mut snap_stepper = SnapshotStepper::new();
        let err = run_to_completion(budget, &cancel, |b, c| {
            snap_stepper.step(&bad_history, b, c)
        })
        .unwrap_err();
        assert_eq!(err, ModelError::InvalidDependency);
    }

    // Cancel and resume at every single step boundary of SnapshotStepper
    // (covers Validate, UndoRestore, and Apply sub-stages).
    let mut snap_probe = SnapshotStepper::new();
    let mut snap_total_steps = 0usize;
    let _ = run_to_completion(1, &cancel, |b, c| {
        snap_total_steps += 1;
        snap_probe.step(&history, b, c)
    })
    .unwrap();
    for cancel_after in 0..snap_total_steps {
        let mut stepper = SnapshotStepper::new();
        for _ in 0..cancel_after {
            let status = stepper.step(&history, 1, &cancel).unwrap();
            assert!(matches!(status, StepStatus::More { units } if units <= 1));
        }
        let cancelled = CancelHandle::default();
        cancelled.cancel();
        let stopped = stepper.step(&history, 32, &cancelled).unwrap();
        assert!(
            matches!(stopped, StepStatus::More { units } if units <= 1),
            "SnapshotStepper did not stop within 1 unit on cancel at step {cancel_after}: {stopped:?}"
        );
        let resumed = run_to_completion(3, &cancel, |b, c| stepper.step(&history, b, c)).unwrap();
        assert_eq!(
            resumed, expected_snapshot,
            "resumed SnapshotStepper diverged after cancel at step {cancel_after}"
        );
    }

    // Cancel and resume at every single step boundary of LegacyLiftStepper
    // (covers Aliases, Order, NodesPass1, Tags, and NodesPass2 sub-stages).
    let mut lift_probe = LegacyLiftStepper::new();
    let mut lift_total_steps = 0usize;
    let _ = run_to_completion(1, &cancel, |b, c| {
        lift_total_steps += 1;
        lift_probe.step(&expected_snapshot, b, c)
    })
    .unwrap();
    for cancel_after in 0..lift_total_steps {
        let mut stepper = LegacyLiftStepper::new();
        for _ in 0..cancel_after {
            let status = stepper.step(&expected_snapshot, 1, &cancel).unwrap();
            assert!(matches!(status, StepStatus::More { units } if units <= 1));
        }
        let cancelled = CancelHandle::default();
        cancelled.cancel();
        let stopped = stepper.step(&expected_snapshot, 32, &cancelled).unwrap();
        assert!(
            matches!(stopped, StepStatus::More { units } if units <= 1),
            "LegacyLiftStepper did not stop within 1 unit on cancel at step {cancel_after}: {stopped:?}"
        );
        let resumed =
            run_to_completion(3, &cancel, |b, c| stepper.step(&expected_snapshot, b, c)).unwrap();
        assert_eq!(
            resumed, expected_lift,
            "resumed LegacyLiftStepper diverged after cancel at step {cancel_after}"
        );
    }
}

#[test]
fn model_snapshot_stepper_matches_reference_across_chunk_sizes() {
    let history = rich_legacy_history();
    let mut model = Model::default();
    for edit in history.legacy.values() {
        model.insert(edit.clone()).unwrap();
    }
    let expected = model_snapshot_reference(&model);
    let cancel = CancelHandle::default();

    for budget in CHUNK_SIZES {
        let mut stepper = SnapshotStepper::new_for_model();
        let mut steps = 0usize;
        let actual = run_to_completion(budget, &cancel, |b, c| {
            steps += 1;
            let status = stepper.step_model(&model, b, c)?;
            match &status {
                StepStatus::More { units } | StepStatus::Done { units, .. } => {
                    assert!(*units <= b);
                }
            }
            Ok::<_, std::convert::Infallible>(status)
        })
        .unwrap();
        assert_eq!(actual, expected);
        if budget == 1 {
            assert!(steps >= history.legacy.len());
        }
    }

    // Cancel mid-Model::snapshot and resume.
    let mut stepper = SnapshotStepper::new_for_model();
    for _ in 0..5 {
        let status = stepper.step_model(&model, 1, &cancel).unwrap();
        assert!(matches!(status, StepStatus::More { units } if units <= 1));
    }
    let cancelled = CancelHandle::default();
    cancelled.cancel();
    let stopped = stepper.step_model(&model, 32, &cancelled).unwrap();
    assert!(matches!(stopped, StepStatus::More { units } if units <= 1));
    let resumed = run_to_completion(7, &cancel, |b, c| stepper.step_model(&model, b, c)).unwrap();
    assert_eq!(resumed, expected);
}

#[test]
fn snapshot_stepper_searches_deletions_oldest_first_for_blocked_splits() {
    const BLOCKED_SPLITS: usize = 50;
    const NEWER_DELETIONS: usize = 200;

    let mut legacy = BTreeMap::new();
    let victim_op = op(1, 1);
    let victim = note_id(1, 1);
    legacy.insert(
        victim_op,
        make_edit(
            1,
            1,
            &[],
            Change::CreateWithText {
                place: Place::default(),
                text: "victim note".into(),
                tag: None,
            },
        ),
    );

    // Early active deletion blocking concurrent splits on `victim`.
    let del_victim = make_edit(
        2,
        1,
        &[victim_op],
        Change::Delete {
            members: BTreeSet::from([victim]),
        },
    );
    legacy.insert(del_victim.id, del_victim);

    // Many concurrent splits that do not observe the early deletion.
    for i in 0..BLOCKED_SPLITS {
        let clock = 3 + i as u64;
        let split_op = op(clock, 2);
        legacy.insert(
            split_op,
            make_edit(
                clock,
                2,
                &[victim_op],
                Change::Split {
                    at: victim_op,
                    right: NodeId::Note(split_op),
                },
            ),
        );
    }

    // Many unrelated newer deletions.
    for k in 0..NEWER_DELETIONS {
        let create_clock = 100 + (k as u64) * 2;
        let del_clock = create_clock + 1;
        let other_op = op(create_clock, 3);
        let other_node = NodeId::Note(other_op);
        legacy.insert(
            other_op,
            make_edit(
                create_clock,
                3,
                &[],
                Change::CreateWithText {
                    place: Place::default(),
                    text: format!("other {k}"),
                    tag: None,
                },
            ),
        );
        let del_other = make_edit(
            del_clock,
            3,
            &[other_op],
            Change::Delete {
                members: BTreeSet::from([other_node]),
            },
        );
        legacy.insert(del_other.id, del_other);
    }

    let history = History::new(legacy, BTreeMap::new()).unwrap();
    let mut model = Model::default();
    for edit in history.legacy.values() {
        model.insert(edit.clone()).unwrap();
    }

    let expected_hist = v1_snapshot_reference(&history).unwrap();
    let expected_model = model_snapshot_reference(&model);
    assert_eq!(expected_hist, expected_model);

    let cancel = CancelHandle::default();

    // History-backed SnapshotStepper path.
    let mut hist_stepper = SnapshotStepper::new();
    let actual_hist =
        run_to_completion(7, &cancel, |b, c| hist_stepper.step(&history, b, c)).unwrap();
    assert_eq!(actual_hist, expected_hist);
    assert_eq!(
        hist_stepper.deletion_checks(),
        BLOCKED_SPLITS,
        "history snapshot path should short-circuit on the oldest blocking deletion (linear checks)"
    );

    // Model-backed SnapshotStepper path.
    let mut model_stepper = SnapshotStepper::new_for_model();
    let actual_model =
        run_to_completion(7, &cancel, |b, c| model_stepper.step_model(&model, b, c)).unwrap();
    assert_eq!(actual_model, expected_model);
    assert_eq!(
        model_stepper.deletion_checks(),
        BLOCKED_SPLITS,
        "model snapshot path should short-circuit on the oldest blocking deletion (linear checks)"
    );
}
