//! Shared contracts for the Brain outliner. The existing Outline stays on v1
//! until the graph replay, index and Go back release checks are complete.

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::model::OpId;

pub mod bundle;
pub mod conformance;
pub mod edges;
pub mod fields;
pub mod items;
pub mod markdown;
pub mod projection;
pub mod publication;
pub mod query;
pub mod study;
pub mod taxonomy;

pub use crate::model::legacy;

/// Assigned once when graph publication begins. Restores copy this identity
/// and use a fresh writer identity for new commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LibraryId(pub u64);

impl LibraryId {
    pub fn generate() -> Self {
        Self(loro::LoroDoc::new().peer_id())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct GraphOpId {
    pub clock: u64,
    pub device: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationId {
    Legacy(OpId),
    Graph(GraphOpId),
}

impl OperationId {
    pub fn clock(self) -> u64 {
        match self {
            Self::Legacy(id) => id.clock,
            Self::Graph(id) => id.clock,
        }
    }

    fn sort_key(self) -> (u64, u64, bool) {
        match self {
            Self::Legacy(id) => (id.clock, id.device, false),
            Self::Graph(id) => (id.clock, id.device, true),
        }
    }
}

impl PartialOrd for OperationId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for OperationId {
    fn cmp(&self, other: &Self) -> Ordering {
        self.sort_key().cmp(&other.sort_key())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Creation {
    pub operation: GraphOpId,
    pub slot: u32,
}

/// A causal alternative. Consumers use the origin to resolve the observed
/// alternatives while preserving concurrent, unseen versions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version<T> {
    pub origin: OperationId,
    pub value: T,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lifecycle {
    Live,
    Removed,
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
#[error("Brain graph behavior is not built yet")]
pub struct NotBuiltYet;
