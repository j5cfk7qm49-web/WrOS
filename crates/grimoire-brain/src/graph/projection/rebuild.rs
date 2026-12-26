//! Bounded history replay and atomic cache generation activation (Session 7).
//!
//! Replaces monolithic full-history projection during normal graph operation:
//! - Pins a durable journal revision on disk in read-only mode (never mutates
//!   Loro or takes `writer.lock`).
//! - Replays history and stages `FactChange` batches in bounded steps so the
//!   input loop stays responsive.
//! - Checks domain payload versions before applying a revision.
//! - Carries unknown graph envelope versions without dropping them and reports
//!   them at activation.
//! - Writes a new cache generation beside the active cache, verifies integrity
//!   and free space, catches up with concurrent durable saves, and activates
//!   atomically while existing readers remain pinned to the prior generation.

mod facts;
mod generations;
mod journal;

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use loro::LoroDoc;
use thiserror::Error;

use crate::graph::projection::{
    Delta, GRAPH_PROJECTION_SCHEMA, IndexStatus, ProjectionError, Revision,
};
use crate::graph::publication::{Command, Domain, GraphError, History, HistoryBuilder};
use crate::graph::query::CancelHandle;
use crate::graph::step::StepStatus;
use crate::graph::{GraphOpId, LibraryId};
use crate::model::{Edit, OpId};
use crate::replica::Engine;

#[cfg(feature = "runtime")]
pub use generations::SqliteBackend;
pub use generations::{
    CacheHealth, GenerationBackend, GenerationId, GenerationManager, GenerationRecord,
    OsSpaceChecker, PinnedRead, ReferenceBackend, SpaceBudget, SpaceChecker, StoredIndexStatus,
};
pub use journal::{JournalPin, SOURCE_PAYLOAD_VERSION, UnknownEnvelope, supported_payload_version};

use facts::{DomainReplay, FactEmitter, ReplayedDomains};
use generations::{StagedGeneration, check_space};
use journal::{
    JournalReadError, JournalTail, PinnedJournalPlan, UpdateImport, collect_legacy_map_names,
    decode_graph_command_entry, decode_legacy_entry, engine_for_layout, import_checked_update,
    init_doc_from_plan, pin_journal, read_graph_command_entries, read_legacy_map_entries,
    scan_updates_after, scan_updates_after_held,
};

/// Configuration for a bounded graph cache rebuild.
#[derive(Clone, Debug)]
pub struct RebuildConfig {
    /// Maximum number of journal updates, edits, commands, or facts processed
    /// in a single call to [`BoundedRebuilder::step`].
    pub batch_size: usize,
    /// Free-space and staging-size safety thresholds.
    pub space_budget: SpaceBudget,
    /// Library ID to assign in the cache stamp when the journal contains only
    /// legacy v1 edits (no graph commands have assigned a library ID yet).
    pub default_library: LibraryId,
    /// Optional expected library ID; if the journal contains a different
    /// library ID, rebuild fails with [`RebuildError::LibraryMismatch`].
    pub expected_library: Option<LibraryId>,
    /// Maximum bounded catch-up rounds for concurrent durable saves arriving
    /// while a rebuild is in progress. Starting over because a checkpoint
    /// removed an update that hadn't been read yet counts as a round.
    pub catch_up_rounds: usize,
    /// Fault-injection switch that aborts activation right before atomically
    /// committing `ACTIVE`, leaving the prior generation intact.
    pub fail_activation_before_commit: bool,
    /// Fault-injection switch: `ACTIVE` is renamed into place, then syncing
    /// its directory reports a failure.
    pub fail_activation_manifest_sync: bool,
}

impl Default for RebuildConfig {
    fn default() -> Self {
        Self {
            batch_size: 128,
            space_budget: SpaceBudget::default(),
            default_library: LibraryId(0),
            expected_library: None,
            catch_up_rounds: 4,
            fail_activation_before_commit: false,
            fail_activation_manifest_sync: false,
        }
    }
}

