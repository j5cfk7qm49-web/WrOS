# WrOS, Neon round 96: Brain session 6, Projection and atomic SQLite deltas

New branch `neon/brain-s6` from `neon/base-brain` (fetch first; it is at `49e6846e`). Deliver a zip
named `WrOS-Neon-result-r96`.

## Disk and sandbox (read first)

Sandboxes have small disks. Shallow-clone only `neon/base-brain` (`git clone --depth 1 --branch
neon/base-brain`), set `CARGO_PROFILE_DEV_DEBUG=0` and `CARGO_PROFILE_TEST_DEBUG=0`, build with
`-j2`, and test only `-p grimoire-brain` (plus `-p grimoire-tui` only if you touch it). Clean
`target/debug/incremental` if space runs low; check `df -h` before big builds.

## Context

WrOS is in a development sprint: build the features, fix only major functional problems. The owner
approved the Brain outliner design: `docs/superpowers/specs/2026-12-11-brain-outliner-design.md` on
your base. Read it, especially its appendix "Contracts for parallel sessions", plus `AGENTS.md` and
`CLAUDE.md`. Session 1 and the shared contracts are on your base (`crates/grimoire-brain/src/graph/`).
**Five other Neon rounds build Brain sessions 2, 3, 4, 5, 6 and 8 at the same time from this base**,
and Codex merges them afterwards. Stay inside your own files. **Do not change the shared contract
types** in other sessions' modules, `graph/mod.rs`, `graph/publication.rs`, the v1 format or the
envelope; if your session truly needs a contract change, make the smallest additive change, mark it
`// CONTRACT CHANGE (round 96)`, and list it first in your report.

## Your session (the integrator's brief)

Own `graph/projection.rs`, `graph/conformance.rs`, `graph/projection/sqlite.rs` and SQLite helpers, plus `tests/graph_projection.rs`. Implement pinned domain reads, opaque scoped cursors and one SQLite transaction for facts and stamp. Run the supplied fixtures against both models, add independent schema/value and dangling edge cases, and inject an SQLite failure to check rollback. Cover stale revisions, invalid delta keys, ordering, wrong scope and cancellation. Use a distinct graph cache location. Keep the journal, legacy projection, query parser and session 7 activation outside this branch.

Build it as the design's build-order row 6 describes, with the tests named there and above. This
is saved-data code: be exact, and never lose or silently rewrite stored data.

Off limits: the lock, sign-in, installer, updater, anything run as root, `flake.lock`, CI workflows,
new crates. `Cargo.lock` changes only if unavoidable, with the reason.

## Checks and delivery

`cargo fmt --all`, `cargo clippy -p grimoire-brain --all-targets --locked -- -D warnings`,
`cargo test -p grimoire-brain --locked`. A zip named `WrOS-Neon-result-r96` with `patches/`
(`git format-patch` from `49e6846e`), `logs/`, and `NEON_REPORT.md`: what you built, test counts,
every file outside your own that you touched and why, contract changes, and notes for the
integrator. No credentials, nothing pushed.
