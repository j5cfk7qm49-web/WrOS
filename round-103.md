# WrOS, Neon round 103: Brain session 16, WrOS export, isolated restore and the authority boundary for later sync

New branch `neon/brain-s16` from `sprint/brain-build` (fetch first; it is at `e36a5cc6`). Deliver a zip
named `WrOS-Neon-result-r103`. If the zip command is missing, package with Python's zipfile.

## Disk and sandbox (read first)

Sandboxes have small disks. Shallow-clone only `sprint/brain-build` (`git clone --depth 1 --branch
sprint/brain-build`), set `CARGO_PROFILE_DEV_DEBUG=0` and `CARGO_PROFILE_TEST_DEBUG=0`, build with
`-j2`, and test only `-p grimoire-brain`. Clean `target/debug/incremental` if space runs low; check
`df -h` before big builds. Run test targets one at a time if the disk is tight.

## Context

WrOS is in a development sprint: build the features, fix only major functional problems. The owner
approved the Brain outliner design: `docs/superpowers/specs/2026-12-11-brain-outliner-design.md` on
your base. Read it, especially "Build order" (your row is session 16) and "Contracts for parallel
sessions", plus `AGENTS.md` and `CLAUDE.md`. Your base already has sessions 1 to 6 and 8 merged and
passing (`crates/grimoire-brain/src/graph/`). **Other Neon rounds build Brain sessions 7, 9, 14, 15 at the
same time from this base**, and the coordinator merges them afterwards. Stay inside your own files.
**Do not change the shared contract types** in other sessions' modules, `graph/publication.rs`, the
v1 format or the envelope. If your session truly needs a contract change, make the smallest additive
change, mark it `// CONTRACT CHANGE (round 103)`, and list it first in your report.

## Your session

Own a new module `graph/bundle.rs` with helpers under `graph/bundle/`, plus `tests/graph_bundle.rs`. You may add the single line `pub mod bundle;` to `graph/mod.rs`. Export a complete, versioned WrOS bundle of a library (IDs, structures, tombstones, causal alternatives, queries, sources, attachment inventory and card history) and restore it into an isolated new location. Restore keeps the library ID and takes a fresh device ID, as the design says. Mark in code and the report where a later sync would draw its authority boundary; build no sync.

Tests must prove: A restored bundle reproduces IDs, structures, tombstones, alternatives, queries, sources and card history. Missing blobs, a bad inventory, an interrupted export and unsupported format versions are each reported, and none of them touches the live library.

Keep outside this branch: the Drive backup service (`os/scripts/wros-backup`), encryption and the recovery phrase (a separate design), the Markdown export (session 15).

This is saved-data code: be exact, and never lose or silently rewrite stored data.

Off limits: the lock, sign-in, installer, updater, anything run as root, `flake.lock`, CI workflows,
new crates. `Cargo.lock` changes only if unavoidable, with the reason. No terminal UI in this round.

## Checks and delivery

`cargo fmt --all`, `cargo clippy -p grimoire-brain --all-targets --locked -- -D warnings`,
`cargo test -p grimoire-brain --locked`. A zip named `WrOS-Neon-result-r103` with `patches/`
(`git format-patch` from `e36a5cc6`), `logs/`, and `NEON_REPORT.md`: what you built, test counts,
every file outside your own that you touched and why, contract changes, and notes for the
integrator. No credentials, nothing pushed.
