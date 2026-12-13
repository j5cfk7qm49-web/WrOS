# Neon round 111: Brain cold open and typing without a full rebuild

Branch `neon/brain-cold-r111`, cut from `354d3cc` (round 109's code commit). Two commits, no PR,
nothing merged. No contract change: no shared type changed. One new public method,
`ItemGraph::advance_legacy`, sits beside round 109's `ItemGraph::advance`, and
`PagedBrain::refresh_counts` gained two keys (`graph_edit_advances`, `graph_edits_left_stale`).

## Gap 1: typing invalidated the graph. Fixed.

The claim held: `PagedBrain::append` advanced the SQLite view but left `GraphCache` at the old
stamp, so the next Outline read reloaded the history and replayed the whole graph. The red run
showed four history reloads for three saves and a link (`logs/gap1-red.log`).

Now `append` hands the edit to the cache (`GraphCache::advance_edit` in
`bounded_store/placements.rs`). The cache takes it only when it was at the revision the append
started from and `ItemGraph::advance_legacy` (`graph/items/replay.rs`, next to `advance`) can apply
it exactly. Otherwise the stamp is cleared and the next read replays, as before.

`advance_legacy` covers:

- **Text edits:** an `EditText` on a token of an existing item, and an `InsertText` into an
  existing item (typing into an empty note). Both also inside `NoteCards`.
- **Edits the item replay ignores:** tags, fields, field definitions, links, searches, reviews
  and editions. The graph is unchanged; only the cached history moves.

Why it equals a full replay: full replay applies v1 edits in `OpId` order. `advance_legacy`
requires the edit to be the newest legacy op, newer than every command, not a command member, and
no pending ops. So in a full replay it comes last and changes only its own token, using the same
`retain`/`push` on the token's alternatives and the same body rule. Its only other effect, an item
conflict, needs an active deletion of the item, and that takes the replay path. Create, move,
split, join, delete, restore, undo, an unknown token or anchor, and anything else replay.

## Gap 2: a cold open blocks the caller. Measured; under 250 ms as briefed, so not routed.

Ignored release test `cold_open_of_a_large_library_is_measured` (`tests/graph_outline.rs`):
5,000 notes in ten pages, 300 graph commands (place and move), then reopen.

| Library | First read, view current | First read after losing the view | Item replay alone |
|---|---|---|---|
| 5,000 notes, 300 commands, 5,003 legacy edits | **32 ms** (28 ms first run) | 116 ms (+69 ms open) | 22 ms |
| Same plus 4 saves per note, 25,003 legacy edits | **10.8 s** | 10.4 s (+211 ms open) | 11.5 s |
| Same 25,003, with the proposed one-line fix below | **82 ms** | 216 ms (+215 ms open) | 40 ms |

The second row is outside the brief's measurement, but it is the shape of a real library, where
every note has been saved several times. It is the finding of this round.

The 11.5 s is not the open path. It is `CausalGraph::depends_on` inside `ItemGraph::replay`. Every
`EditText` asks whether it observes the token's previous value. v1 edits depend on the latest
frontier, so the DFS walks the chain back to that value, about 5,000 ops per save here: 20,000
saves times 5,000 steps. `set_note` already names the token's previous value as a direct
dependency, so checking the direct dependencies first ends almost every walk at once. The result
is the same, because the DFS would find the same dependency. That fix is
`patches/proposed-replay-direct-dependency-check.patch` (5 lines). It is **not applied**: it
touches `CausalGraph`, which is outside this round's `replay.rs` (advance only). Experiment log:
`logs/gap2-experiment-direct-dependency-check.log`.

Recommendation for the integrator: apply that patch (or give it to a round that owns replay).
With it the realistic cold read is 82 ms, so session 7's `BoundedRebuilder` routing isn't needed
for this. If a much larger library still crosses 250 ms, the routing plan is: run the replay and
`prime_view` through `BoundedRebuilder` on a worker over a pinned journal revision, keep the old
`GraphCache` and view answering reads until the new generation activates, then swap the cache in
`with_graph_mut` by stamp. Caveat: `BoundedRebuilder` stages `FactChange` batches into its own
generation backend, not `ItemGraph`/`live.sqlite`. Driving the Outline from it would mean either
an adapter that steps `ItemGraph::replay` in bounded chunks, or reading the Outline from the
session 7 cache. Both are bigger than the brain-crate change this round allows.

## Tests

| Test (`tests/graph_outline.rs`) | Failed first? |
|---|---|
| `typing_in_a_note_while_the_graph_is_active_reloads_nothing`: two saves, typing into an empty note and a link do no history reload, full replay or in-memory replay. Reopen shows the same outline, and Go back shows the same order and text. | Yes: `history_loads` 7 against 3 |
| `a_v1_move_or_delete_with_a_warm_graph_still_matches_a_full_replay`: v1 `Move` and `Delete` appended with a warm cache leave it stale, the next read reloads once, and outline and item status equal a reopen. | Yes: the stale count stayed 0, expected 1 |
| `a_v1_edit_advances_the_graph_only_when_it_matches_a_full_replay`: for edit text, v1 create, insert text, link, v1 move, edit, v1 delete, edit of a deleted note, v1 undo. Advanced means equal to `ItemGraph::replay(after)`, declined means unchanged. Expected advanced: text, insert, link, edit only. | No: written against `advance_legacy` directly, so before the method it would not compile. Passed once it existed. |
| `cold_open_of_a_large_library_is_measured` (ignored, release; `R111_EDITS_PER_NOTE` adds saves) | Measurement only |

## Checks

| Check | Result | Log |
|---|---|---|
| `cargo fmt --all -- --check` | pass | `logs/fmt.log` |
| `cargo clippy -p grimoire-brain --all-targets --locked -- -D warnings` | pass | `logs/clippy.log` |
| same with `--features runtime` | pass | `logs/clippy-runtime.log` |
| `cargo test -p grimoire-brain --locked` | 129 passed, 1 ignored | `logs/test-brain.log` |
| same with `--features runtime` | 187 passed, 2 ignored | `logs/test-brain-runtime.log` |
| `cargo test -p grimoire-tui --locked` | 1,111 passed, 24 failed | `logs/test-tui.log` |
| `compositor_warmth` again, after installing `libwayland-dev` | 11 passed | `logs/test-tui-compositor-warmth.log` |

The 24 app failures are the known sandbox ones: 5 `compositor_warmth` (the headers were missing.
`wayland-scanner` alone isn't enough, `libwayland-dev` is needed, and with it they pass), 7
lexicon, 10 prose, and 2 unreadable-file tests as root. No Outline or Brain test failed.
`colour_process` passed here. Sandbox: Ubuntu 24.04, root, 4 CPUs, rustc 1.97.0 (not the flake
toolchain), no Nix checks run.

## Files touched

- `crates/grimoire-brain/src/bounded_store.rs`: `append` only.
- `crates/grimoire-brain/src/bounded_store/placements.rs`: two counters, `GraphCache::advance_edit`.
- `crates/grimoire-brain/src/graph/items/replay.rs`: `ItemGraph::advance_legacy` and `item_body`,
  after `advance`.
- `crates/grimoire-brain/tests/graph_outline.rs`: the tests above.

Not touched: rounds 108 and 110 code, schema, queries, EPUB/PDF capture, the app crate,
`Cargo.lock`, the v1 format and envelope. Nothing is written differently to disk. Only derived
in-memory state changed, so the previous release reads everything.

## Notes for the integrator

- `advance_edit` rebuilds `History::new` on each save, as round 109's `advance_graph` does per
  command. That is linear in history, a few ms at 25,000 edits. The `EditText` path's own
  `depends_on` walk has the same cost as above until the proposed patch lands. The
  4-saves-per-note build took about 3.5 ms per save in release with the cache warm.
- `item_of` finds a token's item by a linear scan of items. That is fine at 5,000 notes. A
  token-to-item index would help if libraries grow much larger.
- Should merge cleanly beside round 109's assembly. `append` and the new `impl GraphCache` block
  are the only places shared with other rounds' files.
