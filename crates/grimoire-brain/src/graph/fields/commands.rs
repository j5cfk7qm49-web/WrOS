//! Versioned graph commands and causal multi-value registers for fields.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::graph::fields::{Choice, ChoiceId, EntryId, FieldBinding, FieldDefinition, StoredValue};
use crate::graph::publication::{Domain, GraphError, Subchange};
use crate::graph::taxonomy::TypeId;
use crate::graph::{OperationId, Version};
use crate::model::{FieldId, NodeId};

pub const FIELDS_PAYLOAD_VERSION: u32 = 1;

/// Causal observed-remove multi-value register.
///
/// Replaying operations in any order (or replaying duplicates) converges to the
/// exact same set of causally maximal versions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MultiValueRegister<T> {
    versions: BTreeMap<OperationId, T>,
    superseded: BTreeSet<OperationId>,
}

impl<T> Default for MultiValueRegister<T> {
    fn default() -> Self {
        Self {
            versions: BTreeMap::new(),
            superseded: BTreeSet::new(),
        }
    }
}

impl<T> MultiValueRegister<T> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply a versioned write that observed the given causal origins.
    pub fn apply(&mut self, origin: OperationId, value: T, observed: &BTreeSet<OperationId>) {
        for &dep in observed {
            self.superseded.insert(dep);
            self.versions.remove(&dep);
        }
        if !self.superseded.contains(&origin) {
            self.versions.insert(origin, value);
        }
    }

    /// Seed the register with already-projected frontier versions (for example
    /// from a legacy lift) without superseding unseen graph operations.
    pub fn seed(&mut self, versions: impl IntoIterator<Item = Version<T>>) {
        for version in versions {
            if !self.superseded.contains(&version.origin) {
                self.versions.insert(version.origin, version.value);
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.versions.is_empty()
    }

    pub fn len(&self) -> usize {
        self.versions.len()
    }

    pub fn origins(&self) -> BTreeSet<OperationId> {
        self.versions.keys().copied().collect()
    }

    pub fn versions_iter(&self) -> impl Iterator<Item = (OperationId, &T)> {
        self.versions.iter().map(|(&origin, value)| (origin, value))
    }

    pub fn to_versions(&self) -> Vec<Version<T>>
    where
        T: Clone,
    {
        self.versions
            .iter()
            .map(|(&origin, value)| Version {
                origin,
                value: value.clone(),
            })
            .collect()
    }

    /// Deterministic provisional winner (highest `OperationId`), if any.
    pub fn provisional(&self) -> Option<(OperationId, &T)> {
        self.versions
            .iter()
            .next_back()
            .map(|(&origin, value)| (origin, value))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldCommand {
    DefineField {
        definition: FieldDefinition,
        #[serde(default)]
        observed: BTreeSet<OperationId>,
    },
    RetireField {
        field: FieldId,
        #[serde(default)]
        observed: BTreeSet<OperationId>,
    },
    AddChoice {
        field: FieldId,
        choice: Choice,
        #[serde(default)]
        observed: BTreeSet<OperationId>,
    },
    RetireChoice {
        field: FieldId,
        choice: ChoiceId,
        #[serde(default)]
        observed: BTreeSet<OperationId>,
    },
    BindField {
        binding: FieldBinding,
        #[serde(default)]
        observed: BTreeSet<OperationId>,
    },
    UnbindField {
        owner: TypeId,
        field: FieldId,
        #[serde(default)]
        observed: BTreeSet<OperationId>,
    },
    SetEntry {
        id: EntryId,
        item: NodeId,
        field: FieldId,
        value: Option<StoredValue>,
        #[serde(default)]
        observed: BTreeSet<OperationId>,
    },
}

impl FieldCommand {
    pub fn encode(&self) -> Result<Subchange, GraphError> {
        Subchange::encode(Domain::Fields, FIELDS_PAYLOAD_VERSION, self)
    }

    pub fn decode(subchange: &Subchange) -> Result<Self, GraphError> {
        subchange.decode(Domain::Fields, FIELDS_PAYLOAD_VERSION)
    }
}
