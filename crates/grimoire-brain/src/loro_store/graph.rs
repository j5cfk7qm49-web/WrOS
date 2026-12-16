//! Loro storage for the session 1 graph command envelope.

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};

use crate::graph::edges::{EDGE_PAYLOAD_VERSION, EdgeState};
use crate::graph::publication::{Command, Domain, ENVELOPE_VERSION, GraphError, History};

use super::*;

const COMMANDS: &str = "brain-graph-commands-v1";

thread_local! {
    static GRAPH_HISTORY_READS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A revision of a store's graph history, pinned without reading it. The
/// store's document is shared, not copied, until [`GraphHistoryPin::read`]
/// copies just the pinned revision.
#[cfg(feature = "runtime")]
pub(crate) struct GraphHistoryPin {
    doc: LoroDoc,
    frontiers: loro::Frontiers,
}

#[cfg(feature = "runtime")]
impl GraphHistoryPin {
    /// Read and validate the pinned revision's graph history, on whatever
    /// thread calls this. Returns `Ok(None)` once `stopped` says so.
    pub(crate) fn read(&self, stopped: &dyn Fn() -> bool) -> Result<Option<History>, StoreError> {
        if stopped() {
            return Ok(None);
        }
        let doc = self.doc.fork_at(&self.frontiers)?;
        if stopped() {
            return Ok(None);
        }
        PagedLoroStore { doc }.read_graph_history_unless(stopped)
    }
}

impl PagedLoroStore {
    /// How many full `graph_history` reads this thread has run. Tests use it
    /// to verify that placement edits reuse the cached history.
    #[doc(hidden)]
    pub fn graph_history_reads_on_this_thread() -> u64 {
        GRAPH_HISTORY_READS.with(std::cell::Cell::get)
    }

    /// Cheap check for readers that keep v1 behaviour until the first
    /// graph command is published.
    #[cfg(feature = "runtime")]
    pub(crate) fn has_graph_commands(&self) -> bool {
        !self.doc.get_map(COMMANDS).is_empty()
    }

    pub fn graph_history(&self) -> Result<History, StoreError> {
        GRAPH_HISTORY_READS.with(|count| count.set(count.get() + 1));
        self.read_graph_history_raw()
    }

    /// Pin the current revision of the graph history without reading it, so
    /// a background thread can read exactly this revision later while this
    /// store keeps taking edits.
    #[cfg(feature = "runtime")]
    pub(crate) fn pin_graph_history(&self) -> GraphHistoryPin {
        GraphHistoryPin {
            doc: self.doc.clone(),
            frontiers: self.doc.state_frontiers(),
        }
    }

    /// Read and validate the full graph history without incrementing the test
    /// read counter (used by `graph_history` and debug-build cross-checks).
    pub(crate) fn read_graph_history_raw(&self) -> Result<History, StoreError> {
        match self.read_graph_history_unless(&|| false)? {
            Some(history) => Ok(history),
            None => Err(StoreError::InvalidDocument),
        }
    }

    /// As [`Self::read_graph_history_raw`], but stop and return `Ok(None)`
    /// as soon as `stopped` says so, checked every few hundred records.
    fn read_graph_history_unless(
        &self,
        stopped: &dyn Fn() -> bool,
    ) -> Result<Option<History>, StoreError> {
        const CHECK_EVERY: usize = 256;
        let mut seen = 0usize;
        let mut was_stopped = false;
        let mut legacy = BTreeMap::new();
        let visited = self.visit_edits(|edit| {
            seen += 1;
            if seen.is_multiple_of(CHECK_EVERY) && stopped() {
                was_stopped = true;
                // Ends the visit; reported below as a stop, not an error.
                return Err(StoreError::InvalidDocument);
            }
            edit.validate()?;
            if legacy.insert(edit.id, edit).is_some() {
                return Err(StoreError::InvalidDocument);
            }
            Ok(())
        });
        if was_stopped || stopped() {
            return Ok(None);
        }
        visited?;
        let LoroValue::Map(records) = self.doc.get_map(COMMANDS).get_value() else {
            return Err(StoreError::InvalidDocument);
        };
        let mut commands = BTreeMap::new();
        for (index, (key, value)) in records.iter().enumerate() {
            if index % CHECK_EVERY == CHECK_EVERY - 1 && stopped() {
                return Ok(None);
            }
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
        if stopped() {
            return Ok(None);
        }
        Ok(Some(History::new(legacy, commands)?))
    }

    pub(crate) fn prepare_graph(
        &self,
        command: &Command,
        legacy: &[Edit],
    ) -> Result<Vec<u8>, StoreError> {
        let history = self.graph_history()?;
        self.prepare_graph_with(&history, command, legacy)
    }

    pub(crate) fn prepare_graph_with(
        &self,
        history: &History,
        command: &Command,
        legacy: &[Edit],
    ) -> Result<Vec<u8>, StoreError> {
        #[cfg(debug_assertions)]
        {
            let actual = self.read_graph_history_raw()?;
            debug_assert_eq!(
                history, &actual,
                "prepare_graph_with called with stale History"
            );
        }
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

        history.check_command_ready(command, legacy)?;
        // An edge command that edge replay rejects would stop every later
        // rebuild, so it never reaches the journal: a retarget of a v1 link,
        // for one. Only payloads this build writes are checked, and only a
        // failure this command causes counts, so a library that already
        // holds a bad record from elsewhere can still be written.
        let edges = command
            .changes
            .iter()
            .filter(|change| change.domain == Domain::Edges);
        if edges.clone().next().is_some()
            && edges
                .clone()
                .all(|change| change.version == EDGE_PAYLOAD_VERSION)
        {
            let mut prepared = history.clone();
            prepared.advance_graph(command.clone(), legacy.to_vec())?;
            if EdgeState::replay_history(&prepared).is_err()
                && EdgeState::replay_history(history).is_ok()
            {
                return Err(GraphError::InvalidCommand(command.id).into());
            }
        }
        Ok(staged.doc.export(ExportMode::updates(&before))?)
    }
}

// Content-address the map entry so independent records with a reused
// application ID survive a Loro merge and can be reported as a conflict.
fn record_key(record: &str) -> String {
    format!("{:x}", Sha256::digest(record.as_bytes()))
}
