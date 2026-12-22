//! Authority boundary for later sync (Drive transport, encryption, and
//! recovery-phrase work belong to separate briefs; no sync is built here).
//!
//! This module marks and implements the four local authority boundaries that
//! future sync layers must talk to instead of touching SQLite caches or
//! readable copies:
//!
//! 1. **Pin and enumerate** a verified committed generation, library/schema
//!    identity, causal frontier with pending status, full checkpoint coverage,
//!    and bounded updates after a supplied frontier.
//! 2. **Validate and import** incoming payloads with explicit classification
//!    (`Applied`, `AlreadyPresent`, `WaitingForDependencies`, `Unsupported`,
//!    `Damaged`, `ReusedIdConflict`), keeping receipt distinct from durable
//!    applied progress.
//! 3. **Resolve media** by enumerating required SHA-256 blobs independently of
//!    graph records and verifying supplied bytes before publication.
//! 4. **Restore in isolation** by validating a bundle, checking conflicts and
//!    unresolved references, keeping `LibraryId`, and allocating a fresh
//!    device/writer identity.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::graph::bundle::BundleError;
use crate::graph::bundle::format::{
    MissingBlob, ReadOnlyStore, hash_file, hex_bytes, is_valid_sha256_hex, load_store_readonly,
    sha256_hex,
};
use crate::graph::bundle::restore::{
    ConflictSummary, RestoreOptions, UnresolvedSummary, validate_bundle_with_checkpoint,
};
use crate::graph::fields::{EntryId, FieldCommand, Value};
use crate::graph::projection::rebuild::supported_payload_version;
use crate::graph::projection::{GRAPH_PROJECTION_SCHEMA, Revision};
use crate::graph::publication::{Command, Domain, ENVELOPE_VERSION, GraphError, History};
use crate::graph::{GraphOpId, LibraryId, OperationId};
use crate::library::{EditionKey, MediaKind};
use crate::loro_store::PagedLoroStore;
use crate::model::{Change, Edit, FieldId, NodeId, OpId};
use crate::replica::{Checkpoint, Engine, Replica, StoreError};

// ============================================================================
// AUTHORITY BOUNDARY (1/4): Pin and enumerate
// Later sync pins a committed generation here and enumerates bounded updates
// after a peer's frontier without touching derived SQLite views.
// ============================================================================

/// Causal frontier and pending state of a pinned library generation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CausalFrontier {
    pub tips: BTreeSet<OperationId>,
    pub legacy_pending: BTreeSet<OpId>,
    pub graph_pending: BTreeSet<GraphOpId>,
    pub has_pending: bool,
    pub legacy_edit_count: usize,
    pub graph_command_count: usize,
}

impl CausalFrontier {
    pub fn from_history(history: &History, replica_has_pending: bool) -> Self {
        let has_pending = replica_has_pending
            || !history.legacy_pending.is_empty()
            || !history.graph_pending.is_empty();
        Self {
            tips: history.tips().clone(),
            legacy_pending: history.legacy_pending.clone(),
            graph_pending: history.graph_pending.clone(),
            has_pending,
            legacy_edit_count: history.legacy.len(),
            graph_command_count: history.commands.len(),
        }
    }
}

/// Durable journal/checkpoint coverage reported by a pinned generation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DurableCoverage {
    pub generation: Option<u64>,
    pub covered_through: u64,
    pub journal_tail: u64,
    pub checkpoint_has_pending: bool,
    pub covers_all_journal_updates: bool,
}

/// A verified, pinned authoritative generation ready for export or sync
/// enumeration. No derived SQLite cache or readable copy participates here.
#[derive(Clone, Debug)]
pub struct PinnedGeneration {
    pub library_id: Option<LibraryId>,
    pub engine: Engine,
    pub envelope_version: u32,
    pub projection_schema: u32,
    pub frontier: CausalFrontier,
    pub coverage: DurableCoverage,
    pub checkpoint: Checkpoint,
    pub checkpoint_sha256: String,
    pub pending_sha256: Option<String>,
}

impl PinnedGeneration {
    /// Returns the projection [`Revision`] stamp for this pinned generation
    /// when a [`LibraryId`] has been assigned.
    pub fn revision(&self) -> Option<Revision> {
        self.library_id.map(|library| Revision {
            library,
            frontier: self.frontier.tips.clone(),
            schema: self.projection_schema,
        })
    }
}

/// Domain tag for checkpoint receipts that carry parked updates.
const CHECKPOINT_RECEIPT_DOMAIN: &[u8] = b"wros-brain-checkpoint-receipt-v1\0";

/// Receipt SHA-256 for a whole checkpoint, as sent with
/// [`ImportCandidate::Checkpoint`].
///
/// A checkpoint with no parked updates keeps its plain snapshot digest, so
/// receipts already issued for such checkpoints stay valid. A checkpoint with
/// parked updates hashes the snapshot and the parked bytes together, each
/// length-framed under a domain tag, so neither part can be dropped, moved
/// into the other or altered without failing the receipt.
pub fn checkpoint_receipt_sha256(checkpoint: &Checkpoint) -> String {
    let Some(pending) = checkpoint.pending.as_deref() else {
        return sha256_hex(&checkpoint.snapshot);
    };
    let mut framed = Vec::with_capacity(
        CHECKPOINT_RECEIPT_DOMAIN.len() + 16 + checkpoint.snapshot.len() + pending.len(),
    );
    framed.extend_from_slice(CHECKPOINT_RECEIPT_DOMAIN);
    framed.extend_from_slice(&(checkpoint.snapshot.len() as u64).to_be_bytes());
    framed.extend_from_slice(&checkpoint.snapshot);
    framed.extend_from_slice(&(pending.len() as u64).to_be_bytes());
    framed.extend_from_slice(pending);
    sha256_hex(&framed)
}

