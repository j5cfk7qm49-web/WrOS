# WrOS, Neon round 134: resumable rebuild, step 4 of 4: wire the steppers into BoundedRebuilder

Base: branch `rebuild/resumable` of the public repo https://github.com/j5cfk7qm49-web/WrOS at
`5dd79580` or later. Work on a local branch `neon/rebuild-r134`.

## What and why

Review finding 4906658511 says the Brain cache rebuild (`BoundedRebuilder::step`) does not bound its
work: one step can replay a whole domain of the library, and a cancel waits for all of it. Round 124
wrote a four-step plan to fix it. It is saved on `neon/prompts` as `rebuild-plan-r124.md`:
https://github.com/j5cfk7qm49-web/WrOS/blob/neon/prompts/rebuild-plan-r124.md . Read all of it,
including the **coordinator decisions** at the top, which override the plan where they differ.

Steps 1 to 3 are done and on your base. Each one added a resumable stepper and kept the old
function as a wrapper over it:

| Step | Steppers (all `pub(crate)`) | Files |
|---|---|---|
| 1 | `HistoryBuilder`, `SnapshotStepper` (has a `Validate` sub-stage; validation errors must propagate), model snapshot stepper, `LegacyLiftStepper` (has an `Aliases` sub-stage) | `graph/publication.rs`, `model.rs`, `model/legacy.rs` |
| 2 | `ItemReplayStepper` (25 sub-stages, including the round-123 Go-back translation) | `graph/items/replay.rs` |
| 3 | `EdgeReplayStepper` (`new` and `from_ready`), `ResolvedGraphStepper<N>`, `TaxonomyReplayStepper` (including `for_history_commands`), `FieldReplayStepper` with `FieldFactIndexes` and `FieldStore::field_reads_indexed` | `graph/edges/replay.rs`, `graph/taxonomy/cycle.rs`, `graph/taxonomy/replay.rs`, `graph/fields/store.rs` |

The steppers are lifetime-free: they own their state and borrow their inputs on each `step()`
call. Read each one's constructor and `step` signature on your base before wiring it. The plan was
written against an older commit, so check every file, function and line it names, and say in the
report where the code differs and what you did.

This round builds **step 4** (plan section 5, item 4, with the design in sections 2.4, 2.5 and 2.6):
`BoundedRebuilder` drives the steppers, a streaming `FactEmitter` replaces
`collect_fact_changes`, `units_processed` becomes honest, finished domains are dropped, and the
reference backend gets in-place staging.

## What done looks like

- Every `BoundedRebuilder::step(batch_size)` does at most about `batch_size` units of work in every
  phase, and `p.units_processed <= batch_size` on every `StepOutcome::Progressed(p)`. In
  `BuildingHistory`, `ReplayingDomain` and `StagingFacts` it is the real count of work done, never
  a fake 1.
