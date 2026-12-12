# Neon round 109 report: Brain v1 mirror order and the bounded path for graph commands

Branch `neon/brain-bounded-r109`, one code commit `354d3cc` on top of `neon/brain-s10-r107`.

**Base note for the integrator:** the brief says `neon/brain-s10-r107` is at `f8fef7f`. When I
fetched, its tip was `4d79e0c` ("Brain: keep move_note's append meaning after the graph is
active"), one commit past `f8fef7f`. I branched from `4d79e0c`, so this branch includes it.

No contract change. No shared contract type, v1 format, envelope, app crate, lockfile, CI or
script was touched.

## Finding 1: Go back sees the wrong order: confirmed, fixed

Checked against the code first. `v1_place_for` in `graph/items/commands.rs` mapped the graph's
`after: None` (first) to v1 `after: None`, which v1 reads as append, so an item created or moved
first through the graph was last for Go back. Two more gaps: restoring a removed placement to a
new place published no v1 member at all, and `place_existing` publishes none by design (v1 shows
an item at its one legacy placement; the new placement is graph-only, so there is nothing to
order there).

Fix, all in `commands.rs`:

- A v1 "target" for a graph position: after the nearest earlier graph sibling that v1 shows under
  the same v1 parent, or first when there is none. v1 has no "first", so first is two v1 moves:
  the note after the current first note, then that note after it.
- Create: the canonical v1 create now always appends (under the same v1 parent mapping as
  before), followed by CompatibilityOnly moves to the target when the append is not already
  there. Appending means a graph create never inserts into the old v1 forest inside
  `ItemGraph::replay`, whose legacy order keys are sibling indexes; an insert used to renumber
  every later legacy sibling. The graph ignores Mirror and CompatibilityOnly members, so the
  graph order of the new item is unchanged (it comes from the Place command).
- Move: the Mirror move now goes to the target, plus a CompatibilityOnly move of the displaced
  first note when the target is first. The old guards stay (v1 must show the note and the move
  must not cycle in v1).
- Restore to a new place: now publishes the same Mirror move as Move.
- Commands read v1 through a small private trait implemented for `Snapshot` (the public
  `*_command` functions, unchanged signatures) and for the paged SQLite view (see finding 2).

## Finding 2: each graph command costs a full rebuild: confirmed, fixed for the publish path

Confirmed: every command replayed the whole graph (`ItemGraph::replay`) and the whole v1 model
(`History::v1_snapshot`) just to prepare itself, then `publish` dropped the placement graph and
left the SQLite view on the old stamp, so the next read reloaded the history from Loro, replayed
it again and rebuilt the view with `prime_view(project())`.

Fix:

- `placements.rs`: commands are prepared against the cached graph and the paged v1 view
  (`ItemGraph::prepare_*`, `pub(crate)`, runtime only), so preparing replays nothing.
- `placements.rs` `publish`: the journal save comes first and alone makes the command durable.
  Then the command's v1 members are applied to the view in one transaction with the same
  `apply_paged_edit` and `readable::mark_edit` steps an ordinary v1 append uses, and the cached
  graph moves to the new revision: the history gains the command in memory and
  `ItemGraph::advance` applies it as a delta. If any step cannot, it keeps the old stamp and the
  next read rebuilds from the journal, as before, so nothing saved is lost or rewritten.
- `replay.rs` `ItemGraph::advance`: applies the newest local command when the result provably
  equals a full replay: the command is the only tip (it causally follows everything), nothing is
  pending, it holds only Place, Move and Remove, any canonical v1 member is a single appended
  create placed by the same command, no touched placement has a conflict, no Cycle conflict exists
  anywhere (removing an edge could otherwise admit an older candidate), and parents, liveness and
  cycles check out. Otherwise it returns `false` with the graph unchanged and the caller replays
  in memory. Deletion, restore and undo take that fallback.

What this round did not do, so the integrator can decide:

- **Session 7's `BoundedRebuilder` and generation activation are not wired into `PagedBrain`.**
  The cold path (first read after open, or after a fallback) is still one `ItemGraph::replay` plus
  `prime_view` on the calling thread. Routing it through the rebuilder needs changes in
  `bounded_store.rs` (`refresh_view`, `prime_view`) and a graph domain that produces the
  `live_outline` view, and the rebuilder's `ReplayingDomains` phase is itself one monolithic step
  today. Those files are outside this round's list, so I left them and kept the command path
  delta-only instead. The input loop is no longer blocked by rebuilds after each command, but a
  cold open of a large library still is.
- A plain v1 edit (`PagedBrain::append`, for example typing in a note) while the graph is active
  still invalidates the graph cache, because its stamp changes; the fix belongs in
  `bounded_store.rs::append`.
- `ItemGraph::advance` ends with the existing `rebuild_indices`, which is linear in placements
  (no decoding or replay), and `History::new` revalidates every command in memory. Both are far
  cheaper than the old path but not constant.
- Notes whose text makes cards (`::`) still leave the view stale after a create, as the v1 append
  path already does, so the next read rebuilds it.
- Pre-existing, not changed: legacy order keys in `ItemGraph::replay` are indexes into the old v1
  forest, so a v1-only insert in the middle of a list can still move a graph-created sibling
  relative to legacy ones. Graph creates no longer cause this.

## Tests (all red first unless noted)

| Test | File | Red first? |
|---|---|---|
| `go_back_sees_graph_first_for_create_move_and_restore`: create first, create after a sibling, create under an empty parent, move first, move first from another parent, move after a created sibling, remove then restore to first; then the v1 reader opens, edits, checkpoints and reopens and the order holds, and the graph agrees | `tests/graph_items.rs` | Yes, `logs/red-go-back-items.log` |
| `go_back_sees_graph_first_for_move_and_restore_alone`: move and restore to first after an append-only activation | `tests/graph_items.rs` | Yes, same log |
| `a_note_created_first_is_first_for_go_back`: through `PagedBrain`, then the v1 journal alone | `tests/graph_outline.rs` | Not run against old code separately; covered by the two above |
| `indent_outdent_and_reorder_publish_graph_moves_with_v1_mirrors` now asserts Go back's order (it used to say v1 could not promise it) | `tests/graph_outline.rs` | Existing test, tightened |
| `advancing_by_one_local_command_matches_a_full_replay`: twelve commands; each delta equals a full replay, a refused delta leaves the graph unchanged, at least ten take the delta | `tests/graph_items.rs` | New API, so not run on old code |
| `a_graph_command_after_a_large_history_publishes_its_delta`: 400 v1 notes, then six commands: no history reload, no full replay, view stays current; outline equals a full rebuild after reopening, and Go back agrees | `tests/graph_outline.rs` | Yes, with `publish` reverted to the old behaviour: `logs/red-delta-outline.log` |
| `losing_the_view_cache_keeps_the_journal_and_rebuilds_the_outline` | `tests/graph_outline.rs` | Guard; passes before and after |
| `a_save_while_another_connection_has_the_view_stale_keeps_the_journal` | `tests/graph_outline.rs` | Yes, same red log |
| `a_restart_mid_rebuild_keeps_the_journal_and_reads_the_outline`: half the view deleted and the stamp stale, then reopen | `tests/graph_outline.rs` | Guard; passes before and after |
| `a_view_write_failure_after_the_save_keeps_the_journal_and_rebuilds`: the view is locked by another connection during publish (stands in for low space); the command stays saved and the next read rebuilds | `tests/graph_outline.rs` | Guard; passes before and after |

The low-space case is simulated as a view write failure after the journal save. A real full disk
for the journal itself is already covered by the existing `graph_rebuild.rs` session 7 tests,
which still pass.

## Checks (logs in `logs/`)

- `cargo fmt --all`: clean.
- `cargo clippy -p grimoire-brain --all-targets --locked -- -D warnings`: clean, with and without
  `--features runtime`. This needed one change outside my code: clippy on `4d79e0c` already
  failed on `last_child_placement` in `placements.rs` (`double_ended_iterator_last`); I changed
  `.filter(..).last()` to `.rfind(..)`, same result.
- `cargo test -p grimoire-brain --locked`: 129 passed, 0 failed.
- `cargo test -p grimoire-brain --locked --features runtime`: 184 passed, 0 failed (1 ignored, the
  shipped RC35 Go back binary test, which needs `WROS_BRAIN_GO_BACK_BINARY`).
- `cargo test -p grimoire-tui --locked`: 1111 passed, 24 failed: the 19 known sandbox failures
  (7 lexicon, 10 prose, 2 unreadable-file as root) plus 5 `compositor_warmth::protocol_tests`
  that need `wayland-scanner`, which this sandbox lacked. With `libwayland-bin` installed those 5
  pass (`logs/test-tui-wayland.log`). This round does not touch the app crate.

## Files touched

- `crates/grimoire-brain/src/graph/items/commands.rs`
- `crates/grimoire-brain/src/graph/items/replay.rs` (new `ItemsError::View`, `ItemGraph::advance`,
  a test-only replay counter)
- `crates/grimoire-brain/src/bounded_store/placements.rs` (replay cache and refresh; no public API
  change except two `#[doc(hidden)]` test helpers, `PagedBrain::refresh_counts` and
  `PagedBrain::view_is_current`; plus the clippy fix above)
- `crates/grimoire-brain/tests/graph_items.rs`, `crates/grimoire-brain/tests/graph_outline.rs`
- `neon-r109/` (this report, logs, the patch)

## Notes for the integrator

- `ItemsError` gained a `View(String)` variant (additive; only `study.rs` wraps it via `#[from]`).
- Round 108 owns `bounded_store/connections.rs`, `schema.rs`, `queries.rs`; nothing here touches
  them. If round 108 changes `publish` callers in `placements.rs`, note that `publish` now takes
  `&mut GraphCache` and must run inside `with_graph_mut`.
- The Go back members change what new commands write (more CompatibilityOnly moves, canonical
  creates that append). Libraries written earlier replay exactly as before.