impl PinnedGeneration {
    /// Receipt to send with this pinned checkpoint; see
    /// [`checkpoint_receipt_sha256`].
    pub fn receipt_sha256(&self) -> String {
        checkpoint_receipt_sha256(&self.checkpoint)
    }
}

/// The first graph subchange in `commands` whose domain payload version this
/// build cannot replay, as `(domain, version)`.
pub(crate) fn first_unsupported_payload<'a>(
    commands: impl IntoIterator<Item = &'a Command>,
) -> Option<(Domain, u32)> {
    commands.into_iter().find_map(|command| {
        command
            .changes
            .iter()
            .find(|change| change.version != supported_payload_version(change.domain))
            .map(|change| (change.domain, change.version))
    })
}

/// Pin an in-memory `PagedLoroStore` at its current authoritative state.
pub fn pin_replica(replica: &PagedLoroStore) -> Result<PinnedGeneration, BundleError> {
    let history = replica.graph_history()?;
    let checkpoint = replica.checkpoint()?;
    let replica_has_pending = checkpoint.pending.is_some() || replica.has_pending()?;
    let frontier = CausalFrontier::from_history(&history, replica_has_pending);
    let checkpoint_sha256 = sha256_hex(&checkpoint.snapshot);
    let pending_sha256 = checkpoint.pending.as_deref().map(sha256_hex);

    Ok(PinnedGeneration {
        library_id: history.library,
        engine: PagedLoroStore::ENGINE,
        envelope_version: ENVELOPE_VERSION,
        projection_schema: GRAPH_PROJECTION_SCHEMA,
        frontier,
        coverage: DurableCoverage {
            generation: None,
            covered_through: 0,
            journal_tail: 0,
            checkpoint_has_pending: checkpoint.pending.is_some(),
            covers_all_journal_updates: true,
        },
        checkpoint,
        checkpoint_sha256,
        pending_sha256,
    })
}

/// Pin a committed generation from a Brain store directory on disk without
/// modifying or locking the live library for writing.
pub fn pin_store_dir(store_root: &Path) -> Result<PinnedGeneration, BundleError> {
    let loaded = load_store_readonly(store_root)?;
    pin_loaded_store(&loaded)
}

/// Pin an already loaded store, so callers that also need its history can
/// take both from the same read.
pub(crate) fn pin_loaded_store(loaded: &ReadOnlyStore) -> Result<PinnedGeneration, BundleError> {
    let mut pinned = pin_replica(&loaded.replica)?;
    pinned.coverage = DurableCoverage {
        generation: loaded.generation,
        covered_through: loaded.covered_through,
        journal_tail: loaded.journal_tail,
        checkpoint_has_pending: loaded.checkpoint_has_pending
            || pinned.checkpoint.pending.is_some(),
        covers_all_journal_updates: loaded.covered_through >= loaded.journal_tail
            && !pinned.frontier.has_pending,
    };
    Ok(pinned)
}

/// Bounded set of authoritative operations after a supplied peer frontier.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateSlice {
    pub library_id: Option<LibraryId>,
    pub from_frontier: CausalFrontier,
    /// Resume from this boundary, even when the sender has more to send.
    pub to_frontier: CausalFrontier,
    pub sender_head: CausalFrontier,
    pub edits: Vec<Edit>,
    pub commands: Vec<Command>,
    pub truncated: bool,
    pub has_pending: bool,
    pub serialized_bytes: usize,
    pub sha256: String,
}

/// Enumerate bounded authoritative operations after `since` without exceeding
/// `max_bytes` of serialized JSON payload.
pub fn enumerate_updates_since(
    replica: &PagedLoroStore,
    since: &CausalFrontier,
    max_bytes: usize,
) -> Result<UpdateSlice, BundleError> {
    let history = replica.graph_history()?;
    let replica_has_pending = replica.has_pending()?;
    let sender_head = CausalFrontier::from_history(&history, replica_has_pending);

    let (covered_legacy, covered_graph) = causal_closure(&history, &since.tips);

    let mut edits = Vec::new();
    let mut commands = Vec::new();
    // The receipt covers the JSON pair [edits,commands], including commas.
    let mut used_bytes = b"[[],[]]".len();
    let mut truncated = false;

    for (id, edit) in &history.legacy {
        if covered_legacy.contains(id) {
            continue;
        }
        let size = serde_json::to_vec(edit)?.len() + usize::from(!edits.is_empty());
        if size > max_bytes.saturating_sub(used_bytes) {
            truncated = true;
            break;
        }
        used_bytes += size;
        edits.push(edit.clone());
    }

    if !truncated {
        for (id, command) in &history.commands {
            if covered_graph.contains(id) {
                continue;
            }
            let size = serde_json::to_vec(command)?.len() + usize::from(!commands.is_empty());
            if size > max_bytes.saturating_sub(used_bytes) {
                truncated = true;
                break;
            }
            used_bytes += size;
            commands.push(command.clone());
        }
    }

    let to_frontier = if edits.is_empty() && commands.is_empty() {
        since.clone()
    } else {
        let mut legacy: BTreeMap<_, _> = history
            .legacy
            .into_iter()
            .filter(|(id, _)| covered_legacy.contains(id) || since.legacy_pending.contains(id))
            .collect();
        let mut graph: BTreeMap<_, _> = history
            .commands
            .into_iter()
            .filter(|(id, _)| covered_graph.contains(id) || since.graph_pending.contains(id))
            .collect();
        legacy.extend(edits.iter().map(|e| (e.id, e.clone())));
        graph.extend(commands.iter().map(|c| (c.id, c.clone())));
        CausalFrontier::from_history(&History::new(legacy, graph)?, false)
    };
    // A budget below seven bytes cannot carry even the empty JSON pair.
    // Return a zero-byte no-transfer result instead of a usable receipt.
    let hash_payload = if used_bytes > max_bytes {
        Vec::new()
    } else {
        serde_json::to_vec(&(&edits, &commands))?
    };
    let sha256 = sha256_hex(&hash_payload);

    Ok(UpdateSlice {
        library_id: history.library,
        from_frontier: since.clone(),
        to_frontier,
        edits,
        commands,
        truncated,
        has_pending: sender_head.has_pending,
        sender_head,
        serialized_bytes: hash_payload.len(),
        sha256,
    })
}

