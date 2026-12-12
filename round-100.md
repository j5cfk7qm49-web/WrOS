# WrOS, Neon round 100: Brain session 9, Recursive compilation, rule runner and cooperative limits

New branch `neon/brain-s9` from `sprint/brain-build` (fetch first; it is at `e36a5cc6`). Deliver a zip
named `WrOS-Neon-result-r100`. If the zip command is missing, package with Python's zipfile.

## Disk and sandbox (read first)

Sandboxes have small disks. Shallow-clone only `sprint/brain-build` (`git clone --depth 1 --branch
sprint/brain-build`), set `CARGO_PROFILE_DEV_DEBUG=0` and `CARGO_PROFILE_TEST_DEBUG=0`, build with
`-j2`, and test only `-p grimoire-brain`. Clean `target/debug/incremental` if space runs low; check
`df -h` before big builds. Run test targets one at a time if the disk is tight.

## Context

WrOS is in a development sprint: build the features, fix only major functional problems. The owner
approved the Brain outliner design: `docs/superpowers/specs/2026-12-11-brain-outliner-design.md` on
your base. Read it, especially "Build order" (your row is session 9) and "Contracts for parallel
sessions", plus `AGENTS.md` and `CLAUDE.md`. Your base already has sessions 1 to 6 and 8 merged and
passing (`crates/grimoire-brain/src/graph/`). **Other Neon rounds build Brain sessions 7, 14, 15, 16 at the
same time from this base**, and the coordinator merges them afterwards. Stay inside your own files.
**Do not change the shared contract types** in other sessions' modules, `graph/publication.rs`, the
v1 format or the envelope. If your session truly needs a contract change, make the smallest additive
change, mark it `// CONTRACT CHANGE (round 100)`, and list it first in your report.

## Your session

Own `graph/query/rules.rs`, `graph/query/runner.rs` and their helpers, plus `tests/graph_rules.rs`. Take the checked AST from session 8 (`graph/query.rs`, `query/check.rs`, `query/sql.rs`) and the pinned read from session 6, and add recursive rule compilation and a fixed-point runner with cooperative limits: deadlines, cancellation, temp-space budgets and row caps. A run is either complete or explicitly incomplete; it never publishes partial results as authoritative.

Tests must prove: Inference, positive cycles, mutually recursive and multi-call rules agree with the reference model. Invalid or unsafe negation is rejected. Deadlines, dense traversals, cancellation, temp budgets, row caps and late completions cannot block input or publish authoritative partial results.

Keep outside this branch: the session 8 parser, checker and simple SQL (call them, do not change them), the projection transaction, the durable envelope.

This is saved-data code: be exact, and never lose or silently rewrite stored data.

Off limits: the lock, sign-in, installer, updater, anything run as root, `flake.lock`, CI workflows,
new crates. `Cargo.lock` changes only if unavoidable, with the reason. No terminal UI in this round.

## Checks and delivery

`cargo fmt --all`, `cargo clippy -p grimoire-brain --all-targets --locked -- -D warnings`,
`cargo test -p grimoire-brain --locked`. A zip named `WrOS-Neon-result-r100` with `patches/`
(`git format-patch` from `e36a5cc6`), `logs/`, and `NEON_REPORT.md`: what you built, test counts,
every file outside your own that you touched and why, contract changes, and notes for the
integrator. No credentials, nothing pushed.
