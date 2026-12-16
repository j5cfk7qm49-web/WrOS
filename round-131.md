# WrOS, Neon round 131: resumable rebuild, step 1 of 4: History, Snapshot and LegacyLift steppers

Base: branch `rebuild/resumable` of the public repo https://github.com/j5cfk7qm49-web/WrOS (cut from
`development`; it adds `crates/grimoire-brain/src/graph/step.rs`). Work on a local branch
`neon/rebuild-r131`.

## What and why

Review finding 4906658511 says the Brain cache rebuild (`BoundedRebuilder::step`) does not bound its
work: one step can replay a whole domain of the library, and a cancel waits for all of it. Round 124
wrote a plan to fix it in four steps. It is saved on `neon/prompts` as `rebuild-plan-r124.md`:
https://github.com/j5cfk7qm49-web/WrOS/blob/neon/prompts/rebuild-plan-r124.md . Read all of it,
including the **coordinator decisions** at the top, which override the plan where they differ. This
round builds **step 1** (section 5, item 1, with the design in section 2). Steps 1, 2 and 3
run at the same time in other chats on other files; step 4 wires them into the rebuilder later.

The plan was written against an older commit. Before you rely on any file, function or line it
names, check it against your base, and say in the report where the code differs from the plan and
what you did about it.

## What done looks like

- Each stepper follows the shared contract in `graph/step.rs`: at most `budget` units per call,
  `Option<Key>` cursors, a cancel check inside inner loops that stops early with
  `Ok(StepStatus::More { units })`, no new error variants for a cancel.
- Each monolithic function keeps its exact signature and becomes a thin wrapper:
  `run_to_completion(UNBOUNDED, &CancelHandle::default(), |b, c| stepper.step(b, c))`. No caller
  outside your files changes.
- **Equivalence is proved against the old code, not against the wrapper.** Before changing a
  function, copy its current body into your test module as a test-only reference (for example
  `fn replay_reference(..)`), unchanged. The equivalence tests compare the stepper's result with
  that reference at chunk sizes 1, 2, 3, 7, 32, 128 and `UNBOUNDED`, on the fixtures the plan lists
  for your step (section 3). Also assert `units <= budget` on every step, and that a cancel at
  several points inside every sub-stage stops within one unit and can resume to the same result.
- Every existing test still passes unchanged.

## Your files

`crates/grimoire-brain/src/graph/publication.rs`, `crates/grimoire-brain/src/model.rs`, `crates/grimoire-brain/src/model/legacy.rs`, and their new unit-test files (for example `src/graph/publication/r124_tests.rs`, `src/model/r124_tests.rs`). Do not touch `graph/items/`, `graph/edges/`, `graph/taxonomy/`, `graph/fields/` and `graph/projection/`: other steps own them. If the build truly needs
another file, list it with the reason. No help page changes: nothing a writer sees changes.

## Rules that always hold

- No saved-format change of any kind (plan section 4). If you find you need one, stop and explain.
- Write the budget and cancel tests first and show they fail (they cannot pass before the stepper
  exists); keep the failing output in the report. Write the equivalence tests against the reference
  copy before you change the code, and keep them green at every commit.
- Do not relax or delete existing tests.
- Off limits always: the lock screen, sign-in, installer, updater, anything run as root,
  `os/scripts/*`, `flake.lock`, CI workflows, new crates, `Cargo.lock`.

## Checks

`cargo fmt --all --check`; `cargo clippy -p grimoire-brain --all-targets -- -D warnings` and the same
with `--features runtime`; `cargo test -p grimoire-brain --lib r124` and `cargo test -p grimoire-brain --test graph_publication --test graph_publication_r112 --test graph_publication_r123 --test model` (run `ls crates/grimoire-brain/tests` and use the test files that exist for publication and the model); then the whole crate, `cargo test -p grimoire-brain` and
`cargo test -p grimoire-brain --features runtime`.

`NEON_REPORT.md` opens with a table: each stepper and sub-stage, what it bounds, each test, what it
proves, and whether it passes. Then where the code differed from the plan, then any risk from plan
section 6 you measured or hit, then every check result.

## Disk and delivery

Sandboxes have small disks. Shallow-clone only the branch you need (`git clone --depth 50 -b
rebuild/resumable`). Use `CARGO_TARGET_DIR=/tmp/target`, `CARGO_PROFILE_DEV_DEBUG=0`,
`CARGO_PROFILE_TEST_DEBUG=0`, build with `-j2`. If `/tmp` is short, set `TMPDIR=/dev/shm` for tests,
and remove build output between check groups.

You are read-only on GitHub: do not push, comment or open PRs. Commit locally on `neon/rebuild-r131`
in small commits that each keep the build green. Then make `WrOS-Neon-result-r131.zip` holding
`NEON_REPORT.md` and the output of `git format-patch rebuild/resumable..HEAD` (one file per commit);
use Python's `zipfile` if `zip` is missing, without asking. Offer the zip for download. Your final
reply must also hold `NEON_REPORT.md` in full (not the patches). No credentials, and never ask for
any.