fn causal_closure(
    history: &History,
    tips: &BTreeSet<OperationId>,
) -> (BTreeSet<OpId>, BTreeSet<GraphOpId>) {
    let mut covered_legacy = BTreeSet::new();
    let mut covered_graph = BTreeSet::new();
    let mut queue: VecDeque<OperationId> = tips.iter().copied().collect();

    while let Some(op) = queue.pop_front() {
        match op {
            OperationId::Legacy(id) => {
                if !covered_legacy.insert(id) {
                    continue;
                }
                if let Some(edit) = history.legacy.get(&id) {
                    for &dep in &edit.dependencies {
                        queue.push_back(OperationId::Legacy(dep));
                    }
                }
            }
            OperationId::Graph(id) => {
                if !covered_graph.insert(id) {
                    continue;
                }
                if let Some(command) = history.commands.get(&id) {
                    for &dep in &command.dependencies {
                        queue.push_back(dep);
                    }
                    for member in &command.legacy {
                        queue.push_back(OperationId::Legacy(member.id));
                    }
                }
            }
        }
    }
    (covered_legacy, covered_graph)
}

// ============================================================================
// AUTHORITY BOUNDARY (2/4): Validate and import
// Later sync validates received bytes here before applying them to a replica.
// Receipt is tracked separately from durable applied progress.
// ============================================================================

/// Incoming payload submitted to the authority import boundary.
#[derive(Clone, Debug)]
pub enum ImportCandidate {
    /// A full Loro checkpoint with its expected receipt SHA-256, computed by
    /// [`checkpoint_receipt_sha256`] so it covers any parked updates.
    Checkpoint {
        receipt_sha256: String,
        checkpoint: Checkpoint,
    },
    /// A slice of authoritative legacy edits and graph commands with its
    /// expected receipt SHA-256 (matching `UpdateSlice::sha256`).
    Operations {
        receipt_sha256: String,
        edits: Vec<Edit>,
        commands: Vec<Command>,
    },
}

/// Structured outcome required by the sync authority contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportOutcome {
    /// Valid new operations are ready to apply (or applied cleanly).
    Applied,
    /// Repeated identity with identical bytes: idempotent no-op.
    AlreadyPresent,
    /// Valid operations cannot be applied yet because dependencies are absent.
    WaitingForDependencies {
        missing_legacy: BTreeSet<OpId>,
        missing_graph: BTreeSet<GraphOpId>,
    },
    /// Payload uses an unsupported format, envelope, or domain version.
    Unsupported { reason: String },
    /// Receipt hash failed or payload bytes/JSON are corrupt or invalid.
    Damaged { reason: String },
    /// Same operation ID carries different bytes/payload: explicit recovery
    /// is required; never overwrite silently.
    ReusedIdConflict { id: OperationId },
}

/// Full classification of an import candidate, distinguishing receipt
/// verification from applied progress.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportClassification {
    pub receipt_sha256: String,
    pub verified_receipt: bool,
    pub outcome: ImportOutcome,
    pub new_legacy_count: usize,
    pub new_graph_count: usize,
    pub already_present_count: usize,
    pub applied_frontier: Option<CausalFrontier>,
    pub next_revision: Option<Revision>,
}

/// Validate and classify an incoming sync payload against `local` without
/// mutating `local`.
pub fn validate_and_classify_import(
    local: &PagedLoroStore,
    candidate: &ImportCandidate,
) -> ImportClassification {
    let local_history = match local.graph_history() {
        Ok(history) => history,
        Err(error) => {
            return ImportClassification {
                receipt_sha256: candidate_receipt(candidate).to_owned(),
                verified_receipt: false,
                outcome: ImportOutcome::Damaged {
                    reason: format!("Local authority unreadable: {error}"),
                },
                new_legacy_count: 0,
                new_graph_count: 0,
                already_present_count: 0,
                applied_frontier: None,
                next_revision: None,
            };
        }
    };

    match candidate {
        ImportCandidate::Checkpoint {
            receipt_sha256,
            checkpoint,
        } => classify_checkpoint_import(&local_history, receipt_sha256, checkpoint),
        ImportCandidate::Operations {
            receipt_sha256,
            edits,
            commands,
        } => classify_operations_import(&local_history, receipt_sha256, edits, commands),
    }
}

fn candidate_receipt(candidate: &ImportCandidate) -> &str {
    match candidate {
        ImportCandidate::Checkpoint { receipt_sha256, .. }
        | ImportCandidate::Operations { receipt_sha256, .. } => receipt_sha256,
    }
}

