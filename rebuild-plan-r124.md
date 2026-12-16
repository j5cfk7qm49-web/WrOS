# PLAN: resumable Brain cache rebuild (from Neon round 124)

Written by Neon in round 124 against `sprint/brain-outliner` at `7468810`, saved here by the
coordinator. `development` has moved on since (`cf8e83b5`), so every round re-checks each file,
function and line reference below against its own base before relying on it. Closes review finding
4906658511 on PR #250: `BoundedRebuilder::step` does not bound its work.

## Coordinator decisions (these override the plan where they differ)

- **Base.** Every round works from branch `rebuild/resumable`, cut from `development`. It adds
  `crates/grimoire-brain/src/graph/step.rs` with the shared contract: `pub(crate) enum StepStatus<T>
  { More { units }, Done { value, units } }`, `pub(crate) const UNBOUNDED`, and
  `pub(crate) fn run_to_completion(budget, cancel, step)`, which drives a stepper and asserts
  `units <= budget` on every step. Use it; do not define another.
- **Cancel.** A stepper that sees `cancel.is_cancelled()` stops early and returns
  `Ok(StepStatus::More { units })` with the units done so far. It stays resumable and never returns
  an error for a cancel. Round 4's rebuilder turns a cancel into `RebuildError::Cancelled` between
  steps. This keeps every stepper's error type as it is today.
- **Visibility and tests.** Steppers are `pub(crate)`. Their tests are unit tests inside the crate
  (a `#[cfg(test)] mod r124_tests;` beside the module, in its own file), not files under
  `crates/grimoire-brain/tests/`, which can only reach the public API. Round 4's end-to-end tests go
  under `tests/` because they use the public rebuilder.
- **Rounds 1, 2 and 3 run at the same time** on separate files. Each keeps its monolithic function
  as a wrapper over its stepper (via `run_to_completion(UNBOUNDED, &CancelHandle::default(), ..)`),
  so no caller changes until round 4.
- **Saved format.** None changes. Paging `brain-graph-commands-v1` stays out (section 4).

## 1. Where the unbounded work is today

Round 113 split `BoundedRebuilder::step` so each domain runs in its own `State::ReplayingDomain`
step with a cancel check between domains. Inside each step, work still scales with the whole library,
and `units_processed` is hardcoded to 1. (L = legacy edits, C = graph commands, N = items,
P = placements, E = edges, A = taxonomy assignments, F = field entries.)

| Step | Where | What runs whole in one `step()` | Cost |
|---|---|---|---|
| `ReplayingDomains` | `rebuild.rs` -> `publication.rs` `History::new` | walks all legacy edits (pending, tips, clock), copies legacy tips to tips, walks all commands (`validate`, library check, members, pending, tips) | O((L + C) log(L + C)) |
| Snapshot | `rebuild/facts.rs` -> `History::v1_snapshot` -> `model.rs` `Model::insert`, `Model::snapshot`; `model/legacy.rs` `Snapshot::lift_legacy` | clones and re-validates all L edits into `Model`, 4 passes in `snapshot` (pending, reverse undo/restore, deletions, forward apply), 4 passes in `lift_legacy` (order, nodes, tags, nodes) | O(L log L + N + P + E + T + F) |
| Items | `facts.rs` -> `graph/items/replay.rs` `ItemGraph::replay` | decode item commands, partition legacy, reverse undo/restore walk, active deletions, mirrored v1 reorders (round 123: a second full `V1Replay`), build items, candidates, sort + DAG admission (`dag_reaches`), sort siblings, BFS reachability, item conflicts | O((L + C) * causal walk + P * (V + P)) |
| Edges | `facts.rs` -> `graph/edges/replay.rs` `EdgeState::replay_history`, `replay_ready_operations` | copy pending, reverse walk for undone legacy, forward walk of all edits and commands into `CausalGraph`, reverse walk for cancelled undos, forward apply of all edge ops | O((L + C) log(L + C)) |
| Taxonomy | `facts.rs` -> `graph/taxonomy/replay.rs` `from_legacy_lift`, `apply_history_commands`, `recompute_graphs`; `cycle.rs` `ResolvedGraph::resolve` | seed, recompute, walk all commands. **Quadratic:** every type-extension or tag-parentage change calls `recompute_graphs()` (all A plus a full resolve), though `apply_taxonomy` never reads those graphs | O(C + H * (A + graph)) |
| Fields + facts | `facts.rs` `replay_fields`, `collect_fact_changes`; `rebuild.rs` | `FieldStore::from_legacy_lift`, all field commands, then builds the whole `Vec<FactChange>` and calls `begin_staging`. **Quadratic:** per item, `field_reads` scans all assignments, bindings and entries, then per field `effective_types` and `entries_for` again | O(C + N * (A + B + F)) |
| `StagingFacts` | `rebuild.rs` -> `generations.rs` -> `reference.rs` / `sqlite.rs` | already chunked by `batch_size`. SQLite: O(batch) per step. **Reference backend:** `ReferenceProjection::apply_delta` clones the whole state per batch, O(facts staged so far) per step | |

