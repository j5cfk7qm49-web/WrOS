//! Order-preserving binary key encoding, opaque scoped cursor codecs, and
//! delta validation shared by the reference and SQLite projections.

use crate::graph::edges::{EdgeId, EdgeKind};
use crate::graph::fields::EntryId;
use crate::graph::items::{ItemStatus, OrderKey, PlacementId};
use crate::graph::projection::{Cursor, Delta, FactChange, ProjectionError, ReadScope, Revision};
use crate::graph::taxonomy::RelationId;
use crate::graph::{Creation, GraphOpId, Lifecycle};
use crate::model::{Builtin, NodeId, OpId};

#[cfg(feature = "runtime")]
use crate::graph::items::Parent;
#[cfg(feature = "runtime")]
use crate::graph::taxonomy::{Relation, TypeId};
#[cfg(feature = "runtime")]
use crate::library::EditionKey;
#[cfg(feature = "runtime")]
use crate::model::FieldId;
#[cfg(feature = "runtime")]
use crate::review::{CardId, CardKey};

/// Version 2 adds the publication counter (CR250-022).
const CURSOR_VERSION: u8 = 2;
const CURSOR_SCOPE_CHILDREN: u8 = 1;
const CURSOR_SCOPE_CONNECTIONS: u8 = 2;

pub(crate) fn validate_delta_header(
    current: &Revision,
    delta: &Delta,
) -> Result<(), ProjectionError> {
    if delta.from != *current {
        return Err(ProjectionError::StaleRevision);
    }
    if delta.to.library != delta.from.library || delta.to.schema != delta.from.schema {
        return Err(ProjectionError::InvalidDelta);
    }
    Ok(())
}

pub(crate) fn validate_fact_change(change: &FactChange) -> Result<(), ProjectionError> {
    match change {
        FactChange::Item(id, Some(read)) => {
            if read.status == ItemStatus::Missing {
                return Err(ProjectionError::InvalidDelta);
            }
            if let Some(item) = &read.item {
                if item.id != *id {
                    return Err(ProjectionError::InvalidDelta);
                }
                if read.status == ItemStatus::Deleted && item.lifecycle != Lifecycle::Removed {
                    return Err(ProjectionError::InvalidDelta);
                }
            }
        }
        FactChange::Placement(id, Some(placement)) => {
            if placement.id != *id {
                return Err(ProjectionError::InvalidDelta);
            }
        }
        FactChange::Edge(id, Some(record)) => {
            if record.edge.id != *id {
                return Err(ProjectionError::InvalidDelta);
            }
        }
        FactChange::Type(id, Some(def)) => {
            if def.id != *id {
                return Err(ProjectionError::InvalidDelta);
            }
        }
        FactChange::Tag(id, Some(def)) => {
            if def.id != *id {
                return Err(ProjectionError::InvalidDelta);
            }
        }
        FactChange::Assignment(id, Some(assignment)) => {
            if assignment.id != *id {
                return Err(ProjectionError::InvalidDelta);
            }
            if let RelationId::Legacy(rel) = id
                && *rel != assignment.relation
            {
                return Err(ProjectionError::InvalidDelta);
            }
        }
        FactChange::Field(id, Some(def)) => {
            if def.id != *id {
                return Err(ProjectionError::InvalidDelta);
            }
        }
        FactChange::Binding(owner, field, Some(binding)) => {
            if binding.owner != *owner || binding.field != *field {
                return Err(ProjectionError::InvalidDelta);
            }
        }
        FactChange::Entry(id, Some(entry)) => {
            if entry.id != *id {
                return Err(ProjectionError::InvalidDelta);
            }
            if let EntryId::Legacy { item, field } = id
                && (entry.item != *item || entry.field != *field)
            {
                return Err(ProjectionError::InvalidDelta);
            }
        }
        FactChange::FieldValidation(item, field, Some(validation)) => {
            for diagnostic in &validation.diagnostics {
                if diagnostic.item != *item || diagnostic.field != *field {
                    return Err(ProjectionError::InvalidDelta);
                }
            }
        }
        FactChange::Card(key, Some(card)) => {
            if card.id != key.id {
                return Err(ProjectionError::InvalidDelta);
            }
        }
        FactChange::Review(_op_id, review) => {
            if !review.is_valid() {
                return Err(ProjectionError::InvalidDelta);
            }
        }
        FactChange::Item(_, None)
        | FactChange::Placement(_, None)
        | FactChange::Edge(_, None)
        | FactChange::Type(_, None)
        | FactChange::Tag(_, None)
        | FactChange::Assignment(_, None)
        | FactChange::Field(_, None)
        | FactChange::Binding(_, _, None)
        | FactChange::Entry(_, None)
        | FactChange::FieldValidation(_, _, None)
        | FactChange::Edition(_, _)
        | FactChange::Card(_, None)
        | FactChange::SavedQuery(_, _) => {}
    }
    Ok(())
}

