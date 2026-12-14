//! Loro storage for the session 1 graph command envelope.

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};

use crate::graph::edges::EdgeState;
use crate::graph::publication::{Command, Domain, ENVELOPE_VERSION, GraphError, History};

use super::*;

const COMMANDS: &str = "brain-graph-commands-v1";

impl PagedLoroStore {
    /// Cheap check for readers that keep v1 behaviour until the first
    /// graph command is published.
    #[cfg(feature = "runtime")]
    pub(crate) fn has_graph_commands(&self) -> bool {
        !self.doc.get_map(COMMANDS).is_empty()
    }

    pub fn graph_history(&self) -> Result<History, StoreError> {
        let mut legacy = BTreeMap::new();
        self.visit_edits(|edit| {
            edit.validate()?;
            if legacy.insert(edit.id, edit).is_some() {
                return Err(StoreError::InvalidDocument);
            }
            Ok(())
        })?;
        let LoroValue::Map(records) = self.doc.get_map(COMMANDS).get_value() else {
            return Err(StoreError::InvalidDocument);
        };
        let mut commands = BTreeMap::new();
        for (key, value) in records.iter() {
            let LoroValue::String(record) = value else {
                return Err(StoreError::InvalidDocument);
            };
            if *key != record_key(record) {
                return Err(StoreError::InvalidDocument);
            }
            // Read the version before the rest of the envelope. Future
            // records still travel through v1 import and checkpoint.
            #[derive(serde::Deserialize)]
            struct Header {
                version: u32,
            }
            let header: Header = serde_json::from_str(record)?;
            if header.version != ENVELOPE_VERSION {
                return Err(GraphError::UnsupportedEnvelope(header.version).into());
            }
            let command: Command = serde_json::from_str(record)?;
            if let Some(previous) = commands.insert(command.id, command.clone())
                && previous != command
            {
                return Err(GraphError::ReusedId(command.id).into());
            }
        }
        Ok(History::new(legacy, commands)?)
    }

    pub(crate) fn prepare_graph(
        &self,
        command: &Command,
        legacy: &[Edit],
    ) -> Result<Vec<u8>, StoreError> {
        command.validate()?;
        let device = self.doc.peer_id();
        if command.id.device != device {
            return Err(GraphError::WrongDevice(command.id).into());
        }
        if !command
            .legacy
            .iter()
            .map(|member| member.id)
            .eq(legacy.iter().map(|edit| edit.id))
        {
            return Err(GraphError::InvalidCommand(command.id).into());
        }
        let history = self.graph_history()?;
        if history
            .library
            .is_some_and(|library| library != command.library)
        {
            return Err(GraphError::WrongLibrary.into());
        }
        if let Some(previous) = history.commands.get(&command.id) {
            if previous != command
                || legacy
                    .iter()
                    .any(|edit| history.legacy.get(&edit.id) != Some(edit))
            {
                return Err(GraphError::ReusedId(command.id).into());
            }
            if history.graph_pending.contains(&command.id) {
                return Err(GraphError::Pending(command.id).into());
            }
            return Ok(Vec::new());
        }
        for edit in legacy {
            if history.legacy.contains_key(&edit.id) || history.members.contains_key(&edit.id) {
                return Err(GraphError::ReusedMember(edit.id).into());
            }
        }

        // Commands are prepared independently of the live document. Any v1
        // validation or export failure discards the entire staged update.
        let before = self.doc.oplog_vv();
        let mut staged = Self {
            doc: self.doc.fork(),
        };
        staged.doc.set_peer_id(device)?;
        staged.doc.get_tree(OUTLINE).enable_fractional_index(0);
        for edit in legacy {
            staged.record(edit.clone())?;
        }
        let record = serde_json::to_string(command)?;
        staged
            .doc
            .get_map(COMMANDS)
            .insert(&record_key(&record), record)?;
        staged.doc.commit();
        let prepared = staged.graph_history()?;
        if prepared.graph_pending.contains(&command.id) {
            return Err(GraphError::Pending(command.id).into());
        }
        // A command its domain replay rejects would stop every later rebuild,
        // so it never reaches the journal. Edge commands are checked against
        // the staged edge state, such as a retarget of a v1 link.
        if command
            .changes
            .iter()
            .any(|change| change.domain == Domain::Edges)
            && EdgeState::replay_history(&prepared).is_err()
        {
            return Err(GraphError::InvalidCommand(command.id).into());
        }
        Ok(staged.doc.export(ExportMode::updates(&before))?)
    }
}

// Content-address the map entry so independent records with a reused
// application ID survive a Loro merge and can be reported as a conflict.
fn record_key(record: &str) -> String {
    format!("{:x}", Sha256::digest(record.as_bytes()))
}