Other single-step boundaries, noted so the plan does not over-promise: `PinJournal` imports the
checkpoint snapshot in one Loro call; `LoadingUpdates` sorts edit page addresses;
`read_graph_command_entries` reads and sorts the unpaged `brain-graph-commands-v1` map in one step;
`Activating` runs SQLite `quick_check(1)` and `wal_checkpoint(TRUNCATE)` at once.

## 2. Design

### 2.1 Shared stepper contract

Each stage is a stepper with `fn step(&mut self, budget: usize, cancel: &CancelHandle) ->
Result<StepStatus<T>, E>` (see the coordinator decisions for `StepStatus` and cancel). It does at
most `budget` units, checks `cancel` at the start of each chunk and inside inner loops (a cancel
stops after at most one unit), and keeps `Option<Key>` cursors over `BTreeMap::range((Excluded(last),
Unbounded))` (or `.rev()` for reverse passes). All key types (`OpId`, `GraphOpId`, `OperationId`,
`NodeId`, `PlacementId`, `EdgeId`, `TypeId`, `TagId`, `RelationId`, `FieldId`, `EntryId`,
`EditionKey`) are `Copy + Ord`, so cursors need no cloned key vectors and no unsafe. The existing
monolithic functions stay as thin wrappers that run the stepper to completion: one source of truth.

### 2.2 Resumable history validation (`HistoryBuilder`, `publication.rs`)

State between steps: `legacy: BTreeMap<OpId, Edit>`, `commands: BTreeMap<GraphOpId, Command>`,
`stage: Legacy { cursor: Option<OpId> } -> Commands { cursor: Option<GraphOpId> }`, and the
accumulators (library, members, legacy_pending, graph_pending, legacy_tips, tips, clock).
- *Legacy:* up to `budget` entries; updates clock, legacy_pending, legacy_tips, and keeps `tips` in
  lockstep (adding and removing `OperationId::Legacy(id)` alongside), which removes the separate
  copy pass.
- *Commands:* up to `budget` entries; `command.validate()?`, single library (`WrongLibrary`),
  members (`ReusedMember`), graph_pending, tips, clock.
- *Done:* moves the finished `History` out. `History::new` delegates to it.

### 2.3 Cursor-driven domain replay

**A. v1 Snapshot and LegacyLift (`model.rs`, `model/legacy.rs`).** `SnapshotStepper` borrows
`&History` (`legacy`, `legacy_pending`), skipping `Model::insert` cloning and the duplicate pending
pass. Sub-stage 1, *UndoRestore* (reverse cursor): ready edits in reverse, filling undone, restored
and deletions (a `Change::Delete` at id is active iff not undone and not restored, already final when
the reverse walk reaches id because any Undo or Restore of it has a higher clock); extends
`view.hidden`. Sub-stage 2, *Apply* (forward cursor): applies up to `budget` edits into the
`Snapshot` with exactly `Model::snapshot`'s blocked check and content logic (a helper
`depends_on_legacy(&history.legacy, op, dep)` replaces `Model::depends_on` without cloning).
`LegacyLiftStepper` borrows `&Snapshot`: *Order* (placements), *NodesPass1* (items, edges, queries,
tag set), *Tags* (tags, companion types, fields), *NodesPass2* (assignments, entries, diagnostics).
`Snapshot::lift_legacy` delegates to it.