/// Errors produced during bounded cache rebuild or generation activation.
#[derive(Debug, Error)]
pub enum RebuildError {
    #[error("Rebuild was cancelled")]
    Cancelled,
    #[error(
        "Not enough free disk space for cache rebuild: {available_bytes} bytes available, {required_bytes} bytes required"
    )]
    LowSpace {
        available_bytes: u64,
        required_bytes: u64,
    },
    #[error(
        "Staged cache generation exceeded budget: {staged_bytes} bytes > {max_staging_bytes} bytes"
    )]
    StagingBudgetExceeded {
        staged_bytes: u64,
        max_staging_bytes: u64,
    },
    #[error(
        "Unsupported Brain {domain:?} payload version {version} in command {command:?} (supported: {supported})"
    )]
    UnsupportedPayload {
        command: GraphOpId,
        domain: Domain,
        version: u32,
        supported: u32,
    },
    #[error("Cannot activate graph cache generation because {} unknown graph envelope(s) are present", envelopes.len())]
    UnknownEnvelopes {
        envelopes: Vec<UnknownEnvelope>,
        pinned_revision: Revision,
    },
    #[error("Brain library mismatch: expected {expected:?}, journal has {actual:?}")]
    LibraryMismatch {
        expected: LibraryId,
        actual: LibraryId,
    },
    #[error("No active graph cache generation is available")]
    NoActiveGeneration,
    #[error("Graph cache is corrupt: {0}")]
    CacheCorrupt(String),
    #[error("Staged generation validation failed: {0}")]
    ValidationFailed(String),
    #[error("Cache generation activation aborted: {0}")]
    ActivationAborted(String),
    #[error("Journal read failed: {0}")]
    Journal(String),
    #[error("Domain replay failed: {0}")]
    Replay(String),
    #[error(transparent)]
    Projection(#[from] ProjectionError),
    #[error(transparent)]
    Graph(#[from] GraphError),
    #[error("Cache I/O failed: {0}")]
    Io(#[from] io::Error),
    #[error("Cache metadata JSON failed: {0}")]
    Json(#[from] serde_json::Error),
}

impl From<JournalReadError> for RebuildError {
    fn from(err: JournalReadError) -> Self {
        match err {
            JournalReadError::Io(io_err) => Self::Io(io_err),
            JournalReadError::Json(json_err) => Self::Json(json_err),
            JournalReadError::Graph(graph_err) => Self::Graph(graph_err),
            JournalReadError::UnsupportedPayload {
                command,
                domain,
                version,
                supported,
            } => Self::UnsupportedPayload {
                command,
                domain,
                version,
                supported,
            },
            JournalReadError::InvalidManifest => {
                Self::Journal("invalid journal checkpoint manifest".into())
            }
            JournalReadError::WrongEngine(engine) => {
                Self::Journal(format!("unsupported journal engine: {}", engine.as_str()))
            }
            JournalReadError::InvalidDocument(msg) | JournalReadError::Loro(msg) => {
                Self::Journal(msg)
            }
        }
    }
}

/// Current phase of a [`BoundedRebuilder`] state machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RebuildPhase {
    PinJournal,
    LoadingUpdates,
    ScanningLegacyPages,
    ScanningGraphCommands,
    ReplayingDomains,
    StagingFacts,
    CheckingCatchUp,
    Activating,
    Finished,
}

/// Metrics returned by a single bounded call to [`BoundedRebuilder::step`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepProgress {
    pub phase: RebuildPhase,
    /// Number of bounded units (updates, edits, commands, or facts) processed
    /// in this step. Guaranteed `<= config.batch_size`.
    pub units_processed: usize,
    pub total_steps: usize,
    pub staged_bytes: u64,
}

/// Result of a completed rebuild and atomic cache generation activation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivationReport {
    pub record: GenerationRecord,
    pub pin: JournalPin,
    pub total_steps: usize,
    pub legacy_edits_scanned: usize,
    pub graph_commands_scanned: usize,
    pub facts_staged: usize,
    pub catch_up_rounds: usize,
    pub unknown_envelopes: Vec<UnknownEnvelope>,
}

/// Outcome of one call to [`BoundedRebuilder::step`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepOutcome {
    Progressed(StepProgress),
    Completed(ActivationReport),
}