fn classify_checkpoint_import(
    local_history: &History,
    receipt_sha256: &str,
    checkpoint: &Checkpoint,
) -> ImportClassification {
    let actual_hash = checkpoint_receipt_sha256(checkpoint);
    if actual_hash != receipt_sha256 {
        return ImportClassification {
            receipt_sha256: receipt_sha256.to_owned(),
            verified_receipt: false,
            outcome: ImportOutcome::Damaged {
                reason: format!(
                    "Checkpoint receipt checksum mismatch: expected {receipt_sha256}, got {actual_hash}"
                ),
            },
            new_legacy_count: 0,
            new_graph_count: 0,
            already_present_count: 0,
            applied_frontier: None,
            next_revision: None,
        };
    }

    let ephemeral = loro::LoroDoc::new().peer_id();
    let remote = match PagedLoroStore::restore(ephemeral, checkpoint) {
        Ok(store) => store,
        Err(error) => {
            return ImportClassification {
                receipt_sha256: receipt_sha256.to_owned(),
                verified_receipt: true,
                outcome: ImportOutcome::Damaged {
                    reason: format!("Failed to restore candidate checkpoint: {error}"),
                },
                new_legacy_count: 0,
                new_graph_count: 0,
                already_present_count: 0,
                applied_frontier: None,
                next_revision: None,
            };
        }
    };

    let remote_history = match remote.graph_history() {
        Ok(history) => history,
        Err(StoreError::Graph(GraphError::UnsupportedEnvelope(version))) => {
            return ImportClassification {
                receipt_sha256: receipt_sha256.to_owned(),
                verified_receipt: true,
                outcome: ImportOutcome::Unsupported {
                    reason: format!("Unsupported Brain graph envelope version {version}"),
                },
                new_legacy_count: 0,
                new_graph_count: 0,
                already_present_count: 0,
                applied_frontier: None,
                next_revision: None,
            };
        }
        Err(StoreError::Graph(GraphError::ReusedId(id))) => {
            return ImportClassification {
                receipt_sha256: receipt_sha256.to_owned(),
                verified_receipt: true,
                outcome: ImportOutcome::ReusedIdConflict {
                    id: OperationId::Graph(id),
                },
                new_legacy_count: 0,
                new_graph_count: 0,
                already_present_count: 0,
                applied_frontier: None,
                next_revision: None,
            };
        }
        Err(error) => {
            return ImportClassification {
                receipt_sha256: receipt_sha256.to_owned(),
                verified_receipt: true,
                outcome: ImportOutcome::Damaged {
                    reason: format!("Candidate checkpoint history invalid: {error}"),
                },
                new_legacy_count: 0,
                new_graph_count: 0,
                already_present_count: 0,
                applied_frontier: None,
                next_revision: None,
            };
        }
    };

    let edits: Vec<Edit> = remote_history.legacy.values().cloned().collect();
    let commands: Vec<Command> = remote_history.commands.values().cloned().collect();
    let mut result =
        classify_operations_inner(local_history, receipt_sha256, true, &edits, &commands);
    if checkpoint.pending.is_some()
        && matches!(
            result.outcome,
            ImportOutcome::AlreadyPresent | ImportOutcome::Applied
        )
    {
        // Loro has parked bytes whose missing dependencies are not graph IDs.
        result.outcome = ImportOutcome::WaitingForDependencies {
            missing_legacy: BTreeSet::new(),
            missing_graph: BTreeSet::new(),
        };
        result.applied_frontier = None;
        result.next_revision = None;
    }
    result
}

fn classify_operations_import(
    local_history: &History,
    receipt_sha256: &str,
    edits: &[Edit],
    commands: &[Command],
) -> ImportClassification {
    let encoded = match serde_json::to_vec(&(edits, commands)) {
        Ok(bytes) => bytes,
        Err(error) => {
            return ImportClassification {
                receipt_sha256: receipt_sha256.to_owned(),
                verified_receipt: false,
                outcome: ImportOutcome::Damaged {
                    reason: format!("Could not serialize candidate operations: {error}"),
                },
                new_legacy_count: 0,
                new_graph_count: 0,
                already_present_count: 0,
                applied_frontier: None,
                next_revision: None,
            };
        }
    };
    let actual_hash = sha256_hex(&encoded);
    if actual_hash != receipt_sha256 {
        return ImportClassification {
            receipt_sha256: receipt_sha256.to_owned(),
            verified_receipt: false,
            outcome: ImportOutcome::Damaged {
                reason: format!(
                    "Operations receipt checksum mismatch: expected {receipt_sha256}, got {actual_hash}"
                ),
            },
            new_legacy_count: 0,
            new_graph_count: 0,
            already_present_count: 0,
            applied_frontier: None,
            next_revision: None,
        };
    }

    classify_operations_inner(local_history, receipt_sha256, true, edits, commands)
}