**B. Items (`ItemReplayStepper`, `graph/items/replay.rs`).** Sub-stages, each bounded and
cancel-checked: *DecodeCommands* (ready `Domain::Items` subchanges, canonical overridden placements);
*PartitionLegacy* (applicable legacy, canonical members by command, pending items);
*ResolveUndoRestore* (reverse merge over legacy and commands by `OperationId`: undone, undone_by,
restored v1 deletions, restored item deletions, restored placement removals); *ActiveDeletions*;
*DetectMirroredReorders* (round 123: *GoBackUndoRestore*, *MinimalReorders*, *TranslatedEdits*,
skipped when there are no minimal reorders); *ReplayV1* (forward over applicable legacy into
`V1Replay` and text edits per item); *TranslateGoBack* (round 123, skipped when nothing is translated:
*PrepNonTranslated*, *PrepCommands*, *PrepDeletions*, *ReplayGoBack*); *CollectCandidates*;
*BuildItems*; *PartitionPlacements* (maximal candidates, latest known position, removals, deletion
conflicts, eligible candidates); *AdmitPlacements* (sort once on entry, descending `(OperationId,
PlacementId)`, then step an index through DAG admission with `dag_reaches`, recording CompetingMove,
Cycle, DeletedParent, MissingParent); *Finalize* (*BuildPlacements*, *SortChildren*,
*SortItemPlacements*, *ReachabilityBfs* with a `VecDeque` queue, *UnfiledRoots*, *ItemConflicts*,
then sort conflicts and return the `ItemGraph`). `ItemGraph::replay` delegates to it and keeps the
`FULL_REPLAYS` counter.

**C. Edges (`EdgeReplayStepper`, `graph/edges/replay.rs`).** *CopyPending* (chunked),
*ScanUndoneLegacy* (reverse), *ScanLegacy* (forward: causal graph, legacy actions), *ScanCommands*
(forward: causal graph, decode `Domain::Edges` into graph actions, undo ops), *ScanCancelledUndos*
(reverse), *ApplyOps* (forward over merged legacy and graph action keys, including Undo inversion).

**D. Taxonomy (`TaxonomyReplayStepper`, `graph/taxonomy/replay.rs` and `cycle.rs`).** *SeedLegacy*
(tags, companion types, assignments; no recompute yet); *ApplyCommands* (ready `Domain::Taxonomy`
subchanges through `apply_taxonomy_without_recompute`, identical to `apply_taxonomy` minus
`recompute_graphs()`: since `apply_taxonomy` never reads the type or tag graph, deferring resolution
to the end is semantically identical; prove it with a test); *CollectGraphCandidates* (one walk of
assignments); *ResolveTypeGraph* and *ResolveTagGraph* through a new `ResolvedGraphStepper<N>` in
`cycle.rs` that sorts candidates once on entry and then admits up to `budget` per step (cycle checks
with `find_parent_path`, recording `CycleConflict`).

**E. Fields (`FieldReplayStepper`, `graph/fields/store.rs`).** *SeedLegacy* (items, fields, entries,
queries, definition history); *ApplyCommands* (ready `Domain::Fields` subchanges, field and entry
ids, `apply_command`); *BuildFactIndexes* (bounded, read-only: `direct_types_by_item`,
`bindings_by_owner`, `entries_by_item`), which bring per-item field reads during fact emission down
to O(direct types + relevant fields) without changing any `FieldStore` or `TaxonomyState` semantics.

### 2.4 Streaming fact emission (`FactEmitter`, `rebuild/facts.rs`)

Remove `collect_fact_changes(&domains) -> Vec<FactChange>`. `State::StagingFacts` owns
`domains: Box<ReplayedDomains>` (`Option` fields, each dropped as soon as its facts are emitted, to
lower peak memory on 4 GB machines), `emitter: FactEmitter`, `staged: StagedGeneration<B>`,
`facts_staged`. `FactEmitter` emits in exactly today's order: Items, Placements, Edges (drops edges),
Types, Tags, Assignments (with the withheld set), Fields, ItemFieldReads (with emitted bindings; uses
the indexes), Entries (drops taxonomy), Editions, Cards (drops items), Reviews (drops snapshot),
SavedQueries (drops fields), Done. A `pending: VecDeque<FactChange>` holds overflow when one item
emits more facts than the batch has room for; it drains first on the next step, so every batch has
at most `batch_size` facts and the concatenated stream is identical for every `batch_size >= 1`.
Each step: check space, take the next batch, apply it as a `Delta` (the last one targets the final
revision), count, check space again; when done, drop domains and emitter and go to
`CheckingCatchUp`.

