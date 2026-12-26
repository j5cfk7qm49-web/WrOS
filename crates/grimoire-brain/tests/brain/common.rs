#![cfg(test)]
//! What many of Brain's tests need: IDs, dates and small edits. `clock` comes before `device`,
//! as in `OpId`, except in the `_by` helpers.

use std::collections::BTreeSet;

use chrono::{DateTime, FixedOffset, NaiveDate};
use grimoire_brain::graph::fields::FiniteNumber;
use grimoire_brain::graph::projection::{IndexStatus, ReadStamp, Revision};
use grimoire_brain::graph::publication::History;
use grimoire_brain::graph::{Creation, GraphOpId, LibraryId, OperationId};
use grimoire_brain::loro_store::PagedLoroStore;
use grimoire_brain::model::{Change, Edit, NodeId, OpId, Place};
use grimoire_brain::storage::Journal;

pub type Store = Journal<PagedLoroStore>;

pub fn op(clock: u64, device: u64) -> OpId {
    OpId { clock, device }
}

pub fn op_by(device: u64, clock: u64) -> OpId {
    op(clock, device)
}

pub fn note(clock: u64, device: u64) -> NodeId {
    NodeId::Note(op(clock, device))
}

pub fn note_by(device: u64, clock: u64) -> NodeId {
    note(clock, device)
}

/// A note that device 1 made.
pub fn node(clock: u64) -> NodeId {
    note(clock, 1)
}

pub fn graph_op(clock: u64, device: u64) -> GraphOpId {
    GraphOpId { clock, device }
}

pub fn operation(clock: u64, device: u64) -> OperationId {
    OperationId::Graph(graph_op(clock, device))
}

pub fn creation(clock: u64, device: u64, slot: u32) -> Creation {
    Creation {
        operation: graph_op(clock, device),
        slot,
    }
}

/// The edit that adds a note with `text` at the end of the root.
pub fn note_edit(history: &History, device: u64, text: &str) -> Edit {
    let (id, dependencies) = history.next_legacy(device).unwrap();
    Edit {
        id,
        dependencies,
        change: Change::CreateWithText {
            place: Place::default(),
            text: text.to_owned(),
            tag: None,
        },
    }
}

/// A current index of library 7 after the graph command `clock` of device 1.
pub fn stamp(clock: u64) -> ReadStamp {
    ReadStamp {
        revision: Revision {
            library: LibraryId(7),
            frontier: BTreeSet::from([operation(clock, 1)]),
            schema: 1,
        },
        status: IndexStatus::Current,
    }
}

pub fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

/// The day the Outline tests take as today.
#[cfg(feature = "runtime")]
pub fn today() -> NaiveDate {
    date(2026, 12, 11)
}

pub fn ts(value: &str) -> DateTime<FixedOffset> {
    DateTime::parse_from_rfc3339(value).unwrap()
}

pub fn num(value: f64) -> FiniteNumber {
    FiniteNumber::try_from(value).unwrap()
}