fn classify_operations_inner(
    local_history: &History,
    receipt_sha256: &str,
    verified_receipt: bool,
    edits: &[Edit],
    commands: &[Command],
) -> ImportClassification {
    let mut already_present_count = 0usize;
    let mut new_edits = BTreeMap::new();
    let mut new_commands = BTreeMap::new();

    for edit in edits {
        if let Err(error) = edit.validate() {
            return ImportClassification {
                receipt_sha256: receipt_sha256.to_owned(),
                verified_receipt,
                outcome: ImportOutcome::Damaged {
                    reason: format!("Invalid legacy edit {:?}: {error:?}", edit.id),
                },
                new_legacy_count: 0,
                new_graph_count: 0,
                already_present_count,
                applied_frontier: None,
                next_revision: None,
            };
        }
        if let Some(existing) = local_history.legacy.get(&edit.id) {
            if existing == edit {
                already_present_count += 1;
            } else {
                return ImportClassification {
                    receipt_sha256: receipt_sha256.to_owned(),
                    verified_receipt,
                    outcome: ImportOutcome::ReusedIdConflict {
                        id: OperationId::Legacy(edit.id),
                    },
                    new_legacy_count: 0,
                    new_graph_count: 0,
                    already_present_count,
                    applied_frontier: None,
                    next_revision: None,
                };
            }
        } else if let Some(prev) = new_edits.insert(edit.id, edit.clone())
            && prev != *edit
        {
            return ImportClassification {
                receipt_sha256: receipt_sha256.to_owned(),
                verified_receipt,
                outcome: ImportOutcome::ReusedIdConflict {
                    id: OperationId::Legacy(edit.id),
                },
                new_legacy_count: 0,
                new_graph_count: 0,
                already_present_count,
                applied_frontier: None,
                next_revision: None,
            };
        }
    }

    for command in commands {
        if command.version != ENVELOPE_VERSION {
            return ImportClassification {
                receipt_sha256: receipt_sha256.to_owned(),
                verified_receipt,
                outcome: ImportOutcome::Unsupported {
                    reason: format!(
                        "Unsupported Brain graph envelope version {}",
                        command.version
                    ),
                },
                new_legacy_count: 0,
                new_graph_count: 0,
                already_present_count,
                applied_frontier: None,
                next_revision: None,
            };
        }
        if let Err(error) = command.validate() {
            return ImportClassification {
                receipt_sha256: receipt_sha256.to_owned(),
                verified_receipt,
                outcome: ImportOutcome::Damaged {
                    reason: format!("Invalid graph command {:?}: {error}", command.id),
                },
                new_legacy_count: 0,
                new_graph_count: 0,
                already_present_count,
                applied_frontier: None,
                next_revision: None,
            };
        }
        if let Some((domain, version)) = first_unsupported_payload([command]) {
            return ImportClassification {
                receipt_sha256: receipt_sha256.to_owned(),
                verified_receipt,
                outcome: ImportOutcome::Unsupported {
                    reason: format!(
                        "Unsupported Brain {domain:?} payload version {version} in command {:?}",
                        command.id
                    ),
                },
                new_legacy_count: 0,
                new_graph_count: 0,
                already_present_count,
                applied_frontier: None,
                next_revision: None,
            };
        }
        if let Some(local_lib) = local_history.library
            && local_lib != command.library
        {
            return ImportClassification {
                receipt_sha256: receipt_sha256.to_owned(),
                verified_receipt,
                outcome: ImportOutcome::Damaged {
                    reason: format!(
                        "Command library {:?} does not match local library {:?}",
                        command.library, local_lib
                    ),
                },
                new_legacy_count: 0,
                new_graph_count: 0,
                already_present_count,
                applied_frontier: None,
                next_revision: None,
            };
        }
        if let Some(existing) = local_history.commands.get(&command.id) {
            if existing == command {
                already_present_count += 1;
            } else {
                return ImportClassification {
                    receipt_sha256: receipt_sha256.to_owned(),
                    verified_receipt,
                    outcome: ImportOutcome::ReusedIdConflict {
                        id: OperationId::Graph(command.id),
                    },
                    new_legacy_count: 0,
                    new_graph_count: 0,
                    already_present_count,
                    applied_frontier: None,
                    next_revision: None,
                };
            }
        } else if let Some(prev) = new_commands.insert(command.id, command.clone())
            && prev != *command
        {
            return ImportClassification {
                receipt_sha256: receipt_sha256.to_owned(),
                verified_receipt,
                outcome: ImportOutcome::ReusedIdConflict {
                    id: OperationId::Graph(command.id),
                },
                new_legacy_count: 0,
                new_graph_count: 0,
                already_present_count,
                applied_frontier: None,
                next_revision: None,
            };
        }
    }

    if new_edits.is_empty() && new_commands.is_empty() {
        let frontier = CausalFrontier::from_history(local_history, false);
        let next_revision = local_history.library.map(|library| Revision {
            library,
            frontier: frontier.tips.clone(),
            schema: GRAPH_PROJECTION_SCHEMA,
        });
        return ImportClassification {
            receipt_sha256: receipt_sha256.to_owned(),
            verified_receipt,
            outcome: ImportOutcome::AlreadyPresent,
            new_legacy_count: 0,
            new_graph_count: 0,
            already_present_count,
            applied_frontier: Some(frontier),
            next_revision,
        };
    }

    let mut missing_legacy = BTreeSet::new();
    let mut missing_graph = BTreeSet::new();

    for edit in new_edits.values() {
        for &dep in &edit.dependencies {
            if !local_history.legacy.contains_key(&dep) && !new_edits.contains_key(&dep) {
                missing_legacy.insert(dep);
            }
        }
    }
    for command in new_commands.values() {
        for member in &command.legacy {
            if !local_history.legacy.contains_key(&member.id) && !new_edits.contains_key(&member.id)
            {
                missing_legacy.insert(member.id);
            }
        }
        for &dep in &command.dependencies {
            match dep {
                OperationId::Legacy(id) => {
                    if !local_history.legacy.contains_key(&id) && !new_edits.contains_key(&id) {
                        missing_legacy.insert(id);
                    }
                }
                OperationId::Graph(id) => {
                    if !local_history.commands.contains_key(&id) && !new_commands.contains_key(&id)
                    {
                        missing_graph.insert(id);
                    }
                }
            }
        }
    }

    if !missing_legacy.is_empty() || !missing_graph.is_empty() {
        return ImportClassification {
            receipt_sha256: receipt_sha256.to_owned(),
            verified_receipt,
            outcome: ImportOutcome::WaitingForDependencies {
                missing_legacy,
                missing_graph,
            },
            new_legacy_count: new_edits.len(),
            new_graph_count: new_commands.len(),
            already_present_count,
            applied_frontier: None,
            next_revision: None,
        };
    }

    let mut merged_legacy = local_history.legacy.clone();
    merged_legacy.extend(new_edits.clone());
    let mut merged_commands = local_history.commands.clone();
    merged_commands.extend(new_commands.clone());

    match History::new(merged_legacy, merged_commands) {
        Ok(merged) => {
            let frontier = CausalFrontier::from_history(&merged, false);
            let next_revision = merged.library.map(|library| Revision {
                library,
                frontier: frontier.tips.clone(),
                schema: GRAPH_PROJECTION_SCHEMA,
            });
            ImportClassification {
                receipt_sha256: receipt_sha256.to_owned(),
                verified_receipt,
                outcome: ImportOutcome::Applied,
                new_legacy_count: new_edits.len(),
                new_graph_count: new_commands.len(),
                already_present_count,
                applied_frontier: Some(frontier),
                next_revision,
            }
        }
        Err(GraphError::UnsupportedEnvelope(version)) => ImportClassification {
            receipt_sha256: receipt_sha256.to_owned(),
            verified_receipt,
            outcome: ImportOutcome::Unsupported {
                reason: format!("Unsupported Brain graph envelope version {version}"),
            },
            new_legacy_count: 0,
            new_graph_count: 0,
            already_present_count,
            applied_frontier: None,
            next_revision: None,
        },
        Err(error) => ImportClassification {
            receipt_sha256: receipt_sha256.to_owned(),
            verified_receipt,
            outcome: ImportOutcome::Damaged {
                reason: format!("Merged history validation failed: {error}"),
            },
            new_legacy_count: 0,
            new_graph_count: 0,
            already_present_count,
            applied_frontier: None,
            next_revision: None,
        },
    }
}