- A cancel (the rebuild's `CancelHandle`) stops within one unit inside any stepper. The rebuilder
  turns it into `RebuildError::Cancelled` between steps. What a cancel leaves behind is exactly plan
  section 2.6: before staging, nothing staged and `writer.lock` never taken; during or after
  staging, the staging file and its `-wal`/`-shm` sidecars are removed, `ACTIVE` never changes and
  the journal is unchanged.
- The `FactEmitter` emits in exactly today's order (section 2.4), and the concatenated stream is
  identical for every `batch_size >= 1`. Before you remove `collect_fact_changes`, copy its current
  body into a test module as an unchanged test-only reference and compare against it.
- `ReferenceProjection` gets `pub(crate) fn apply_staging_delta(&mut self, delta: &Delta)` for
  staging only. The public `apply_delta` keeps copy-on-write.
- Remove the temporary attributes the earlier steps left, once their items are used:
  `#[allow(dead_code)]` on `pub(crate) mod step;` in `graph/mod.rs`; `#[allow(unused_imports)]` on
  the stepper re-exports in `graph/items.rs`, `graph/edges.rs` and `graph/taxonomy.rs`; and the
  `#[allow(dead_code)]` marks in `graph/taxonomy/replay.rs` and `graph/fields/store.rs`. If one is
  still needed, say why. Delete anything that stays unused rather than keeping the allow.
- Every existing test passes unchanged, with one exception the plan settles (section 6, risk 1): in
  `tests/graph_rebuild_r113.rs`, loosen only `units_processed == 1` to `<= 4` and
  `replay_steps == 6` to `>= 6` in
  `domain_replay_takes_several_steps_and_stops_between_them_when_cancelled`. Keep its mid-replay
  cancel check, and add a batch-1 assertion that steps grow with the library.

## Tests first

Write these before the wiring and show they fail; keep the failing output in the report:

- `streaming_fact_emitter_matches_whole_collection_for_every_batch_size` (batch sizes 1, 2, 5, 128;
  include items with several cards and several field bindings so one item's facts split across
  steps at batch sizes 1 and 2).
- `bounded_rebuilder_equivalence_across_batch_sizes_reference_and_sqlite`: run to completion at 1,
  2, 7 and 128 on both `ReferenceBackend` and `SqliteBackend`, and compare every `ReadRevision`
  surface with a single-shot run: `stamp`, `item`, `children`, `connections` (both directions),
  `effective_types`, `fields`, `edition`, `due_cards`, `run_query`. Use the plan's section 3
  fixtures.
- `cancel_at_every_step_leaves_nothing_staged_and_journal_untouched`: cancel at every step index in
  turn, on both backends, and check section 2.6 each time.
- `large_library_domain_replay_and_staging_scale_with_batch_size`: a library big enough that steps
  grow with it, and every step's units stay `<= batch_size`. Keep it under about 30 seconds in a
  debug build.

These go in a new `crates/grimoire-brain/tests/graph_rebuild_r124_e2e.rs`, because they use the
public rebuilder. Unit tests for private pieces go in a `#[cfg(test)] mod r124_tests;` file beside
the module.

## Your files

`crates/grimoire-brain/src/graph/projection/rebuild.rs`, `rebuild/facts.rs` (and any new file under
`graph/projection/rebuild/`), `graph/projection/reference.rs`, `tests/graph_rebuild_r113.rs` (the two
lines above only), the new `tests/graph_rebuild_r124_e2e.rs`, and for the attribute clean-up only:
`graph/mod.rs`, `graph/items.rs`, `graph/edges.rs`, `graph/taxonomy.rs`,
`graph/taxonomy/replay.rs`, `graph/fields/store.rs`. Do not change the steppers' logic. If one needs
a fix or a new accessor, keep it as small as you can and list it with the reason. If the build truly
needs another file, list it with the reason. No help page changes: nothing a writer sees changes.

## Measure, do not change

Plan section 6, risks 2, 3 and 4: time the remaining single-step boundaries (Loro snapshot import,
unpaged graph commands, in-memory candidate sorts, SQLite finalize) and the SQLite fsync per staging
batch on the largest library your sandbox can build. Report the numbers. Do not change SQLite
`synchronous` or add an ancestor memo in this round; the coordinator decides from your numbers.

## Rules that always hold

- No saved-format change of any kind (plan section 4). If you find you need one, stop and explain.
- Do not relax or delete existing tests, apart from the two r113 lines above.
- Off limits always: the lock screen, sign-in, installer, updater, anything run as root,
  `os/scripts/*`, `flake.lock`, CI workflows, new crates, `Cargo.lock`.

## Checks

`cargo fmt --all --check`; `cargo clippy -p grimoire-brain --all-targets -- -D warnings` and the same
with `--features runtime`; `cargo test -p grimoire-brain --lib r124`; `cargo test -p grimoire-brain
--test graph_rebuild_r124_e2e` with and without `--features runtime`; every rebuild and projection
integration test (`ls crates/grimoire-brain/tests | grep -E 'rebuild|projection'`); then the whole
crate, `cargo test -p grimoire-brain` and `cargo test -p grimoire-brain --features runtime`.

`NEON_REPORT.md` opens with a table: each phase and stepper the rebuilder drives, what one step
bounds, each test, what it proves, and whether it passes. Then where the code differed from the
plan, then the measurements, then every check result.

## Disk and delivery

Sandboxes have small disks. Shallow-clone only the branch you need (`git clone --depth 50 -b
rebuild/resumable`). Use `CARGO_TARGET_DIR=/tmp/target`, `CARGO_PROFILE_DEV_DEBUG=0`,
`CARGO_PROFILE_TEST_DEBUG=0`, build with `-j2`. If `/tmp` is short, set `TMPDIR=/dev/shm` for tests,
and remove build output between check groups. Run the crate's integration tests one target at a
time if the disk is tight.

You are read-only on GitHub: do not push, comment or open PRs. Commit locally on `neon/rebuild-r134`
in small commits that each keep the build green. Then make `WrOS-Neon-result-r134.zip` holding
`NEON_REPORT.md` and the output of `git format-patch rebuild/resumable..HEAD` (one file per commit);
use Python's `zipfile` if `zip` is missing, without asking. Offer the zip for download. Your final
reply must also hold `NEON_REPORT.md` in full (not the patches). No credentials, and never ask for
any.
