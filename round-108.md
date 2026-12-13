# WrOS, Neon round 108: Brain session 11, connections, schema details and the query editor in the terminal

New branch `neon/brain-s11-r108` from `sprint/brain-outliner` (fetch first; it is at `ef8d222`, the
head of PR #250: Brain sessions 1 to 10, round 109, and development with the PDF reader #249 merged
in). If PR #250 has merged by the time you start, branch from `development` instead. Before you push,
check that nobody else has pushed `neon/brain-s11-r108`; never force-push. Push that branch when done; open no PR and merge nothing (the coordinator assembles). Put the report in
`NEON_REPORT.md` at the branch root's `neon-r108/` folder with `logs/`.

## Context

WrOS is in the RC36 development sprint. Read `AGENTS.md`, `CLAUDE.md` (the help rule) and the
approved design `docs/superpowers/specs/2026-12-11-brain-outliner-design.md`: "What a writer can
do" (Connect ideas, Add structure, Find a set of notes), "Placement and deletion" (edges),
"Types, values and conflicts", "WrOS query form", "Build order" (your row is session 11) and
"Contracts for parallel sessions". Your base has sessions 1 to 10 and 14 to 16. Session 10 wired
graph commands into `PagedBrain` (`crates/grimoire-brain/src/bounded_store/placements.rs`) and the
terminal Outline (`src/app/outline/placements.rs`). Follow the same publish path for edges, types,
tags and fields (sessions 3, 4, 5) and the query runner (sessions 8, 9).

Other workers run at the same time: round 111 owns `open_at`, `prime_view`, `refresh_view`,
`append` and `advance_projection` in `bounded_store.rs`, the `GraphCache` part of
`bounded_store/placements.rs`, `graph/items/replay.rs` and `graph/projection/rebuild*`; round 110 owns
the EPUB reader and capture files. Stay inside your files. Since round 109, `publish` in
`placements.rs` takes `&mut GraphCache` and must run inside `with_graph_mut`; use the same path. The
Outline now also routes Shift-O, Shift-E and Shift-R to PDF (and EPUB) sources before `browse`, so
pick keys that don't clash with those or with the placement keys in help page 43.

## Your session

Session 11: terminal users can create and inspect each connection kind (`@` simple link, Add
relationship... with direction, named kind and optional detail, `b` incoming, `o` outgoing, `Enter`
opens the other item or its recovery details, `i` relationship details), add types, tags and
values (`#`, `f`, `g`, Add type..., essential and hidden-by-default settings, Incomplete items),
preview schema changes before tightening permitted values, resolve conflicts (Conflicts list), and
run or cancel queries (`/`, Edit query..., `s` save, `r` run, `Esc` cancels a running search before
backing out, a timed-out or cancelled query keeps its definition). Result rows distinguish item
actions from placement actions (Show placements).

## Your files

New: `crates/grimoire-brain/src/bounded_store/connections.rs`, `crates/grimoire-brain/src/bounded_store/schema.rs`,
`crates/grimoire-brain/src/bounded_store/queries.rs`, `src/app/outline/connections.rs`,
`src/app/outline/schema.rs`, `src/app/outline/query_editor.rs`, `crates/grimoire-brain/tests/graph_outline_connections.rs`,
`src/outline_connection_ui_tests.rs`, `assets/help/44-outline-connections.md`.
Small hooks only: `crates/grimoire-brain/src/bounded_store.rs` (mod lines, re-exports),
`src/app/outline.rs` (key dispatch), `src/palette.rs`, `src/app.rs`, `src/app/overlays/menu.rs`,
`src/app/overlays/bar/mod.rs`, `src/app/overlays/help.rs`, `src/help.rs`, `src/ui_tests.rs`
(`EVERY_KEY` rows and the test include), `assets/help/24-every-key.md`, `assets/help/27-the-menu.md`,
`CHANGELOG.md`.

## Tests

Red then green, at 80x24: each connection kind created, inspected, followed and undone by edge ID;
parallel edges and a missing endpoint shown by ID; a type change preview that keeps existing values
and flags exceptions; a quick note without an essential field saves and appears in Incomplete
items; a conflict resolved from Conflicts; a query run, cancelled with `Esc`, and its definition
kept; result rows offering item actions only, with Show placements for locations.

Off limits: the lock, sign-in, installer, updater, anything run as root, `os/scripts/*`,
`flake.lock`, CI workflows, new crates, `Cargo.lock` unless unavoidable (say why), the files the
other two rounds own, and shared contract types (smallest additive change marked
`// CONTRACT CHANGE (round 108)` only if unavoidable, listed first in the report). No graphical
work. Saved data must never be lost or silently rewritten.

## Checks and delivery

`cargo fmt --all`; `cargo clippy -p grimoire-brain -p grimoire-tui --all-targets --locked -- -D warnings`;
`cargo test -p grimoire-brain --locked` and again with `--features runtime`; `cargo test -p grimoire-tui --locked`.
Known sandbox-only failures: 7 lexicon tests (no WordNet), 10 prose tests (no pinned Python), 2
unreadable-file tests when running as root, the `colour_process` preview test, 5 `compositor_warmth`
tests without `wayland-scanner`, and `app::read::pdf::page::tests::stale_and_retired_tile_replies...`
can flake when tests run in parallel (it passes alone). Report any other failure with its log tail.
`NEON_REPORT.md`: what you built, commits, test counts, every file outside your list and why,
contract changes, what is left. No credentials. Do not call `mcp__hearthbot__` tools; push only your
own `neon/*` branch.