// ============================================================================
// AUTHORITY BOUNDARY (3/4): Resolve media
// Enumerate required SHA-256 blobs independently of graph records and verify
// supplied bytes before publication. Graph records stay usable while blobs
// are absent.
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BlobReference {
    Edition {
        key: EditionKey,
        file_name: String,
        media_kind: MediaKind,
    },
    FieldValue {
        item: NodeId,
        field: FieldId,
        entry: EntryId,
    },
    SourceRecord {
        command: GraphOpId,
        subchange_index: usize,
    },
}

fn media_kind_rank(kind: MediaKind) -> u8 {
    match kind {
        MediaKind::Pdf => 0,
        MediaKind::Epub => 1,
        MediaKind::Audio => 2,
    }
}

impl PartialOrd for BlobReference {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for BlobReference {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        match (self, other) {
            (
                Self::Edition {
                    key: ka,
                    file_name: fa,
                    media_kind: ma,
                },
                Self::Edition {
                    key: kb,
                    file_name: fb,
                    media_kind: mb,
                },
            ) => (ka, fa, media_kind_rank(*ma)).cmp(&(kb, fb, media_kind_rank(*mb))),
            (Self::Edition { .. }, _) => Ordering::Less,
            (_, Self::Edition { .. }) => Ordering::Greater,
            (
                Self::FieldValue {
                    item: ia,
                    field: fa,
                    entry: ea,
                },
                Self::FieldValue {
                    item: ib,
                    field: fb,
                    entry: eb,
                },
            ) => (ia, fa, ea).cmp(&(ib, fb, eb)),
            (Self::FieldValue { .. }, _) => Ordering::Less,
            (_, Self::FieldValue { .. }) => Ordering::Greater,
            (
                Self::SourceRecord {
                    command: ca,
                    subchange_index: sa,
                },
                Self::SourceRecord {
                    command: cb,
                    subchange_index: sb,
                },
            ) => (ca, sa).cmp(&(cb, sb)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlobRequirement {
    pub sha256: String,
    pub expected_size: Option<u64>,
    pub name: Option<String>,
    pub kind: Option<MediaKind>,
    pub references: Vec<BlobReference>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlobAvailability {
    Available {
        path: PathBuf,
        size: u64,
    },
    Missing,
    Corrupt {
        path: PathBuf,
        expected_sha256: String,
        actual_sha256: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaResolution {
    pub requirement: BlobRequirement,
    pub availability: BlobAvailability,
}

/// Enumerate every required SHA-256 media blob referenced across Library
/// editions (including historical/tombstoned works), typed `FileHash` field
/// entries, and `Domain::Source` graph subchanges.
pub fn enumerate_required_blobs(history: &History) -> Result<Vec<BlobRequirement>, BundleError> {
    let mut by_hash: BTreeMap<String, BlobRequirement> = BTreeMap::new();

    // 1. Scan all legacy edits for Library editions (live and tombstoned).
    for edit in history.legacy.values() {
        match edit.content() {
            Change::CreateWork { edition, .. } => {
                let key = EditionKey {
                    work: NodeId::Note(edit.id),
                    edition: edit.id,
                };
                record_edition_blobs(&mut by_hash, key, edition);
            }
            Change::PutEdition { key, edition } => {
                record_edition_blobs(&mut by_hash, *key, edition);
            }
            _ => {}
        }
    }

    // 2. Scan lifted legacy field entries for Value::FileHash.
    let snapshot = history.v1_snapshot()?;
    let lift = snapshot.lift_legacy();
    for entry in lift.entries.values() {
        for version in &entry.versions {
            if let Some(stored) = &version.value
                && let Some(Value::FileHash(digest)) = &stored.typed
            {
                let sha256 = hex_bytes(digest);
                insert_blob_ref(
                    &mut by_hash,
                    sha256,
                    None,
                    None,
                    None,
                    BlobReference::FieldValue {
                        item: entry.item,
                        field: entry.field,
                        entry: entry.id,
                    },
                );
            }
        }
    }

    // 3. Scan graph commands for FieldCommand FileHash values and Source
    //    subchanges carrying attachment SHA-256 digests.
    for (&cmd_id, command) in &history.commands {
        for (index, subchange) in command.changes.iter().enumerate() {
            match subchange.domain {
                Domain::Fields => {
                    if let Ok(field_cmd) =
                        serde_json::from_value::<FieldCommand>(subchange.payload.clone())
                    {
                        collect_field_command_blobs(&mut by_hash, &field_cmd);
                    }
                }
                Domain::Source => {
                    collect_source_json_hashes(&mut by_hash, cmd_id, index, &subchange.payload);
                }
                _ => {}
            }
        }
    }

    for requirement in by_hash.values_mut() {
        requirement.references.sort();
        requirement.references.dedup();
    }

    Ok(by_hash.into_values().collect())
}

fn record_edition_blobs(
    by_hash: &mut BTreeMap<String, BlobRequirement>,
    key: EditionKey,
    edition: &crate::library::Edition,
) {
    for media in &edition.files {
        insert_blob_ref(
            by_hash,
            media.sha256.clone(),
            Some(media.size),
            Some(media.name.clone()),
            Some(media.kind),
            BlobReference::Edition {
                key,
                file_name: media.name.clone(),
                media_kind: media.kind,
            },
        );
    }
}

fn collect_field_command_blobs(
    by_hash: &mut BTreeMap<String, BlobRequirement>,
    command: &FieldCommand,
) {
    if let FieldCommand::SetEntry {
        id,
        item,
        field,
        value: Some(stored),
        ..
    } = command
        && let Some(Value::FileHash(digest)) = &stored.typed
    {
        insert_blob_ref(
            by_hash,
            hex_bytes(digest),
            None,
            None,
            None,
            BlobReference::FieldValue {
                item: *item,
                field: *field,
                entry: *id,
            },
        );
    }
}

fn collect_source_json_hashes(
    by_hash: &mut BTreeMap<String, BlobRequirement>,
    command: GraphOpId,
    subchange_index: usize,
    value: &serde_json::Value,
) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, nested) in map {
                if matches!(key.as_str(), "sha256" | "attachment_sha256" | "blob_sha256")
                    && let Some(hash) = nested.as_str()
                    && is_valid_sha256_hex(hash)
                {
                    insert_blob_ref(
                        by_hash,
                        hash.to_owned(),
                        None,
                        None,
                        None,
                        BlobReference::SourceRecord {
                            command,
                            subchange_index,
                        },
                    );
                } else {
                    collect_source_json_hashes(by_hash, command, subchange_index, nested);
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_source_json_hashes(by_hash, command, subchange_index, item);
            }
        }
        _ => {}
    }
}

fn insert_blob_ref(
    by_hash: &mut BTreeMap<String, BlobRequirement>,
    sha256: String,
    expected_size: Option<u64>,
    name: Option<String>,
    kind: Option<MediaKind>,
    reference: BlobReference,
) {
    let entry = by_hash
        .entry(sha256.clone())
        .or_insert_with(|| BlobRequirement {
            sha256,
            expected_size,
            name: name.clone(),
            kind,
            references: Vec::new(),
        });
    if entry.expected_size.is_none() {
        entry.expected_size = expected_size;
    }
    if entry.name.is_none() {
        entry.name = name;
    }
    if entry.kind.is_none() {
        entry.kind = kind;
    }
    entry.references.push(reference);
}

/// Verify supplied attachment bytes against an expected SHA-256 digest (and
/// optional byte size) before publishing them into local storage.
pub fn verify_blob_bytes(
    bytes: &[u8],
    expected_sha256: &str,
    expected_size: Option<u64>,
) -> Result<(), BundleError> {
    if !is_valid_sha256_hex(expected_sha256) {
        return Err(BundleError::BadInventory(format!(
            "Invalid SHA-256 digest '{expected_sha256}'"
        )));
    }
    if let Some(size) = expected_size
        && bytes.len() as u64 != size
    {
        return Err(BundleError::BadInventory(format!(
            "Blob {expected_sha256} size mismatch: expected {size} bytes, got {}",
            bytes.len()
        )));
    }
    let actual = sha256_hex(bytes);
    if actual != expected_sha256 {
        return Err(BundleError::ChecksumMismatch {
            path: format!("blobs/{expected_sha256}"),
            expected: expected_sha256.to_owned(),
            actual,
        });
    }
    Ok(())
}

/// Inspect local media availability for every blob required by `history`.
pub fn resolve_media_inventory(
    history: &History,
    media_root: Option<&Path>,
) -> Result<Vec<MediaResolution>, BundleError> {
    let requirements = enumerate_required_blobs(history)?;
    let mut results = Vec::with_capacity(requirements.len());

    for requirement in requirements {
        let availability = match media_root {
            None => BlobAvailability::Missing,
            Some(root) => {
                let candidate = root.join(&requirement.sha256);
                match candidate.symlink_metadata() {
                    Ok(meta) if meta.is_file() => {
                        let (actual_sha256, size) = hash_file(&candidate)?;
                        if actual_sha256 != requirement.sha256
                            || requirement
                                .expected_size
                                .is_some_and(|expected| expected != size)
                        {
                            BlobAvailability::Corrupt {
                                path: candidate,
                                expected_sha256: requirement.sha256.clone(),
                                actual_sha256,
                            }
                        } else {
                            BlobAvailability::Available {
                                path: candidate,
                                size,
                            }
                        }
                    }
                    Ok(_) => BlobAvailability::Missing,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        BlobAvailability::Missing
                    }
                    Err(error) => return Err(BundleError::Io(error)),
                }
            }
        };
        results.push(MediaResolution {
            requirement,
            availability,
        });
    }

    Ok(results)
}

// ============================================================================
// AUTHORITY BOUNDARY (4/4): Restore in isolation
// Plan and inspect an isolated restore before activating or creating files.
// ============================================================================

/// Pre-activation plan produced by inspecting a WrOS bundle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IsolatedRestorePlan {
    pub bundle_dir: PathBuf,
    pub library_id: Option<LibraryId>,
    pub exported_from_device: Option<u64>,
    pub fresh_device_id: u64,
    pub frontier: CausalFrontier,
    pub missing_blobs: Vec<MissingBlob>,
    pub unresolved_references: UnresolvedSummary,
    pub conflicts: ConflictSummary,
    pub can_activate: bool,
    pub blockers: Vec<String>,
}

/// Inspect a WrOS bundle and produce an isolated restore plan without writing
/// to the destination or touching any live library.
pub fn plan_isolated_restore(
    bundle_dir: &Path,
    options: &RestoreOptions,
) -> Result<IsolatedRestorePlan, BundleError> {
    let (inspection, _, writers) = validate_bundle_with_checkpoint(bundle_dir)?;
    let fresh_device_id =
        options.resolve_device_id(inspection.manifest.exported_from_device, &writers)?;
    let mut blockers = Vec::new();
    if !inspection.unknown_records.is_empty() {
        blockers.push(format!(
            "Bundle contains {} unsupported record(s) whose meaning is required before activation",
            inspection.unknown_records.len()
        ));
    }
    if !options.allow_missing_blobs && !inspection.missing_blobs.is_empty() {
        blockers.push(format!(
            "Bundle is missing {} required attachment blob(s)",
            inspection.missing_blobs.len()
        ));
    }
    for (domain, version) in &inspection.unsupported_payloads {
        blockers.push(format!(
            "Bundle history uses {domain:?} payload version {version}, which this build cannot replay"
        ));
    }
    Ok(IsolatedRestorePlan {
        bundle_dir: bundle_dir.to_owned(),
        library_id: inspection.library_id,
        exported_from_device: inspection.manifest.exported_from_device,
        fresh_device_id,
        frontier: inspection.frontier,
        missing_blobs: inspection.missing_blobs,
        unresolved_references: inspection.unresolved_references,
        conflicts: inspection.conflicts,
        can_activate: blockers.is_empty(),
        blockers,
    })
}

#[cfg(test)]
mod rc36_input {
    use super::*;
    use crate::graph::bundle::{ExportOptions, export_replica, restore_bundle_isolated};
    use crate::model::Place;