pub(crate) fn validate_cursor_scope(
    current: &Revision,
    expected: &ReadScope,
    cursor: &Cursor,
) -> Result<(), ProjectionError> {
    if cursor.revision != *current {
        return Err(ProjectionError::StaleRevision);
    }
    if cursor.scope != *expected {
        return Err(ProjectionError::WrongCursor);
    }
    Ok(())
}

// Children and connections cursors carry the projection's publication
// counter, which changes with every applied delta. Staging batches and
// same-revision changes keep `Revision` as it is, so the revision alone can't
// tell that a cursor's position was taken from facts that have since changed
// (CR250-022).

pub(crate) fn encode_children_cursor(
    publication: u64,
    order: &OrderKey,
    id: PlacementId,
) -> Vec<u8> {
    let order_bytes = encode_order_key(order);
    let id_bytes = encode_placement_id(id);
    encode_pair_cursor(CURSOR_SCOPE_CHILDREN, publication, &order_bytes, &id_bytes)
}

pub(crate) fn decode_children_cursor(
    position: &[u8],
    publication: u64,
) -> Result<(Vec<u8>, Vec<u8>), ProjectionError> {
    decode_pair_cursor(CURSOR_SCOPE_CHILDREN, publication, position)
}

pub(crate) fn encode_connections_cursor(publication: u64, kind: EdgeKind, id: EdgeId) -> Vec<u8> {
    let kind_bytes = encode_edge_kind(kind);
    let id_bytes = encode_edge_id(id);
    encode_pair_cursor(
        CURSOR_SCOPE_CONNECTIONS,
        publication,
        &kind_bytes,
        &id_bytes,
    )
}

pub(crate) fn decode_connections_cursor(
    position: &[u8],
    publication: u64,
) -> Result<(Vec<u8>, Vec<u8>), ProjectionError> {
    decode_pair_cursor(CURSOR_SCOPE_CONNECTIONS, publication, position)
}

fn encode_pair_cursor(scope_tag: u8, publication: u64, first: &[u8], second: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + 8 + 4 + first.len() + 4 + second.len());
    out.push(CURSOR_VERSION);
    out.push(scope_tag);
    out.extend_from_slice(&publication.to_be_bytes());
    out.extend_from_slice(&(first.len() as u32).to_be_bytes());
    out.extend_from_slice(first);
    out.extend_from_slice(&(second.len() as u32).to_be_bytes());
    out.extend_from_slice(second);
    out
}

fn decode_pair_cursor(
    expected_scope: u8,
    publication: u64,
    position: &[u8],
) -> Result<(Vec<u8>, Vec<u8>), ProjectionError> {
    if position.len() < 10 || position[0] != CURSOR_VERSION || position[1] != expected_scope {
        return Err(ProjectionError::WrongCursor);
    }
    let mut stamp = [0u8; 8];
    stamp.copy_from_slice(&position[2..10]);
    let mut rest = &position[10..];
    let first = take_len_prefixed(&mut rest)?;
    let second = take_len_prefixed(&mut rest)?;
    if !rest.is_empty() {
        return Err(ProjectionError::WrongCursor);
    }
    if u64::from_be_bytes(stamp) != publication {
        return Err(ProjectionError::StaleRevision);
    }
    Ok((first.to_vec(), second.to_vec()))
}

fn take_len_prefixed<'a>(input: &mut &'a [u8]) -> Result<&'a [u8], ProjectionError> {
    if input.len() < 4 {
        return Err(ProjectionError::WrongCursor);
    }
    let len = u32::from_be_bytes([input[0], input[1], input[2], input[3]]) as usize;
    *input = &input[4..];
    if input.len() < len {
        return Err(ProjectionError::WrongCursor);
    }
    let (head, tail) = input.split_at(len);
    *input = tail;
    Ok(head)
}

