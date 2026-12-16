# WrOS, Neon round 137: resumable rebuild, review fixes (PR #255)

Base: branch `rebuild/resumable` of the public repo https://github.com/j5cfk7qm49-web/WrOS at
`4376d6ae` or later. Work on a local branch `neon/rebuild-r137`.

## What and why

PR #255 makes the Brain cache rebuild bounded and resumable (rounds 131 to 134; the plan is
`rebuild-plan-r124.md` on `neon/prompts`, read its coordinator decisions). CodeRabbit reviewed it and
found one Major and three regressions this PR introduced. Fix exactly these four. Its other
comments (test-strengthening Minors and Trivials) are out of scope. Read the code on your base for
each before changing anything, and keep every existing equivalence test against the verbatim
reference copies green.

### A. Major: the move comparison for one placement is one unbounded unit (thread 4944695182)

In `crates/grimoire-brain/src/graph/items/replay.rs`, `ItemReplayStepper`'s `PartitionPlacements`
sub-stage charges one unit per placement, then calls `maximal_candidates(&causal, candidates)`. That
function compares every candidate with every other through `causal.depends_on`: O(n^2) calls for a
placement with n ready moves, all inside one unit. A long move history for one note therefore delays
cancel even at batch size 1.

Fix: make that search resumable inside the stepper. Charge each `depends_on` comparison (or each
inner-loop step) as a unit against the same budget, check cancel inside the loop, and keep the
search state (which placement, which candidate `i`, which `j`, the survivors so far) across `step()`
calls, so a call stops within one unit and the next call continues exactly where it stopped. The
result must be the same `Vec` in the same order as `maximal_candidates` gives today, and everything
after it in `PartitionPlacements` must see that same result. Keep `maximal_candidates` itself only
if something else still uses it; otherwise move it into the test module as the reference.

Tests (failing first where possible):
- `item_stepper_bounds_move_comparison_for_one_placement`: one placement with a few hundred ready
  moves on chains and concurrent branches. At budget 1, 2 and 7, every step reports
  `units <= budget`, a single placement's comparison spans several steps, and the final `ItemGraph`
  equals `replay_reference`.
- `item_stepper_cancels_inside_move_comparison_and_resumes`: cancel after one charged unit inside
  the comparison, assert the call returns before the next unit, then resume to the same graph.

Report how many units one placement with 1,000 moves now takes, and the wall time of the largest
single step at batch 128 on that fixture.

### B. Regression: deletion search order in the snapshot paths (thread 4944695241)

The old `Model::snapshot` searched active deletions oldest first and stopped at the first that
blocked a split's token owner. Both new snapshot paths in `crates/grimoire-brain/src/model.rs`
collect deletions newest first and search them in that order, so replaying many blocked splits can
scan every unrelated newer deletion each time. Restore the old short-circuit order (for example
`deletions.iter().rev()` in both blocker checks) without changing which splits or joins are
blocked. Compare against `base:crates/grimoire-brain/src/model.rs` (the code before step 1) to be
sure. Test: a fixture with many blocked splits and many unrelated newer deletions, where the
snapshot still equals the reference copy; and a unit count or comparison counter showing the
lookups are back to linear.

### C. Regression: public `History::v1_snapshot` (thread 4944695214)

`History::v1_snapshot` in `crates/grimoire-brain/src/graph/publication.rs` used to rebuild
readiness from the edits on every call. Now it reuses the pending set computed when the `History`
was built. A caller that edits the public `legacy` map of an owned `History` (for example adds a
missing parent) gets a snapshot that still treats the child as pending. Restore the old public
behaviour: the public wrapper recomputes readiness from `self.legacy` (or keeps the `Model` path).
The rebuilder may keep reusing the pending set of the history it just built and owns. Test: build a
`History` with a missing parent, insert the parent into `legacy`, and assert `v1_snapshot` now
includes the child, matching a freshly built `History` with the same edits.

### D. Regression: taxonomy state after a replay error (thread 4944695228)

After `TaxonomyState::apply_history_commands` returns `Err`, the partial state can hold a parent
link that the hierarchy graphs do not show, because the graphs are now recomputed only at the end.
Recompute the graphs before returning the partial state on the error path. Keep the single
deferred recompute on the success path. Test: a history whose second taxonomy command fails; after
the error, the hierarchy queries agree with the assignment table, as they did before step 3.

## Your files

`crates/grimoire-brain/src/graph/items/replay.rs`, `crates/grimoire-brain/src/model.rs`,
`crates/grimoire-brain/src/graph/publication.rs`, `crates/grimoire-brain/src/graph/taxonomy/replay.rs`,
and their `r124_tests.rs` files. If the build truly needs another file, list it with the reason. No
help changes: nothing a writer sees changes.

## Rules that always hold

- No saved-format change of any kind.
- Never relax or delete existing tests; the verbatim reference copies stay unchanged.
- Off limits always: the lock screen, sign-in, installer, updater, anything run as root,
  `os/scripts/*`, `flake.lock`, CI workflows, new crates, `Cargo.lock`.

## Checks

`cargo fmt --all --check` (check only); `cargo clippy -p grimoire-brain --all-targets -- -D warnings`
and the same with `--features runtime`; `cargo test -p grimoire-brain --lib r124`;
`cargo test -p grimoire-brain --test graph_rebuild_r124_e2e` with and without `--features runtime`;
then the whole crate, `cargo test -p grimoire-brain` and `cargo test -p grimoire-brain --features
runtime` (one target at a time if disk is tight).

`NEON_REPORT.md` opens with a table: thread, verdict, fix, tests, what each proves, failed first on
the base, passes now. Then the A measurements, then a short ready-to-post reply for each thread,
then every check result.

## Disk and delivery

Shallow-clone only the branch you need (`git clone --depth 50 -b rebuild/resumable`). Use
`CARGO_TARGET_DIR=/tmp/target`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`, build with
`-j2`. If `/tmp` is short, set `TMPDIR=/dev/shm` for tests, and remove build output between check
groups.

You are read-only on GitHub: do not push, comment or open PRs. Commit locally on
`neon/rebuild-r137` in small commits that each keep the build green. Then make
`WrOS-Neon-result-r137.zip` holding `NEON_REPORT.md` and the output of
`git format-patch rebuild/resumable..HEAD` (one file per commit); use Python's `zipfile` if `zip` is
missing, without asking. Put `NEON_REPORT.md` inside the zip as well as in your reply. Offer the zip
for download. No credentials, and never ask for any.