    fn note(clock: u64) -> Edit {
        let id = OpId { clock, device: 11 };
        Edit {
            id,
            dependencies: if clock == 1 {
                BTreeSet::new()
            } else {
                [OpId {
                    clock: clock - 1,
                    ..id
                }]
                .into()
            },
            change: Change::CreateWithText {
                place: Place::default(),
                text: format!("Note {clock}"),
                tag: None,
            },
        }
    }

    #[test]
    fn rc36_cr250_083_framing_and_084_resume() {
        let mut store = PagedLoroStore::new(11).unwrap();
        store.append(note(1)).unwrap();
        store.append(note(2)).unwrap();
        let since = CausalFrontier::default();
        let bytes = serde_json::to_vec(&(vec![note(1)], Vec::<Command>::new())).unwrap();
        for limit in [0, 1, bytes.len() - 1] {
            let slice = enumerate_updates_since(&store, &since, limit).unwrap();
            assert!(slice.truncated && slice.edits.is_empty());
            assert!(slice.serialized_bytes <= limit);
            assert_eq!(slice.to_frontier, since);
        }
        let slice = enumerate_updates_since(&store, &since, bytes.len()).unwrap();
        assert_eq!(slice.edits, [note(1)]);
        assert_eq!(slice.serialized_bytes, bytes.len());
        assert_eq!(slice.sha256, sha256_hex(&bytes));
        assert_eq!(slice.to_frontier.legacy_edit_count, 1);
        assert_eq!(slice.sender_head.legacy_edit_count, 2);
        let tail = enumerate_updates_since(&store, &slice.to_frontier, 4096).unwrap();
        assert_eq!(tail.edits, [note(2)]);
        assert!(!tail.truncated);
        assert_eq!(tail.to_frontier, pin_replica(&store).unwrap().frontier);
    }

