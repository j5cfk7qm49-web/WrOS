# WrOS, Neon round 139: resumable rebuild, last two Majors (PR #255)

Base: branch `rebuild/resumable` of the public repo https://github.com/j5cfk7qm49-web/WrOS at
`5c9a2063` or later. Work on a local branch `neon/rebuild-r139`.

## What and why

Round 137 made the move comparison in `ItemReplayStepper`'s `PartitionPlacements` sub-stage
resumable (`MaximalSearchState`, one unit per `causal.depends_on`). CodeRabbit found two more places
in that same sub-stage where one `step()` can still do unbounded work before it checks cancel.
Fix exactly these two, in `crates/grimoire-brain/src/graph/items/replay.rs`. The replay result,
the conflict list and its order must stay exactly what they are today: keep every existing test and
the verbatim reference copies green.

### A. Same-origin pairs are skipped without charge (threads 4946784861 and 4946691287)

In the `MaximalSearchState` inner loop, `if op_j == op_i { search.j += 1; continue; }` runs before
the budget/cancel check and is never charged. One command may hold many moves of one placement
(`Command::validate` allows it; see `crates/grimoire-brain/src/loro_store/graph.rs` near lines
152-182), so all candidates can share one operation ID, and the search then scans n^2 pairs in one
step while charging one unit.

Fix: do the budget/cancel check and charge one unit for every pair inspected, including
same-origin pairs, before the equality branch. Same-origin candidates still never dominate each
other, so the survivors are unchanged.

Test (fails first on the base): `item_stepper_charges_same_origin_moves_in_one_command`: one
command that places an item and then moves that same placement a few hundred times. At budgets 1,
2 and 7, every step reports `units <= budget`, the placement's search spans many steps, and the
final `ItemGraph` equals `replay_reference`. Also cancel after one charged unit inside that search,
assert the call returns before the next unit, and resume to the same graph.

### B. Conflict collection after the search is unbounded (thread 4946784895)

`finish_partition_placement` (around lines 3184-3245 on the base) loops over every maximal
candidate times every active removal (or the undone creation), and separately every candidate times
every active item deletion, pushing `PlacementConflict`s with a `causal.depends_on` check per pair,
all inside the unit that finished the search. 1,000 concurrent moves against 1,000 removals means a
million checks in one step.

Fix: make that collection resumable too. Keep a cursor (which phase: removals or deletions, which
candidate, which removal or deletion) in the stepper state across `step()` calls, charge one unit
per pair before evaluating it, check cancel, and yield when the budget runs out. Keep the current
branch precedence (removals or undone creation first, and the `continue` that skips the deletion
branch when the placement was explicitly removed) and the exact order conflicts are pushed in. Do
the same for any other per-candidate loop left in `finish_partition_placement`.

Tests (fail first on the base where they can):
- `item_stepper_bounds_removal_conflict_collection`: one placement with ~150 concurrent moves and
  ~150 concurrent removals that each saw only its creation. At budgets 1, 2 and 7 every step has
  `units <= budget`, the collection spans many steps, and the final `ItemGraph`, including the
  placement conflicts in order, equals `replay_reference`.
- `item_stepper_bounds_deletion_conflict_collection`: the same for concurrent moves against
  concurrent item deletions.
- `item_stepper_cancels_inside_conflict_collection_and_resumes`: cancel after one charged unit
  inside the collection, return before the next unit, resume to the same graph.

Report how many units and steps the 150 x 150 case takes and the wall time of the largest single
step at batch 128.

## Out of scope

The Minor in thread 4946784880 (a single `depends_on` walk is not itself resumable) is deferred to
a later bug sweep. Do not change `CausalGraph::depends_on`.

## Your files

`crates/grimoire-brain/src/graph/items/replay.rs` and
`crates/grimoire-brain/src/graph/items/replay/r124_tests.rs`. If the build truly needs another file,
list it with the reason.

## Rules that always hold

- No saved-format change of any kind. No help changes: nothing a writer sees changes.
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
the base, passes now. Then the measurements, then a short ready-to-post reply for each of the three
threads (4946784861, 4946691287, 4946784895), then every check result.

## Disk and delivery

Shallow-clone only the branch you need (`git clone --depth 50 -b rebuild/resumable`). Use
`CARGO_TARGET_DIR=/tmp/target`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`, build with
`-j2`. If `/tmp` is short, set `TMPDIR=/dev/shm` for tests, and remove build output between check
groups.

You are read-only on GitHub: do not push, comment or open PRs. Commit locally on
`neon/rebuild-r139` in small commits that each keep the build green. Then make
`WrOS-Neon-result-r139.zip` holding `NEON_REPORT.md` and the output of
`git format-patch rebuild/resumable..HEAD` (one file per commit); use Python's `zipfile` if `zip` is
missing, without asking. Put `NEON_REPORT.md` inside the zip as well as in your reply. Offer the zip
for download. No credentials, and never ask for any.