`ReferenceProjection` staging: the private staging projection has no readers until it is finalized,
so add `pub(crate) fn apply_staging_delta(&mut self, delta: &Delta)` (in place, after validation)
for `ReferenceBackend::apply_staging_batch`, and keep copy-on-write for the public `apply_delta`.

### 2.5 State machine and honest `units_processed`

The public `RebuildPhase` stays as it is. `ReplayingDomains` becomes `State::BuildingHistory` then
`State::ReplayingDomain`. On every `StepOutcome::Progressed(p)`, `p.units_processed <= batch_size`,
and in `BuildingHistory`, `ReplayingDomain` and `StagingFacts` it is the real count of edits,
commands, nodes, placements, candidates, edges, assignments or facts processed, never a fake 1.

### 2.6 What a cancel leaves behind

Before `StagingFacts`: no staging file exists yet; the rebuild ends with `Cancelled`, `staging/` is
empty, `ACTIVE`, `generations/` and the journal are untouched, and `writer.lock` was never taken.
During `StagingFacts`, `CheckingCatchUp` or `Activating`: `staged.discard()` (with
`StagedGeneration::drop` as a second net) removes the staging file and its `-wal`/`-shm` sidecars;
`ACTIVE` never changes, nothing staged is ever activated, open readers keep the prior generation, and
the journal is unchanged.

## 3. Equivalence

Two layers, for every chunk size in {1, 2, 3, 7, 32, 128, `UNBOUNDED`}.

**Domain equality (rounds 1-3).** `History`, `Snapshot`, `LegacyLift`, `ItemGraph`, `EdgeState`,
`TaxonomyState` and `FieldStore` derive `PartialEq`, so each stepper's output is compared with the
monolithic function's output (taken before the wrapper change, or by a reference copy of the old
code kept in the test module) at every chunk size: history, snapshot and lift, items, edges,
taxonomy (including type and tag cycle conflicts), fields (including indexed versus unindexed field
reads for every item).

**End-to-end (round 4).** The emitted `Vec<FactChange>` at batch sizes 1, 2, 5, 128 equals the
single-shot stream, in order and payload. `BoundedRebuilder` run to completion at 1, 2, 7, 128 on
both `ReferenceBackend` and `SqliteBackend` gives identical `ReadRevision` results on every surface:
`stamp`, `item`, `children`, `connections` (both directions), `effective_types`, `fields`,
`edition`, `due_cards`, `run_query`.

**Fixtures (at every chunk size):** pending edits and commands (missing legacy dependency, missing
graph dependency, a canonical v1 member whose parent command is pending); undone commands (v1 Undo,
Undo of Undo, `PlacementCommand::Undo` of its canonical members, `EdgeCommand::Undo` whole and
edge-filtered, `Change::Restore`, `RestoreItem`, `RestorePlacement`); mirrored v1 reorders (round
123: two- and three-writer histories mixing `move_placement_command` with Mirror and
CompatibilityOnly moves and plain rc35 v1 Create, CreateWithText, Move and Split with `after`
anchors, same order keys and sibling order); deleted targets and conflicts (deleted items with
concurrent text edits, concurrent placements and moves, edges to deleted items, concurrent
type-extension and tag-parentage cycles, retired fields and choices with stored entries); and batch
boundaries (items with several cards and several field bindings, so one item's facts split across
steps at batch sizes 1 and 2).

## 4. Saved format

No saved-format change. Nothing in the journal (`CURRENT`, checkpoints, updates, `brain-edits-v1`,
`brain-edit-pages-v1`, `brain-graph-commands-v1`), no command envelope or subchange payload version,
no `Edit` or `Change` variant, no cache manifest schema or SQLite projection schema, and nothing rc35
("Go back") reads. Avoided on purpose: paging `brain-graph-commands-v1` would need a saved-format
change and the owner's yes; propose it separately only if profiling shows
`read_graph_command_entries` breaks the frame budget.

