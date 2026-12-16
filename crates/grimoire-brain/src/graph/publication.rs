//! Session 1 owns the graph envelope and v1 bridge. Change its wire format
//! through the integrator. Each domain owns the codec for its payload.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use thiserror::Error;

use crate::graph::{GraphOpId, LibraryId, OperationId};
use crate::model::{Edit, Model, ModelError, OpId, Snapshot};

pub const ENVELOPE_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Domain {
    Items,
    Edges,
    Taxonomy,
    Fields,
    Query,
    Source,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Subchange {
    pub domain: Domain,
    pub version: u32,
    pub payload: serde_json::Value,
}

impl Subchange {
    pub fn encode(
        domain: Domain,
        version: u32,
        change: &impl Serialize,
    ) -> Result<Self, GraphError> {
        Ok(Self {
            domain,
            version,
            payload: serde_json::to_value(change)?,
        })
    }

    pub fn decode<T: DeserializeOwned>(
        &self,
        domain: Domain,
        version: u32,
    ) -> Result<T, GraphError> {
        if self.domain != domain {
            return Err(GraphError::WrongDomain);
        }
        if self.version != version {
            return Err(GraphError::UnsupportedPayload(self.domain, self.version));
        }
        Ok(serde_json::from_value(self.payload.clone())?)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LegacyRole {
    /// For example, new items and body tokens still carry their meaning in v1.
    Canonical,
    /// This v1 action repeats a graph subchange for Go back.
    Mirror,
    /// This v1 action keeps the old forest readable, such as refiling children.
    CompatibilityOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LegacyMember {
    pub id: OpId,
    pub role: LegacyRole,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub version: u32,
    pub library: LibraryId,
    pub id: GraphOpId,
    pub dependencies: BTreeSet<OperationId>,
    pub changes: Vec<Subchange>,
    /// In publication order. Each member belongs to at most one command.
    pub legacy: Vec<LegacyMember>,
}

#[derive(Debug, Error)]
pub enum GraphError {
    #[error("Unsupported Brain graph envelope version {0}")]
    UnsupportedEnvelope(u32),
    #[error("Unsupported Brain {0:?} payload version {1}")]
    UnsupportedPayload(Domain, u32),
    #[error("Brain graph subchange belongs to another domain")]
    WrongDomain,
    #[error("Invalid Brain graph JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Invalid Brain graph command {0:?}")]
    InvalidCommand(GraphOpId),
    #[error("Local Brain graph command {0:?} belongs to another device")]
    WrongDevice(GraphOpId),
    #[error("Brain graph identity {0:?} has different records")]
    ReusedId(GraphOpId),
    #[error("Brain legacy edit {0:?} is already present or belongs to more than one graph command")]
    ReusedMember(OpId),
    #[error("Brain graph commands belong to different libraries")]
    WrongLibrary,
    #[error("Brain graph command {0:?} is waiting for dependencies or members")]
    Pending(GraphOpId),
    #[error("Brain operation clock exhausted")]
    ClockExhausted,
}

impl Command {
    pub(crate) fn validate(&self) -> Result<(), GraphError> {
        if self.version != ENVELOPE_VERSION {
            return Err(GraphError::UnsupportedEnvelope(self.version));
        }
        let mut previous = 0;
        for member in &self.legacy {
            if member.id.device != self.id.device
                || member.id.clock <= previous
                || member.id.clock >= self.id.clock
                || self.dependencies.contains(&OperationId::Legacy(member.id))
            {
                return Err(GraphError::InvalidCommand(self.id));
            }
            previous = member.id.clock;
        }
        if self.id.clock == 0
            || self.changes.is_empty()
            || self.changes.iter().any(|change| change.version == 0)
            || self
                .dependencies
                .iter()
                .any(|id| id.clock() >= self.id.clock)
        {
            return Err(GraphError::InvalidCommand(self.id));
        }
        Ok(())
    }
}

/// A full-history oracle for sessions 2–9. Keep raw v1 actions available
/// for deterministic replay. Graph dependencies are explicit. A v1 action
/// can never establish that its author observed a graph-only property.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct History {
    pub library: Option<LibraryId>,
    pub legacy: BTreeMap<OpId, Edit>,
    pub commands: BTreeMap<GraphOpId, Command>,
    pub members: BTreeMap<OpId, (GraphOpId, LegacyRole)>,
    pub legacy_pending: BTreeSet<OpId>,
    pub graph_pending: BTreeSet<GraphOpId>,
    legacy_tips: BTreeSet<OpId>,
    tips: BTreeSet<OperationId>,
    clock: u64,
}

impl History {
    pub(crate) fn new(
        legacy: BTreeMap<OpId, Edit>,
        commands: BTreeMap<GraphOpId, Command>,
    ) -> Result<Self, GraphError> {
        let mut library = None;
        let mut members = BTreeMap::new();
        let mut legacy_pending = BTreeSet::new();
        let mut graph_pending = BTreeSet::new();
        let mut legacy_tips = BTreeSet::new();
        let mut clock = 0;
        for (&id, edit) in &legacy {
            clock = clock.max(id.clock);
            if edit
                .dependencies
                .iter()
                .any(|dep| legacy_pending.contains(dep) || !legacy.contains_key(dep))
            {
                legacy_pending.insert(id);
            } else {
                for dep in &edit.dependencies {
                    legacy_tips.remove(dep);
                }
                legacy_tips.insert(id);
            }
        }

        let mut tips: BTreeSet<_> = legacy_tips
            .iter()
            .copied()
            .map(OperationId::Legacy)
            .collect();
        for (&id, command) in &commands {
            command.validate()?;
            if library
                .replace(command.library)
                .is_some_and(|prior| prior != command.library)
            {
                return Err(GraphError::WrongLibrary);
            }
            clock = clock.max(id.clock);
            for member in &command.legacy {
                if members.insert(member.id, (id, member.role)).is_some() {
                    return Err(GraphError::ReusedMember(member.id));
                }
            }
            let legacy_ready = |id| legacy.contains_key(id) && !legacy_pending.contains(id);
            if command
                .legacy
                .iter()
                .any(|member| !legacy_ready(&member.id))
                || command.dependencies.iter().any(|dep| match dep {
                    OperationId::Legacy(id) => !legacy_ready(id),
                    OperationId::Graph(id) => {
                        !commands.contains_key(id) || graph_pending.contains(id)
                    }
                })
            {
                graph_pending.insert(id);
                continue;
            }
            for dependency in &command.dependencies {
                tips.remove(dependency);
            }
            for member in &command.legacy {
                tips.remove(&OperationId::Legacy(member.id));
            }
            tips.insert(OperationId::Graph(id));
        }
        Ok(Self {
            library,
            legacy,
            commands,
            members,
            legacy_pending,
            graph_pending,
            legacy_tips,
            tips,
            clock,
        })
    }

    pub fn tips(&self) -> &BTreeSet<OperationId> {
        &self.tips
    }

    /// The library identity this history has, or the one its next graph
    /// command takes. A library that has published keeps its identity. A
    /// v1-only library takes the one derived from its oldest v1 edit, so
    /// export, restore and the first publication all name the same library.
    pub fn library_or_derived(&self) -> Option<LibraryId> {
        self.library.or_else(|| {
            self.legacy
                .keys()
                .next()
                .map(|&oldest| LibraryId::from_oldest_edit(oldest))
        })
    }

    pub fn next_graph(
        &self,
        device: u64,
    ) -> Result<(GraphOpId, BTreeSet<OperationId>), GraphError> {
        Ok((
            GraphOpId {
                clock: self.next_clock()?,
                device,
            },
            self.tips.clone(),
        ))
    }

    pub fn next_legacy(&self, device: u64) -> Result<(OpId, BTreeSet<OpId>), GraphError> {
        Ok((
            OpId {
                clock: self.next_clock()?,
                device,
            },
            self.legacy_tips.clone(),
        ))
    }

    fn next_clock(&self) -> Result<u64, GraphError> {
        self.clock.checked_add(1).ok_or(GraphError::ClockExhausted)
    }

    /// Check whether `command` (with its `legacy` members) would be ready, not
    /// pending, if appended to this history.
    pub(crate) fn check_command_ready(
        &self,
        command: &Command,
        legacy: &[Edit],
    ) -> Result<(), GraphError> {
        if !self.legacy_pending.is_empty() || !self.graph_pending.is_empty() {
            let mut candidate = self.clone();
            candidate.advance_graph(command.clone(), legacy.to_vec())?;
            if candidate.graph_pending.contains(&command.id) {
                return Err(GraphError::Pending(command.id));
            }
            return Ok(());
        }
        let mut ready_new_legacy = BTreeSet::new();
        for edit in legacy {
            let deps_ready = edit
                .dependencies
                .iter()
                .all(|dep| self.legacy.contains_key(dep) || ready_new_legacy.contains(dep));
            if deps_ready {
                ready_new_legacy.insert(edit.id);
            }
        }
        let legacy_ready =
            |id: &OpId| self.legacy.contains_key(id) || ready_new_legacy.contains(id);
        if command
            .legacy
            .iter()
            .any(|member| !legacy_ready(&member.id))
            || command.dependencies.iter().any(|dep| match dep {
                OperationId::Legacy(id) => !legacy_ready(id),
                OperationId::Graph(id) => !self.commands.contains_key(id),
            })
        {
            return Err(GraphError::Pending(command.id));
        }
        Ok(())
    }

    /// Advance this validated history by one accepted graph command and its
    /// legacy members without re-reading the document.
    pub fn advance_graph(&mut self, command: Command, legacy: Vec<Edit>) -> Result<(), GraphError> {
        command.validate()?;
        if !command
            .legacy
            .iter()
            .map(|member| member.id)
            .eq(legacy.iter().map(|edit| edit.id))
        {
            return Err(GraphError::InvalidCommand(command.id));
        }
        if self.library.is_some_and(|prior| prior != command.library) {
            return Err(GraphError::WrongLibrary);
        }
        if let Some(previous) = self.commands.get(&command.id) {
            if previous != &command
                || legacy
                    .iter()
                    .any(|edit| self.legacy.get(&edit.id) != Some(edit))
            {
                return Err(GraphError::ReusedId(command.id));
            }
            return Ok(());
        }
        for edit in &legacy {
            if self.legacy.contains_key(&edit.id) || self.members.contains_key(&edit.id) {
                return Err(GraphError::ReusedMember(edit.id));
            }
        }

        if !self.legacy_pending.is_empty() || !self.graph_pending.is_empty() {
            let mut next_legacy = self.legacy.clone();
            let mut next_commands = self.commands.clone();
            for edit in legacy {
                next_legacy.insert(edit.id, edit);
            }
            next_commands.insert(command.id, command);
            *self = Self::new(next_legacy, next_commands)?;
            return Ok(());
        }

        self.library = Some(command.library);
        self.clock = self.clock.max(command.id.clock);

        let mut ready_new_legacy = BTreeSet::new();
        for edit in legacy {
            let id = edit.id;
            self.clock = self.clock.max(id.clock);
            let deps_ready = edit
                .dependencies
                .iter()
                .all(|dep| self.legacy.contains_key(dep) && !self.legacy_pending.contains(dep));
            if deps_ready {
                for dep in &edit.dependencies {
                    self.legacy_tips.remove(dep);
                    self.tips.remove(&OperationId::Legacy(*dep));
                }
                self.legacy_tips.insert(id);
                self.tips.insert(OperationId::Legacy(id));
                ready_new_legacy.insert(id);
            } else {
                self.legacy_pending.insert(id);
            }
            self.legacy.insert(id, edit);
        }

        for member in &command.legacy {
            self.members.insert(member.id, (command.id, member.role));
        }
        let legacy_ready =
            |id: &OpId| self.legacy.contains_key(id) && !self.legacy_pending.contains(id);
        let command_ready = command
            .legacy
            .iter()
            .all(|member| ready_new_legacy.contains(&member.id))
            && command.dependencies.iter().all(|dep| match dep {
                OperationId::Legacy(id) => legacy_ready(id),
                OperationId::Graph(id) => {
                    self.commands.contains_key(id) && !self.graph_pending.contains(id)
                }
            });
        if command_ready {
            for dependency in &command.dependencies {
                self.tips.remove(dependency);
            }
            for member in &command.legacy {
                self.tips.remove(&OperationId::Legacy(member.id));
            }
            self.tips.insert(OperationId::Graph(command.id));
        } else {
            self.graph_pending.insert(command.id);
        }
        self.commands.insert(command.id, command);

        #[cfg(debug_assertions)]
        {
            let full = Self::new(self.legacy.clone(), self.commands.clone())?;
            debug_assert_eq!(
                self, &full,
                "History::advance_graph diverged from History::new"
            );
        }
        Ok(())
    }

    /// Advance this validated history by one accepted plain v1 edit without
    /// re-reading the document.
    pub fn advance_legacy(&mut self, edit: Edit) -> Result<(), GraphError> {
        if self.legacy.contains_key(&edit.id) {
            return Err(GraphError::ReusedMember(edit.id));
        }
        if !self.legacy_pending.is_empty()
            || !self.graph_pending.is_empty()
            || self.members.contains_key(&edit.id)
        {
            let mut next_legacy = self.legacy.clone();
            next_legacy.insert(edit.id, edit);
            *self = Self::new(next_legacy, self.commands.clone())?;
            return Ok(());
        }

        let id = edit.id;
        self.clock = self.clock.max(id.clock);
        let deps_ready = edit
            .dependencies
            .iter()
            .all(|dep| self.legacy.contains_key(dep));
        if deps_ready {
            for dep in &edit.dependencies {
                self.legacy_tips.remove(dep);
                self.tips.remove(&OperationId::Legacy(*dep));
            }
            self.legacy_tips.insert(id);
            self.tips.insert(OperationId::Legacy(id));
        } else {
            self.legacy_pending.insert(id);
        }
        self.legacy.insert(id, edit);

        #[cfg(debug_assertions)]
        {
            let full = Self::new(self.legacy.clone(), self.commands.clone())?;
            debug_assert_eq!(
                self, &full,
                "History::advance_legacy diverged from History::new"
            );
        }
        Ok(())
    }

    pub fn v1_snapshot(&self) -> Result<Snapshot, ModelError> {
        let mut model = Model::default();
        for edit in self.legacy.values() {
            model.insert(edit.clone())?;
        }
        Ok(model.snapshot())
    }
}
