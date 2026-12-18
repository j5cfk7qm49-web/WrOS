//! Shared contracts for the Brain outliner. Each library stays on v1 reads and
//! moves until its first graph command is published (`graph_active()` returns
//! `true`), after which the Outline reads placements from graph replay.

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
// The rebuild steppers (round 124 plan) start using this; until every round
// has landed, parts of it are unused outside its own tests.
pub(crate) mod step;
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

    /// The identity a v1-only library takes when it publishes its first graph
    /// command: derived from its oldest v1 edit, which every device sharing
    /// the library holds, so devices that publish before they see each
    /// other's commands still name the same library.
    pub fn from_oldest_edit(oldest: OpId) -> Self {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        hash.update(b"wros-brain-library-v1");
        hash.update(oldest.clock.to_be_bytes());
        hash.update(oldest.device.to_be_bytes());
        let digest = hash.finalize();
        let mut bytes = [0; 8];
        bytes.copy_from_slice(&digest[..8]);
        Self(u64::from_be_bytes(bytes))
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