pub(crate) fn push_op_id(out: &mut Vec<u8>, id: OpId) {
    out.extend_from_slice(&id.clock.to_be_bytes());
    out.extend_from_slice(&id.device.to_be_bytes());
}

pub(crate) fn push_graph_op_id(out: &mut Vec<u8>, id: GraphOpId) {
    out.extend_from_slice(&id.clock.to_be_bytes());
    out.extend_from_slice(&id.device.to_be_bytes());
}

pub(crate) fn push_creation(out: &mut Vec<u8>, creation: Creation) {
    push_graph_op_id(out, creation.operation);
    out.extend_from_slice(&creation.slot.to_be_bytes());
}

fn builtin_tag(builtin: Builtin) -> u8 {
    match builtin {
        Builtin::Book => 0,
        Builtin::Article => 1,
        Builtin::Chapter => 2,
        Builtin::Lecture => 3,
        Builtin::Audio => 4,
        Builtin::Web => 5,
        Builtin::Concept => 6,
        Builtin::Person => 7,
    }
}

pub(crate) fn push_node_id(out: &mut Vec<u8>, id: NodeId) {
    use chrono::Datelike;
    match id {
        NodeId::Note(op) => {
            out.push(0);
            push_op_id(out, op);
        }
        NodeId::Today(date) => {
            out.push(1);
            let ordered = (date.num_days_from_ce() as u32) ^ (1u32 << 31);
            out.extend_from_slice(&ordered.to_be_bytes());
        }
        NodeId::Builtin(builtin) => {
            out.push(2);
            out.push(builtin_tag(builtin));
        }
    }
}

pub(crate) fn encode_order_key(order: &OrderKey) -> Vec<u8> {
    let mut out = Vec::with_capacity(order.0.len() * 8);
    for component in &order.0 {
        out.extend_from_slice(&component.to_be_bytes());
    }
    out
}

pub(crate) fn encode_placement_id(id: PlacementId) -> Vec<u8> {
    let mut out = Vec::with_capacity(21);
    match id {
        PlacementId::Legacy(node) => {
            out.push(0);
            push_node_id(&mut out, node);
        }
        PlacementId::Created(creation) => {
            out.push(1);
            push_creation(&mut out, creation);
        }
    }
    out
}

pub(crate) fn encode_edge_kind(kind: EdgeKind) -> Vec<u8> {
    let mut out = Vec::with_capacity(21);
    match kind {
        EdgeKind::Plain => out.push(0),
        EdgeKind::Named(creation) => {
            out.push(1);
            push_creation(&mut out, creation);
        }
    }
    out
}

pub(crate) fn encode_edge_id(id: EdgeId) -> Vec<u8> {
    let mut out = Vec::with_capacity(35);
    match id {
        EdgeId::Legacy { from, to } => {
            out.push(0);
            push_node_id(&mut out, from);
            push_node_id(&mut out, to);
        }
        EdgeId::Created(creation) => {
            out.push(1);
            push_creation(&mut out, creation);
        }
    }
    out
}

#[cfg(feature = "runtime")]
pub(crate) fn encode_node_id(id: NodeId) -> Vec<u8> {
    let mut out = Vec::with_capacity(17);
    push_node_id(&mut out, id);
    out
}

#[cfg(feature = "runtime")]
pub(crate) fn encode_parent(parent: Parent) -> Vec<u8> {
    let mut out = Vec::with_capacity(18);
    match parent {
        Parent::Root => out.push(0),
        Parent::Item(node) => {
            out.push(1);
            push_node_id(&mut out, node);
        }
    }
    out
}

#[cfg(feature = "runtime")]
pub(crate) fn push_type_id(out: &mut Vec<u8>, id: TypeId) {
    match id {
        TypeId::Item(node) => {
            out.push(0);
            push_node_id(out, node);
        }
        TypeId::LegacyCompanion(node) => {
            out.push(1);
            push_node_id(out, node);
        }
    }
}

#[cfg(feature = "runtime")]
pub(crate) fn encode_type_id(id: TypeId) -> Vec<u8> {
    let mut out = Vec::with_capacity(18);
    push_type_id(&mut out, id);
    out
}