enum State<B: GenerationBackend> {
    PinJournal,
    LoadingUpdates {
        pin: JournalPin,
        engine: Engine,
        doc: LoroDoc,
        updates: Vec<(u64, PathBuf)>,
        next_update: usize,
        current_tail: u64,
    },
    ScanningLegacyPages {
        pin: JournalPin,
        engine: Engine,
        doc: LoroDoc,
        current_tail: u64,
        map_names: Vec<String>,
        next_map: usize,
        current_entries: Vec<(String, String)>,
        next_entry: usize,
        legacy: BTreeMap<OpId, Edit>,
    },
    ScanningGraphCommands {
        pin: JournalPin,
        engine: Engine,
        doc: LoroDoc,
        current_tail: u64,
        legacy: BTreeMap<OpId, Edit>,
        command_entries: Vec<(String, String)>,
        next_entry: usize,
        commands: BTreeMap<GraphOpId, Command>,
        unknown_envelopes: Vec<UnknownEnvelope>,
    },
    /// Builds the validated causal `History` in bounded steps.
    BuildingHistory {
        pin: JournalPin,
        engine: Engine,
        doc: LoroDoc,
        current_tail: u64,
        builder: Box<HistoryBuilder>,
        unknown_envelopes: Vec<UnknownEnvelope>,
        legacy_count: usize,
        command_count: usize,
    },
    /// Drives each domain's resumable stepper in bounded steps.
    ReplayingDomain {
        pin: JournalPin,
        engine: Engine,
        doc: LoroDoc,
        current_tail: u64,
        history: Box<History>,
        replay: Box<DomainReplay>,
        target_revision: Revision,
        staging_revision: Revision,
        unknown_envelopes: Vec<UnknownEnvelope>,
        legacy_count: usize,
        command_count: usize,
    },
    /// Streams bounded `FactChange` batches into the staged generation.
    StagingFacts {
        pin: JournalPin,
        engine: Engine,
        doc: LoroDoc,
        current_tail: u64,
        target_revision: Revision,
        staging_revision: Revision,
        staged: StagedGeneration<B>,
        domains: Box<ReplayedDomains>,
        emitter: Box<FactEmitter>,
        facts_staged: usize,
        unknown_envelopes: Vec<UnknownEnvelope>,
        legacy_count: usize,
        command_count: usize,
    },
    CheckingCatchUp {
        pin: JournalPin,
        engine: Engine,
        doc: LoroDoc,
        current_tail: u64,
        target_revision: Revision,
        staged: StagedGeneration<B>,
        unknown_envelopes: Vec<UnknownEnvelope>,
        legacy_count: usize,
        command_count: usize,
        facts_staged: usize,
    },
    Activating {
        pin: JournalPin,
        engine: Engine,
        doc: LoroDoc,
        current_tail: u64,
        target_revision: Revision,
        final_status: IndexStatus,
        staged: StagedGeneration<B>,
        unknown_envelopes: Vec<UnknownEnvelope>,
        legacy_count: usize,
        command_count: usize,
        facts_staged: usize,
    },
    Finished,
}

/// Step-by-step bounded cache rebuilder.
///
/// Call [`step`](Self::step) repeatedly from a background worker or interleaved
/// with an input loop; each call performs at most `config.batch_size` units of
/// work, checks cancellation and disk space, and yields cleanly.
pub struct BoundedRebuilder<'a, B: GenerationBackend> {
    journal_root: PathBuf,
    manager: &'a GenerationManager<B>,
    config: RebuildConfig,
    space: Arc<dyn SpaceChecker>,
    state: Option<State<B>>,
    total_steps: usize,
    catch_up_rounds: usize,
    base_active_generation: Option<GenerationId>,
    carried_unknown_envelopes: Vec<UnknownEnvelope>,
    /// Whether the last pinned journal had a manifest naming its engine.
    engine_from_manifest: bool,
}

impl<'a, B: GenerationBackend> BoundedRebuilder<'a, B> {
    pub fn new(
        journal_root: impl AsRef<Path>,
        manager: &'a GenerationManager<B>,
        mut config: RebuildConfig,
        space: Arc<dyn SpaceChecker>,
    ) -> Self {
        if config.batch_size == 0 {
            config.batch_size = 1;
        }
        Self {
            journal_root: journal_root.as_ref().to_path_buf(),
            manager,
            config,
            space,
            state: Some(State::PinJournal),
            total_steps: 0,
            catch_up_rounds: 0,
            base_active_generation: manager.active_record().map(|r| r.generation),
            carried_unknown_envelopes: Vec::new(),
            engine_from_manifest: true,
        }
    }