    #[test]
    fn rc36_cr250_085_parked_update_needs_dependencies() {
        let mut sender = PagedLoroStore::new(11).unwrap();
        let base = sender.append(note(1)).unwrap();
        sender.append(note(2)).unwrap();
        let parked = sender.append(note(3)).unwrap();
        let mut local = PagedLoroStore::new(12).unwrap();
        local.import(&base).unwrap();
        let mut remote = PagedLoroStore::new(13).unwrap();
        remote.import(&base).unwrap();
        remote.import(&parked).unwrap();
        let checkpoint = remote.checkpoint().unwrap();
        assert!(checkpoint.pending.is_some());
        let result = validate_and_classify_import(
            &local,
            &ImportCandidate::Checkpoint {
                receipt_sha256: checkpoint_receipt_sha256(&checkpoint),
                checkpoint,
            },
        );
        assert!(matches!(
            result.outcome,
            ImportOutcome::WaitingForDependencies { .. }
        ));
        assert!(result.applied_frontier.is_none());
    }

    #[test]
    fn rc36_cr250_086_restore_rejects_historical_writer() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("bundle");
        let target = dir.path().join("restore");
        let mut store = PagedLoroStore::new(11).unwrap();
        store.append(note(1)).unwrap();
        export_replica(
            &store,
            &bundle,
            &ExportOptions {
                source_device: Some(12),
                ..Default::default()
            },
        )
        .unwrap();
        let options = RestoreOptions {
            device_id: Some(11),
            ..Default::default()
        };
        assert!(matches!(
            plan_isolated_restore(&bundle, &options),
            Err(BundleError::ReusedDeviceId(11))
        ));
        assert!(matches!(
            restore_bundle_isolated(&bundle, &target, &options),
            Err(BundleError::ReusedDeviceId(11))
        ));
        assert!(!target.exists());
        assert!(
            plan_isolated_restore(&bundle, &RestoreOptions::default())
                .unwrap()
                .can_activate
        );
    }
}