## 5. Rounds

Every round: `CARGO_TARGET_DIR=/tmp/target`, `CARGO_PROFILE_DEV_DEBUG=0`,
`CARGO_PROFILE_TEST_DEBUG=0`, `-j2`. Off limits always: the lock, sign-in, installer, updater,
anything run as root, `os/scripts/*`, `flake.lock`, CI workflows, new crates, `Cargo.lock`.

1. **History, Snapshot and LegacyLift steppers.** Files: `graph/publication.rs`, `model.rs`,
   `model/legacy.rs`, and their new unit-test files. Tests first:
   `history_builder_matches_new_across_chunk_sizes` (pending edits and commands, canonical and
   mirror members, `WrongLibrary`, `ReusedMember`; equality and `units <= budget`),
   `history_builder_stops_on_cancel_mid_legacy_and_mid_commands`,
   `snapshot_and_lift_steppers_match_monolithic_across_chunk_sizes` (notes, splits, joins,
   deletions, restores, undos including undo of undo, tags, fields, editions, cards, reviews, saved
   queries; cancel mid-stepper).
2. **Items stepper**, including the round-123 Go-back translation. Files: `graph/items/replay.rs`
   and its new unit-test file. Tests first:
   `item_stepper_matches_replay_on_complex_history_all_chunk_sizes`,
   `item_stepper_matches_replay_on_mirrored_v1_reorders_r123`,
   `item_stepper_respects_budget_and_cancels_inside_every_substage`.
3. **Edges, Taxonomy and Fields steppers** and the indexed field-read helper. Files:
   `graph/edges/replay.rs`, `graph/taxonomy/cycle.rs`, `graph/taxonomy/replay.rs`,
   `graph/fields/store.rs`, and their new unit-test files. Tests first:
   `edge_stepper_matches_replay_across_chunk_sizes`,
   `taxonomy_stepper_matches_replay_and_withholds_same_cycles` (also deferred versus eager
   recompute), `field_stepper_and_indexed_reads_match_whole_replay`.
4. **Wire it into `BoundedRebuilder`** with the streaming `FactEmitter`, honest `units_processed`,
   dropping finished domains, and the reference staging fix. Files: `graph/projection/rebuild.rs`,
   `rebuild/facts.rs`, `graph/projection/reference.rs`, `tests/graph_rebuild_r113.rs` (see risk 1),
   new `tests/graph_rebuild_r124_e2e.rs`; remove the `#[allow(dead_code)]` on `graph::step`. Tests
   first: `streaming_fact_emitter_matches_whole_collection_for_every_batch_size`,
   `bounded_rebuilder_equivalence_across_batch_sizes_reference_and_sqlite`,
   `cancel_at_every_step_leaves_nothing_staged_and_journal_untouched`,
   `large_library_domain_replay_and_staging_scale_with_batch_size`.

## 6. Risks and open questions

1. `graph_rebuild_r113::domain_replay_takes_several_steps_and_stops_between_them_when_cancelled`
   asserts `units_processed == 1` and `replay_steps == 6` (3-note journal, batch 4). With honest
   counts these become `<= 4` and `>= 6`. Settles in round 4: loosen exactly those two lines, keep
   the mid-replay cancel check, and add a batch-1 assertion that steps grow with the library.
2. Single-step boundaries remain (Loro snapshot import, unpaged graph commands, in-memory candidate
   sorts, SQLite finalize). Settles by timing them on a 10k-item library on HP Stream-class hardware.
3. One `CausalGraph::depends_on` call on a deep multi-writer DAG can walk O(L + C) ancestors even at
   batch 1. Settles by measuring; if needed, an ancestor memo inside the stepper, no rule change.
4. SQLite staging runs `synchronous=FULL`, an fsync per batch on eMMC. Settles by measuring in round
   4; if needed, open the private staging database with `synchronous=OFF` or `NORMAL` and rely on
   `finalize_staging`'s `sync_all` before the atomic `ACTIVE` swap.
5. In-place reference staging is safe only with no readers and a whole-generation discard on any
   mid-batch error. Settles by keeping copy-on-write on the public path and keeping every existing
   projection and rebuild test green.