    pub fn phase(&self) -> RebuildPhase {
        match self.state.as_ref() {
            Some(State::PinJournal) => RebuildPhase::PinJournal,
            Some(State::LoadingUpdates { .. }) => RebuildPhase::LoadingUpdates,
            Some(State::ScanningLegacyPages { .. }) => RebuildPhase::ScanningLegacyPages,
            Some(State::ScanningGraphCommands { .. }) => RebuildPhase::ScanningGraphCommands,
            Some(State::BuildingHistory { .. } | State::ReplayingDomain { .. }) => {
                RebuildPhase::ReplayingDomains
            }
            Some(State::StagingFacts { .. }) => RebuildPhase::StagingFacts,
            Some(State::CheckingCatchUp { .. }) => RebuildPhase::CheckingCatchUp,
            Some(State::Activating { .. }) => RebuildPhase::Activating,
            Some(State::Finished) | None => RebuildPhase::Finished,
        }
    }

    /// Unknown graph envelopes discovered so far during scanning.
    pub fn unknown_envelopes(&self) -> &[UnknownEnvelope] {
        &self.carried_unknown_envelopes
    }

    /// Run to completion in a loop, checking `cancel` on every bounded step.
    pub fn run_to_completion(
        &mut self,
        cancel: &CancelHandle,
    ) -> Result<ActivationReport, RebuildError> {
        loop {
            match self.step(cancel)? {
                StepOutcome::Progressed(_) => {}
                StepOutcome::Completed(report) => return Ok(report),
            }
        }
    }

    /// Advance the rebuild by one bounded step (`units_processed <= batch_size`).
    pub fn step(&mut self, cancel: &CancelHandle) -> Result<StepOutcome, RebuildError> {
        if cancel.is_cancelled() {
            self.abort_and_cleanup();
            return Err(RebuildError::Cancelled);
        }

        let current = self.state.take().unwrap_or(State::Finished);
        let result = self.step_inner(current, cancel);
        match result {
            Ok((next_state, outcome)) => {
                self.state = Some(next_state);
                Ok(outcome)
            }
            Err(err) => {
                self.state = Some(State::Finished);
                Err(err)
            }
        }
    }

    /// Start another bounded catch-up round after the journal moved on.
    ///
    /// Newer update files are imported one by one when every newer sequence
    /// still has its own file. When a checkpoint has folded saves in and
    /// pruned their files, the journal is pinned again from the checkpoint.
    fn catch_up(
        &mut self,
        mut pin: JournalPin,
        engine: Engine,
        doc: LoroDoc,
        staged: StagedGeneration<B>,
        journal: JournalTail,
    ) -> (State<B>, StepOutcome) {
        staged.discard();
        self.catch_up_rounds += 1;
        let progress = StepOutcome::Progressed(StepProgress {
            phase: RebuildPhase::CheckingCatchUp,
            units_processed: 1,
            total_steps: self.total_steps,
            staged_bytes: 0,
        });
        if !journal.contiguous {
            return (State::PinJournal, progress);
        }
        pin.journal_tail = journal.tail;
        pin.update_count += journal.newer.len();
        (
            State::LoadingUpdates {
                pin,
                engine,
                doc,
                updates: journal.newer,
                next_update: 0,
                current_tail: journal.tail,
            },
            progress,
        )
    }

    fn abort_and_cleanup(&mut self) {
        if let Some(
            State::StagingFacts { staged, .. }
            | State::CheckingCatchUp { staged, .. }
            | State::Activating { staged, .. },
        ) = self.state.take()
        {
            staged.discard();
        }
        self.state = Some(State::Finished);
    }