#[cfg(feature = "runtime")]
pub(crate) fn push_field_id(out: &mut Vec<u8>, id: FieldId) {
    match id {
        FieldId::Custom(op) => {
            out.push(0);
            push_op_id(out, op);
        }
        FieldId::Builtin { tag, slot } => {
            out.push(1);
            out.push(builtin_tag(tag));
            out.extend_from_slice(&slot.to_be_bytes());
        }
        FieldId::Graph(creation) => {
            out.push(2);
            push_creation(out, creation);
        }
    }
}

#[cfg(feature = "runtime")]
pub(crate) fn encode_field_id(id: FieldId) -> Vec<u8> {
    let mut out = Vec::with_capacity(21);
    push_field_id(&mut out, id);
    out
}

#[cfg(feature = "runtime")]
pub(crate) fn encode_entry_id(id: EntryId) -> Vec<u8> {
    let mut out = Vec::with_capacity(39);
    match id {
        EntryId::Legacy { item, field } => {
            out.push(0);
            push_node_id(&mut out, item);
            push_field_id(&mut out, field);
        }
        EntryId::Created(creation) => {
            out.push(1);
            push_creation(&mut out, creation);
        }
    }
    out
}

#[cfg(feature = "runtime")]
pub(crate) fn push_relation(out: &mut Vec<u8>, relation: Relation) {
    match relation {
        Relation::TypeMembership { item, member_of } => {
            out.push(0);
            push_node_id(out, item);
            push_type_id(out, member_of);
        }
        Relation::TypeExtension { child, parent } => {
            out.push(1);
            push_type_id(out, child);
            push_type_id(out, parent);
        }
        Relation::TagMembership { item, tag } => {
            out.push(2);
            push_node_id(out, item);
            push_node_id(out, tag);
        }
        Relation::TagParentage { child, parent } => {
            out.push(3);
            push_node_id(out, child);
            push_node_id(out, parent);
        }
    }
}

#[cfg(feature = "runtime")]
pub(crate) fn encode_relation_id(id: RelationId) -> Vec<u8> {
    let mut out = Vec::with_capacity(38);
    match id {
        RelationId::Created(creation) => {
            out.push(0);
            push_creation(&mut out, creation);
        }
        RelationId::Legacy(relation) => {
            out.push(1);
            push_relation(&mut out, relation);
        }
    }
    out
}

#[cfg(feature = "runtime")]
pub(crate) fn encode_edition_key(key: EditionKey) -> Vec<u8> {
    let mut out = Vec::with_capacity(33);
    push_node_id(&mut out, key.work);
    push_op_id(&mut out, key.edition);
    out
}

#[cfg(feature = "runtime")]
pub(crate) fn encode_card_id(id: CardId) -> Vec<u8> {
    let mut out = Vec::with_capacity(20);
    push_op_id(&mut out, id.created);
    out.extend_from_slice(&id.slot.to_be_bytes());
    out
}

#[cfg(feature = "runtime")]
pub(crate) fn encode_card_key(key: CardKey) -> Vec<u8> {
    let mut out = Vec::with_capacity(37);
    push_node_id(&mut out, key.node);
    out.extend_from_slice(&encode_card_id(key.id));
    out
}

#[cfg(feature = "runtime")]
pub(crate) fn encode_op_id(id: OpId) -> Vec<u8> {
    let mut out = Vec::with_capacity(16);
    push_op_id(&mut out, id);
    out
}

#[cfg(feature = "runtime")]
pub(crate) fn decode_op_id(bytes: &[u8]) -> Result<OpId, ProjectionError> {
    let clock_bytes: [u8; 8] = bytes
        .get(0..8)
        .and_then(|slice| slice.try_into().ok())
        .ok_or_else(|| ProjectionError::Index("Invalid encoded OpId length".into()))?;
    let device_bytes: [u8; 8] = bytes
        .get(8..16)
        .and_then(|slice| slice.try_into().ok())
        .ok_or_else(|| ProjectionError::Index("Invalid encoded OpId length".into()))?;
    if bytes.len() != 16 {
        return Err(ProjectionError::Index("Invalid encoded OpId length".into()));
    }
    Ok(OpId {
        clock: u64::from_be_bytes(clock_bytes),
        device: u64::from_be_bytes(device_bytes),
    })
}

#[cfg(test)]
mod cursor_tests;
