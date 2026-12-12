# WrOS, Neon round 109: Brain v1 mirror order and the bounded path for graph commands

New branch `neon/brain-bounded-r109` from `neon/brain-s10-r107` (fetch first; it is at `f8fef7f`).
Push that branch when done; open no PR and merge nothing (the coordinator assembles). Put the report
in `neon-r109/NEON_REPORT.md` with `logs/`.

## Context

WrOS is in the RC36 development sprint. Read `AGENTS.md`, `CLAUDE.md` and the approved design
`docs/superpowers/specs/2026-12-11-brain-outliner-design.md`: "What Loro keeps", "Placement and
deletion", "Today's notes and Go back", "One Rust interface", and the session 2 and 7 rows of
"Build order" and "Contracts for parallel sessions". Session 10 (round 107) made the terminal
Outline publish graph commands through `PagedBrain` (`crates/grimoire-brain/src/bounded_store/placements.rs`).
Its builder found two problems; you fix both.

Two other workers run at the same time: round 108 owns the new `bounded_store/connections.rs`,
`schema.rs`, `queries.rs` and the Outline connection UI; round 110 owns the EPUB reader files.

## The findings

1. **Go back sees the wrong order.** In v1, `after: None` appends; in the graph it means first.
   Session 2's `v1_place_for` (`crates/grimoire-brain/src/graph/items/commands.rs`) maps a graph
   "first" to v1 `None`, so the previous release reads an item placed first as last. Make the v1
   mirror member place it first in v1 terms, for create, place existing, move and restore. Parents
   and membership already agree. Check the claim against the code first.
2. **Each graph command costs a full rebuild.** Every publish forces a full SQLite view rebuild
   and a full-history replay (cached per projection stamp in `placements.rs`). Route graph reads
   and post-publish refresh through session 7's bounded replay and generation activation
   (`graph/projection/rebuild*.rs`) so a command applies its delta, a cold rebuild keeps the input
   loop responsive, and cache loss, concurrent rebuild and save, restart and low space leave the
   journal intact.

## Your files

`crates/grimoire-brain/src/graph/items/commands.rs`, `graph/items/replay.rs`,
`graph/projection/rebuild.rs` and `graph/projection/rebuild/*`, `bounded_store/placements.rs` (its
replay cache and refresh only, not its public API), `tests/graph_items.rs`, `tests/graph_outline.rs`,
`tests/graph_rebuild.rs`, `tests/graph_publication.rs` if the Go back round trip lives there.

## Tests

Red then green: an item placed first through the graph is first when the actual v1 reader opens,
edits and checkpoints the library; move and restore to first agree too; a graph command after a
large history publishes without a full rebuild (count rebuilds or replayed operations); cache
loss, a concurrent rebuild with a save, a restart mid-rebuild and a low-space failure each leave
the journal intact and the outline readable.

Off limits: the lock, sign-in, installer, updater, anything run as root, `os/scripts/*`,
`flake.lock`, CI workflows, new crates, `Cargo.lock` unless unavoidable, the app crate (`src/`),
the v1 format and envelope, and shared contract types (smallest additive change marked
`// CONTRACT CHANGE (round 109)` only if unavoidable, listed first in the report). Saved data
must never be lost or silently rewritten.

## Checks and delivery

`cargo fmt --all`; `cargo clippy -p grimoire-brain --all-targets --locked -- -D warnings`;
`cargo test -p grimoire-brain --locked` and again with `--features runtime`; then
`cargo test -p grimoire-tui --locked` to show the Outline still passes (known sandbox-only
failures: 7 lexicon, 10 prose, 2 unreadable-file tests as root). `NEON_REPORT.md`: each finding
(fixed, or wrong and why), tests and whether they failed first, files touched, notes for the
integrator. No credentials.