    fn step_inner(
        &mut self,
        current: State<B>,
        cancel: &CancelHandle,
    ) -> Result<(State<B>, StepOutcome), RebuildError> {
        let batch = self.config.batch_size;
        self.total_steps += 1;

        match current {
            State::PinJournal => {
                check_space(
                    self.manager.graph_cache_dir(),
                    0,
                    &self.config.space_budget,
                    self.space.as_ref(),
                )?;
                let PinnedJournalPlan {
                    pin,
                    engine,
                    engine_from_manifest,
                    snapshot_bytes,
                    pending_bytes,
                    update_files,
                    root,
                } = pin_journal(&self.journal_root)?;
                self.engine_from_manifest = engine_from_manifest;
                let doc = init_doc_from_plan(&PinnedJournalPlan {
                    root,
                    pin: pin.clone(),
                    engine,
                    engine_from_manifest,
                    snapshot_bytes,
                    pending_bytes,
                    update_files: Vec::new(),
                })?;
                let current_tail = pin.journal_tail;
                Ok((
                    State::LoadingUpdates {
                        pin,
                        engine,
                        doc,
                        updates: update_files,
                        next_update: 0,
                        current_tail,
                    },
                    StepOutcome::Progressed(StepProgress {
                        phase: RebuildPhase::PinJournal,
                        units_processed: 1,
                        total_steps: self.total_steps,
                        staged_bytes: 0,
                    }),
                ))
            }

            State::LoadingUpdates {
                pin,
                engine,
                doc,
                updates,
                mut next_update,
                current_tail,
            } => {
                let mut processed = 0;
                while next_update < updates.len() && processed < batch {
                    if cancel.is_cancelled() {
                        return Err(RebuildError::Cancelled);
                    }
                    let (seq, ref path) = updates[next_update];
                    match import_checked_update(&doc, path)? {
                        UpdateImport::Imported => {}
                        UpdateImport::Damaged => {
                            return Err(RebuildError::Journal(format!(
                                "update {seq} ({}) failed integrity verification; refusing to publish incomplete generation",
                                path.display()
                            )));
                        }
                        // Its contents are in a newer checkpoint now, so pin
                        // the journal again from there.
                        UpdateImport::Gone
                            if self.catch_up_rounds < self.config.catch_up_rounds =>
                        {
                            self.catch_up_rounds += 1;
                            return Ok((
                                State::PinJournal,
                                StepOutcome::Progressed(StepProgress {
                                    phase: RebuildPhase::LoadingUpdates,
                                    units_processed: processed,
                                    total_steps: self.total_steps,
                                    staged_bytes: 0,
                                }),
                            ));
                        }
                        UpdateImport::Gone => {
                            return Err(RebuildError::Journal(format!(
                                "update {seq} ({}) was removed before the rebuild could read it",
                                path.display()
                            )));
                        }
                    }
                    next_update += 1;
                    processed += 1;
                }
                if next_update < updates.len() {
                    Ok((
                        State::LoadingUpdates {
                            pin,
                            engine,
                            doc,
                            updates,
                            next_update,
                            current_tail,
                        },
                        StepOutcome::Progressed(StepProgress {
                            phase: RebuildPhase::LoadingUpdates,
                            units_processed: processed,
                            total_steps: self.total_steps,
                            staged_bytes: 0,
                        }),
                    ))
                } else {
                    let engine = engine_for_layout(&doc, engine, self.engine_from_manifest);
                    let map_names = collect_legacy_map_names(&doc, engine)?;
                    Ok((
                        State::ScanningLegacyPages {
                            pin,
                            engine,
                            doc,
                            current_tail,
                            map_names,
                            next_map: 0,
                            current_entries: Vec::new(),
                            next_entry: 0,
                            legacy: BTreeMap::new(),
                        },
                        StepOutcome::Progressed(StepProgress {
                            phase: RebuildPhase::LoadingUpdates,
                            units_processed: processed,
                            total_steps: self.total_steps,
                            staged_bytes: 0,
                        }),
                    ))
                }
            }

            State::ScanningLegacyPages {
                pin,
                engine,
                doc,
                current_tail,
                map_names,
                mut next_map,
                mut current_entries,
                mut next_entry,
                mut legacy,
            } => {
                let mut processed = 0;
                while processed < batch {
                    if cancel.is_cancelled() {
                        return Err(RebuildError::Cancelled);
                    }
                    if next_entry >= current_entries.len() {
                        if next_map >= map_names.len() {
                            break;
                        }
                        current_entries = read_legacy_map_entries(&doc, &map_names[next_map])?;
                        next_map += 1;
                        next_entry = 0;
                        continue;
                    }
                    let (ref key, ref record) = current_entries[next_entry];
                    decode_legacy_entry(key, record, &mut legacy)?;
                    next_entry += 1;
                    processed += 1;
                }

                let done_legacy =
                    next_entry >= current_entries.len() && next_map >= map_names.len();
                if !done_legacy {
                    Ok((
                        State::ScanningLegacyPages {
                            pin,
                            engine,
                            doc,
                            current_tail,
                            map_names,
                            next_map,
                            current_entries,
                            next_entry,
                            legacy,
                        },
                        StepOutcome::Progressed(StepProgress {
                            phase: RebuildPhase::ScanningLegacyPages,
                            units_processed: processed,
                            total_steps: self.total_steps,
                            staged_bytes: 0,
                        }),
                    ))
                } else {
                    let command_entries = read_graph_command_entries(&doc)?;
                    Ok((
                        State::ScanningGraphCommands {
                            pin,
                            engine,
                            doc,
                            current_tail,
                            legacy,
                            command_entries,
                            next_entry: 0,
                            commands: BTreeMap::new(),
                            unknown_envelopes: Vec::new(),
                        },
                        StepOutcome::Progressed(StepProgress {
                            phase: RebuildPhase::ScanningLegacyPages,
                            units_processed: processed,
                            total_steps: self.total_steps,
                            staged_bytes: 0,
                        }),
                    ))
                }
            }

            State::ScanningGraphCommands {
                pin,
                engine,
                doc,
                current_tail,
                legacy,
                command_entries,
                mut next_entry,
                mut commands,
                mut unknown_envelopes,
            } => {
                let mut processed = 0;
                while next_entry < command_entries.len() && processed < batch {
                    if cancel.is_cancelled() {
                        return Err(RebuildError::Cancelled);
                    }
                    let (ref key, ref record) = command_entries[next_entry];
                    decode_graph_command_entry(key, record, &mut commands, &mut unknown_envelopes)?;
                    next_entry += 1;
                    processed += 1;
                }
                self.carried_unknown_envelopes = unknown_envelopes.clone();

                if next_entry < command_entries.len() {
                    Ok((
                        State::ScanningGraphCommands {
                            pin,
                            engine,
                            doc,
                            current_tail,
                            legacy,
                            command_entries,
                            next_entry,
                            commands,
                            unknown_envelopes,
                        },
                        StepOutcome::Progressed(StepProgress {
                            phase: RebuildPhase::ScanningGraphCommands,
                            units_processed: processed,
                            total_steps: self.total_steps,
                            staged_bytes: 0,
                        }),
                    ))
                } else {
                    let legacy_count = legacy.len();
                    let command_count = commands.len();
                    let builder = Box::new(HistoryBuilder::new(legacy, commands));
                    Ok((
                        State::BuildingHistory {
                            pin,
                            engine,
                            doc,
                            current_tail,
                            builder,
                            unknown_envelopes,
                            legacy_count,
                            command_count,
                        },
                        StepOutcome::Progressed(StepProgress {
                            phase: RebuildPhase::ScanningGraphCommands,
                            units_processed: processed,
                            total_steps: self.total_steps,
                            staged_bytes: 0,
                        }),
                    ))
                }
            }

            State::BuildingHistory {
                pin,
                engine,
                doc,
                current_tail,
                mut builder,
                unknown_envelopes,
                legacy_count,
                command_count,
            } => {
                check_space(
                    self.manager.graph_cache_dir(),
                    0,
                    &self.config.space_budget,
                    self.space.as_ref(),
                )?;
                let status = builder.step(batch, cancel)?;
                if cancel.is_cancelled() {
                    return Err(RebuildError::Cancelled);
                }
                match status {
                    StepStatus::More { units } => Ok((
                        State::BuildingHistory {
                            pin,
                            engine,
                            doc,
                            current_tail,
                            builder,
                            unknown_envelopes,
                            legacy_count,
                            command_count,
                        },
                        StepOutcome::Progressed(StepProgress {
                            phase: RebuildPhase::ReplayingDomains,
                            units_processed: units,
                            total_steps: self.total_steps,
                            staged_bytes: 0,
                        }),
                    )),
                    StepStatus::Done {
                        value: history,
                        units,
                    } => {
                        let library = match (self.config.expected_library, history.library) {
                            (Some(expected), Some(actual)) if expected != actual => {
                                return Err(RebuildError::LibraryMismatch { expected, actual });
                            }
                            (_, Some(actual)) => actual,
                            (Some(expected), None) => expected,
                            (None, None) => self.config.default_library,
                        };
                        let target_revision = Revision {
                            library,
                            frontier: history.tips().clone(),
                            schema: GRAPH_PROJECTION_SCHEMA,
                        };
                        let staging_revision = Revision {
                            library,
                            frontier: BTreeSet::new(),
                            schema: GRAPH_PROJECTION_SCHEMA,
                        };

                        Ok((
                            State::ReplayingDomain {
                                pin,
                                engine,
                                doc,
                                current_tail,
                                history: Box::new(history),
                                replay: Box::new(DomainReplay::new()),
                                target_revision,
                                staging_revision,
                                unknown_envelopes,
                                legacy_count,
                                command_count,
                            },
                            StepOutcome::Progressed(StepProgress {
                                phase: RebuildPhase::ReplayingDomains,
                                units_processed: units,
                                total_steps: self.total_steps,
                                staged_bytes: 0,
                            }),
                        ))
                    }
                }
            }

            State::ReplayingDomain {
                pin,
                engine,
                doc,
                current_tail,
                history,
                mut replay,
                target_revision,
                staging_revision,
                unknown_envelopes,
                legacy_count,
                command_count,
            } => {
                check_space(
                    self.manager.graph_cache_dir(),
                    0,
                    &self.config.space_budget,
                    self.space.as_ref(),
                )?;
                let status = replay.step(&history, batch, cancel)?;
                if cancel.is_cancelled() {
                    return Err(RebuildError::Cancelled);
                }
                match status {
                    StepStatus::More { units } => Ok((
                        State::ReplayingDomain {
                            pin,
                            engine,
                            doc,
                            current_tail,
                            history,
                            replay,
                            target_revision,
                            staging_revision,
                            unknown_envelopes,
                            legacy_count,
                            command_count,
                        },
                        StepOutcome::Progressed(StepProgress {
                            phase: RebuildPhase::ReplayingDomains,
                            units_processed: units,
                            total_steps: self.total_steps,
                            staged_bytes: 0,
                        }),
                    )),
                    StepStatus::Done {
                        value: domains,
                        units,
                    } => {
                        drop(history);
                        let domains = Box::new(domains);
                        let emitter = Box::new(FactEmitter::new());
                        let staged = self.manager.begin_staging(
                            staging_revision.clone(),
                            &self.config.space_budget,
                            self.space.as_ref(),
                        )?;
                        let staged_bytes = staged.staged_bytes;

                        Ok((
                            State::StagingFacts {
                                pin,
                                engine,
                                doc,
                                current_tail,
                                target_revision,
                                staging_revision,
                                staged,
                                domains,
                                emitter,
                                facts_staged: 0,
                                unknown_envelopes,
                                legacy_count,
                                command_count,
                            },
                            StepOutcome::Progressed(StepProgress {
                                phase: RebuildPhase::ReplayingDomains,
                                units_processed: units,
                                total_steps: self.total_steps,
                                staged_bytes,
                            }),
                        ))
                    }
                }
            }

            State::StagingFacts {
                pin,
                engine,
                doc,
                current_tail,
                target_revision,
                mut staging_revision,
                mut staged,
                mut domains,
                mut emitter,
                mut facts_staged,
                unknown_envelopes,
                legacy_count,
                command_count,
            } => {
                if let Err(err) = check_space(
                    self.manager.graph_cache_dir(),
                    staged.staged_bytes,
                    &self.config.space_budget,
                    self.space.as_ref(),
                ) {
                    staged.discard();
                    return Err(err);
                }

                let fact_batch = match emitter.next_batch(&mut domains, batch, cancel) {
                    Ok(batch) => batch,
                    Err(err) => {
                        staged.discard();
                        return Err(err);
                    }
                };
                if cancel.is_cancelled() {
                    staged.discard();
                    return Err(RebuildError::Cancelled);
                }

                let facts_in_batch = fact_batch.changes.len();
                let units = fact_batch.units;
                let is_last = fact_batch.done;
                let next_rev = if is_last {
                    target_revision.clone()
                } else {
                    staging_revision.clone()
                };

                let delta = Delta {
                    from: staging_revision.clone(),
                    to: next_rev.clone(),
                    changes: fact_batch.changes,
                };
                let staged_bytes = match staged.apply_batch(&delta) {
                    Ok(bytes) => bytes,
                    Err(err) => {
                        staged.discard();
                        return Err(err);
                    }
                };
                staging_revision = next_rev;
                facts_staged += facts_in_batch;

                if let Err(err) = check_space(
                    self.manager.graph_cache_dir(),
                    staged_bytes,
                    &self.config.space_budget,
                    self.space.as_ref(),
                ) {
                    staged.discard();
                    return Err(err);
                }

                if !is_last {
                    Ok((
                        State::StagingFacts {
                            pin,
                            engine,
                            doc,
                            current_tail,
                            target_revision,
                            staging_revision,
                            staged,
                            domains,
                            emitter,
                            facts_staged,
                            unknown_envelopes,
                            legacy_count,
                            command_count,
                        },
                        StepOutcome::Progressed(StepProgress {
                            phase: RebuildPhase::StagingFacts,
                            units_processed: units,
                            total_steps: self.total_steps,
                            staged_bytes,
                        }),
                    ))
                } else {
                    Ok((
                        State::CheckingCatchUp {
                            pin,
                            engine,
                            doc,
                            current_tail,
                            target_revision,
                            staged,
                            unknown_envelopes,
                            legacy_count,
                            command_count,
                            facts_staged,
                        },
                        StepOutcome::Progressed(StepProgress {
                            phase: RebuildPhase::StagingFacts,
                            units_processed: units,
                            total_steps: self.total_steps,
                            staged_bytes,
                        }),
                    ))
                }
            }

            State::CheckingCatchUp {
                pin,
                engine,
                doc,
                current_tail,
                target_revision,
                staged,
                unknown_envelopes,
                legacy_count,
                command_count,
                facts_staged,
            } => {
                let staged_bytes = staged.staged_bytes;
                let journal = scan_updates_after(&self.journal_root, current_tail)?;
                let advanced = journal.advanced(current_tail);

                if advanced && self.catch_up_rounds < self.config.catch_up_rounds {
                    // Concurrent durable saves arrived during rebuild; discard
                    // the superseded staging file and catch up in bounded steps.
                    Ok(self.catch_up(pin, engine, doc, staged, journal))
                } else {
                    let final_status = if advanced {
                        IndexStatus::Updating
                    } else {
                        IndexStatus::Current
                    };
                    Ok((
                        State::Activating {
                            pin,
                            engine,
                            doc,
                            current_tail,
                            target_revision,
                            final_status,
                            staged,
                            unknown_envelopes,
                            legacy_count,
                            command_count,
                            facts_staged,
                        },
                        StepOutcome::Progressed(StepProgress {
                            phase: RebuildPhase::CheckingCatchUp,
                            units_processed: 1,
                            total_steps: self.total_steps,
                            staged_bytes,
                        }),
                    ))
                }
            }

            State::Activating {
                pin,
                engine,
                doc,
                current_tail,
                target_revision,
                final_status,
                staged,
                unknown_envelopes,
                legacy_count,
                command_count,
                facts_staged,
            } => {
                // Unknown graph envelopes are carried verbatim through replay
                // and reported at activation; never drop them or silently
                // activate an incomplete interpretation.
                if !unknown_envelopes.is_empty() {
                    staged.discard();
                    return Err(RebuildError::UnknownEnvelopes {
                        envelopes: unknown_envelopes,
                        pinned_revision: target_revision,
                    });
                }

                // Check the journal again and keep the writer from saving
                // until `ACTIVE` is published, so a save that landed after the
                // catch-up check is never hidden behind `Current`.
                let (publish_guard, journal) =
                    scan_updates_after_held(&self.journal_root, current_tail)?;
                let advanced = journal.advanced(current_tail);
                if advanced && self.catch_up_rounds < self.config.catch_up_rounds {
                    drop(publish_guard);
                    return Ok(self.catch_up(pin, engine, doc, staged, journal));
                }
                let final_status = if advanced {
                    IndexStatus::Updating
                } else {
                    final_status
                };

                let record = self.manager.activate(
                    staged,
                    target_revision,
                    final_status,
                    current_tail,
                    &self.config.space_budget,
                    self.space.as_ref(),
                    self.config.fail_activation_before_commit,
                    self.config.fail_activation_manifest_sync,
                    self.base_active_generation,
                    cancel,
                )?;
                drop(publish_guard);

                Ok((
                    State::Finished,
                    StepOutcome::Completed(ActivationReport {
                        record,
                        pin,
                        total_steps: self.total_steps,
                        legacy_edits_scanned: legacy_count,
                        graph_commands_scanned: command_count,
                        facts_staged,
                        catch_up_rounds: self.catch_up_rounds,
                        unknown_envelopes,
                    }),
                ))
            }

            State::Finished => Err(RebuildError::ValidationFailed(
                "rebuilder has already finished".into(),
            )),
        }
    }
}
