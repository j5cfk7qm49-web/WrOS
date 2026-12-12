# WrOS, Neon round 101: Brain session 14, Study adapter and card capture

New branch `neon/brain-s14` from `sprint/brain-build` (fetch first; it is at `e36a5cc6`). Deliver a zip
named `WrOS-Neon-result-r101`. If the zip command is missing, package with Python's zipfile.

## Disk and sandbox (read first)

Sandboxes have small disks. Shallow-clone only `sprint/brain-build` (`git clone --depth 1 --branch
sprint/brain-build`), set `CARGO_PROFILE_DEV_DEBUG=0` and `CARGO_PROFILE_TEST_DEBUG=0`, build with
`-j2`, and test only `-p grimoire-brain`. Clean `target/debug/incremental` if space runs low; check
`df -h` before big builds. Run test targets one at a time if the disk is tight.

## Context

WrOS is in a development sprint: build the features, fix only major functional problems. The owner
approved the Brain outliner design: `docs/superpowers/specs/2026-12-11-brain-outliner-design.md` on
your base. Read it, especially "Build order" (your row is session 14) and "Contracts for parallel
sessions", plus `AGENTS.md` and `CLAUDE.md`. Your base already has sessions 1 to 6 and 8 merged and
passing (`crates/grimoire-brain/src/graph/`). **Other Neon rounds build Brain sessions 7, 9, 15, 16 at the
same time from this base**, and the coordinator merges them afterwards. Stay inside your own files.
**Do not change the shared contract types** in other sessions' modules, `graph/publication.rs`, the
v1 format or the envelope. If your session truly needs a contract change, make the smallest additive
change, mark it `// CONTRACT CHANGE (round 101)`, and list it first in your report.

## Your session

Own a new module `graph/study.rs` with helpers under `graph/study/`, plus `tests/graph_study.rs`. You may add the single line `pub mod study;` to `graph/mod.rs`. Adapt the existing Review cards (`review.rs`, `review_projection.rs`, read them, change them only with a small forwarding hook if unavoidable) to graph items: a card belongs to an item identity, not to a placement or a query row.

Tests must prove: Multiple placements or joined queries never duplicate due cards. Child answers and card identities survive edits, old grades replay, and deleted or conflicted cards keep their events.

Keep outside this branch: the Review scheduler itself, the placement replay (session 2), the query runner.

This is saved-data code: be exact, and never lose or silently rewrite stored data.

Off limits: the lock, sign-in, installer, updater, anything run as root, `flake.lock`, CI workflows,
new crates. `Cargo.lock` changes only if unavoidable, with the reason. No terminal UI in this round.

## Checks and delivery

`cargo fmt --all`, `cargo clippy -p grimoire-brain --all-targets --locked -- -D warnings`,
`cargo test -p grimoire-brain --locked`. A zip named `WrOS-Neon-result-r101` with `patches/`
(`git format-patch` from `e36a5cc6`), `logs/`, and `NEON_REPORT.md`: what you built, test counts,
every file outside your own that you touched and why, contract changes, and notes for the
integrator. No credentials, nothing pushed.
