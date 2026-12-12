# WrOS, Neon round 111: Brain cold open and typing without a full rebuild

New branch `neon/brain-cold-r111` from `354d3cc` on `neon/brain-bounded-r109` (fetch first; use the
code commit, not the report commit `1a21564`). Push that branch when done; open no PR and merge
nothing (the coordinator assembles). Put the report in `neon-r111/NEON_REPORT.md` with `logs/`.

## Context

WrOS is in the RC36 development sprint. Read `AGENTS.md`, `CLAUDE.md`, the approved design
`docs/superpowers/specs/2026-12-11-brain-outliner-design.md` (session 7 row of "Build order" and
"Contracts for parallel sessions"), and `neon-r109/NEON_REPORT.md` on `neon/brain-bounded-r109`.
Round 109 made each graph command publish a delta: `publish` in
`crates/grimoire-brain/src/bounded_store/placements.rs` advances the SQLite view and the cached
placement graph, and `ItemGraph::advance` (`graph/items/replay.rs`) applies one local command. It
left two gaps, both in `bounded_store.rs`. You close them.

Other workers run at the same time: round 108 owns `bounded_store/connections.rs`, `schema.rs`,
`queries.rs` and the Outline connection UI, and adds only `mod` lines and small hooks to
`bounded_store.rs`; round 110 owns the EPUB reader and capture paths. Stay out of their code.

## The gaps

1. **Typing invalidates the graph.** `PagedBrain::append` (a plain v1 edit, such as typing in a
   note) advances the SQLite view, but the cached `GraphCache` keeps the old stamp, so the next
   Outline read reloads the history and replays the whole graph. When the graph is active, make
   `append` advance the cache too: add the edit to the cached history and update the items it
   touches, only when the result provably equals a full replay (same test style as round 109's
   `advancing_by_one_local_command_matches_a_full_replay`); otherwise clear the cache stamp so the
   next read replays, as now. A v1 edit that moves, creates, hides or deletes a note must stay
   exactly as correct as a full replay; take the replay path when unsure. Check first that the
   claim is true.
2. **A cold open blocks the caller.** The first read after open, or after any fallback, runs one
   `ItemGraph::replay` plus `prime_view(project())` on the calling thread (`refresh_view` and
   `prime_view` in `bounded_store.rs`). Measure it first: build a library of 5,000 notes with a
   few hundred graph commands and time the first `outline_children` in a release test build
   (`--release`, test marked `#[ignore]` unless it runs under 10 seconds in debug). Report the
   numbers. If the cold read takes under 250 ms in release, stop there and say so. Otherwise
   route the cold rebuild through session 7's `BoundedRebuilder` (`graph/projection/rebuild*.rs`)
   in bounded steps, with the old view still answering reads until the new generation activates
   atomically, and a way for a caller to tell that a rebuild is running. Keep the public read API
   and its results the same; the app crate must not need changes. If this needs more than the
   brain crate, stop at a written plan in the report instead of code.

## Your files

`crates/grimoire-brain/src/bounded_store.rs` (only `open_at`, `prime_view`, `refresh_view`,
`append`, `advance_projection` and private helpers you add next to them), `bounded_store/placements.rs`
(its `GraphCache` and refresh only, not its public API), `graph/items/replay.rs` (advance only),
`graph/projection/rebuild.rs` and `graph/projection/rebuild/*`, `tests/graph_outline.rs`,
`tests/graph_rebuild.rs`, `tests/bounded_store.rs`.

## Tests

Red then green: typing in a note while the graph is active, then reading the Outline, does no
history reload and no full replay (use round 109's `PagedBrain::refresh_counts`); after a reopen
the outline equals a full rebuild and Go back agrees; a v1 move, create or delete while the graph
is active still matches a full replay. For gap 2, if you route it: reads during a bounded rebuild
return the previous revision's outline, never a half-built one; cancel, restart mid-rebuild, a
save during the rebuild and a low-space failure each leave the journal intact and the outline
readable afterwards.

Off limits: the lock, sign-in, installer, updater, anything run as root, `os/scripts/*`,
`flake.lock`, CI workflows, new crates, `Cargo.lock` unless unavoidable, the app crate (`src/`),
the v1 format and envelope, and shared contract types (smallest additive change marked
`// CONTRACT CHANGE (round 111)` only if unavoidable, listed first in the report). Saved data
must never be lost or silently rewritten, and the previous release must still read what this
writes.

## Checks and delivery

`cargo fmt --all`; `cargo clippy -p grimoire-brain --all-targets --locked -- -D warnings` with and
without `--features runtime`; `cargo test -p grimoire-brain --locked` and again with
`--features runtime`; then `cargo test -p grimoire-tui --locked` to show the Outline still passes
(known sandbox-only failures: 7 lexicon, 10 prose, 2 unreadable-file tests as root, 1
`colour_process` preview test, and 5 `compositor_warmth` tests without `wayland-scanner`).
`NEON_REPORT.md`: each gap (fixed, or wrong and why), the timing numbers, tests and whether they
failed first, files touched, notes for the integrator. No credentials. Do not call
`mcp__hearthbot__` tools; push only your own `neon/*` branch.
