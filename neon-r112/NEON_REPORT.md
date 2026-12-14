# Round 112: CodeRabbit Major findings on the Brain PR (#250)

Branch `neon/brain-majors-r112`, from `cd49943` (`sprint/brain-outliner`).
Code and tests are in `1f618d0` and `30eb1de`; this report is the commit
after them. No PR was opened and nothing was merged or force-pushed.

"Failed first" means the test, or a probe of the same scenario using only
the base API, was run on `cd49943` and failed there. Output is in
`logs/base-probes.txt`.

| Comment | Verdict | Test (failed first?) | Reply for the review thread |
|---|---|---|---|
| 4906653562 | fixed | `restoring_one_member_keeps_the_rest_deleted_in_go_back_r112` in `graph_items_r112.rs` (yes). `restoring_a_single_note_deletion_still_mirrors_r112` guards the unchanged single-note case. | Restoring one member of an old v1 deletion no longer writes the whole-deletion v1 Restore; the mirror is written only when the last member still deleted by it is restored, so Go back never shows a note RC36 still hides. |
| 4906653571 | plan only | `old_build_insert_after_mirrored_reorder_keeps_its_place_r112` in `graph_items_r112.rs`, `#[ignore]` (yes: RC36 shows A, C, B, D where RC35 showed A, C, D, B). | Confirmed with a test; fixing it means translating v1 inserts against the order Go back showed, which is a replay redesign, so round 112 records the plan below and leaves the test ignored. |
| 4906653575 | fixed | `item_locations_skip_unrelated_branches_r112` in `graph_outline_r112.rs` (yes: base took 2.7 s through a 2^20-route unrelated branch; now under 100 visits). | Route listing now marks the note's ancestors through the reverse placement index and walks only those branches, in sibling order, and it can stop after a page. |
| 4906653593 | fixed for new publications; repair is plan only | `two_devices_publishing_first_keep_one_library_r112` in `graph_outline_r112.rs` (yes: base failed with `WrongLibrary`). | A v1 library's id is now derived from its oldest v1 edit, so two devices that publish first agree on it; libraries already split by the old random id need the repair in the plan below. |
| 4906653601 | fixed | `shipped_rc35_round_trips_journal_only_and_checkpoint_stores` now publishes real placement commands and asserts `ItemGraph::replay` and order after the restore (needs the RC35 binary, not run here). New `placement_commands_replay_after_reopen_and_checkpoint_restore_r112` runs the same sequence in both storage branches without it; `the_old_opaque_items_payload_stops_the_outline_r112` shows the old fixture could not be read by the Outline. | The shipped fixture now writes a create, a reorder and a second placement, checks the order Go back reads, and checks RC36 replays the Outline after RC35 writes and checkpoints, in both storage branches. |
| 4906653607 | fixed (docs) | None (release process). | The design and `docs/RELEASE_CHECKLIST.md` now require a recorded pass of the shipped RC35 Go back test, with the binary's SHA-256, before format activation. |
| 4906668733 | fixed | `checking_a_breadcrumb_does_not_list_other_routes_r112` (yes: base `refresh_route` took 2.9 s for a note with 2^20 routes). | Returning to the Outline now calls a new `check_route`, which resolves the breadcrumb and its surviving prefix without listing other routes. |
| 4906668743 | fixed | `removal_preview_counts_millions_of_parent_routes_quickly_r112` (yes: base took 23.9 s to count 2^22 parent routes). | Delete and graph moves now count parent routes with a memoized count over the placement graph instead of building them. |
| 4906668749 | fixed | `item_locations_page_their_routes_and_count_the_rest_r112` (new API; base `locations` would build all 2^23 routes with titles, see the probe log). | Item locations now builds at most 24 routes through `locations_page` and shows the rest as a count ("…and N more ways in"). |
| 4906668754 | plan only | None. | Agreed; reusing the validated history needs a change to `Journal::append_graph` and an incremental `History` advance in shared publication code, so round 112 records the plan below rather than changing that contract. |
| 4906668866 | fixed | `save_anyway_asks_again_when_the_note_changes_again_r112` and `save_anyway_after_the_note_comes_back_saves_in_place_r112` in `src/outline_placement_r112_ui_tests.rs` (both yes). | Save anyway now holds only for the exact state the warning showed; a newer change asks again, and a warning that no longer holds writes the plain way. |
| 4906668879 | fixed | `ctrl_enter_does_not_confirm_delete_everywhere_r112` (yes). | The confirm box now gets the whole key event and accepts only a plain Enter or `y`; Ctrl, Alt or Super chords do nothing, and Esc still cancels. |
| 4906668889 | fixed | `a_failed_placement_write_recovers_on_the_next_try_r112` (yes: base kept saying the Brain must be reopened). | Placement actions, Undo and save now drop a store whose last write failed and reopen it from disk on the next action. |
| 4906668900 | fixed | `a_v1_move_can_be_undone_r112` (store) and `ctrl_z_undoes_a_move_in_a_v1_library_r112` (UI) (both yes). | A v1 move now returns its edit as the undo target and Ctrl-Z writes a v1 Undo for it, so the library stays on v1. |
| 4906675959 | fixed | `retargeting_a_v1_link_is_refused_before_the_journal_r112` (yes). | `prepare_graph` now replays edges for an edge command before export and refuses a command that this command makes fail, so it never reaches the journal; retargets of created edges still work. |

## Checks on `30eb1de`

- `cargo fmt --all -- --check`: pass.
- `cargo clippy -p grimoire-brain --all-targets --locked -- -D warnings`, with and without `--features runtime`: pass.
- `cargo test -p grimoire-brain --locked`: pass. With `--features runtime`: pass.
- `cargo test -p grimoire-tui --locked`: 1169 passed, 24 failed in the main binary plus 2 in `colour_process`. All 26 are the known sandbox failures: 7 lexicon, 10 prose, 2 unreadable-file tests as root, 5 `compositor_warmth` without `wayland-scanner`, 2 `colour_process` needing the gamma fixtures. The 5 new `_r112` UI tests pass.
- `python3 -I tools/check-wros.py`: pass (the notice-file release gate line is unchanged).
- `cargo clippy -p grimoire-tui --locked -- -D warnings` reports one warning at `src/display/backend.rs:279`, the same as on `cd49943`. Nothing in the changed files.

Logs are in `logs/`.

## Files touched

Inside the round's file set:

- `crates/grimoire-brain/src/graph/items/replay.rs`: ancestor-pruned `routes_to_page`, memoized `route_count_to`, `check_route`, a test-only visit counter.
- `crates/grimoire-brain/src/graph/items/commands.rs`: partial restore of a v1 deletion writes no whole-deletion mirror.
- `crates/grimoire-brain/src/graph/mod.rs`: `LibraryId::from_oldest_edit`.
- `crates/grimoire-brain/src/bounded_store/placements.rs`: `PlacementChange::undo`, `ItemLocation::route_count`, `RouteCheck`, `check_route`, `locations_page`, `undo_change`, `needs_reopen`, v1 move undo, counted parent routes, deterministic library id.
- `crates/grimoire-brain/src/loro_store/graph.rs`: edge replay check before export.
- `crates/grimoire-brain/tests/graph_publication.rs`: shipped Go back fixture uses real placement commands.
- New tests: `graph_items_r112.rs`, `graph_outline_r112.rs`, `graph_publication_r112.rs`, `src/outline_placement_r112_ui_tests.rs`.
- `src/app/outline.rs`, `src/app/outline/placements.rs`: local edits only (undo target type, confirm key event, reopen after a failed write, Save anyway state, check_route, paged locations). No connection hooks touched.
- `docs/superpowers/specs/2026-12-11-brain-outliner-design.md`, `docs/RELEASE_CHECKLIST.md`: the Go back release gate.
- `assets/help/43-outline-notes.md`: help for the counted routes, Save anyway asking again and Enter chords (same commit as the behaviour, per the help rule).

Outside the file set, kept to the minimum, for the integrator to check:

- `crates/grimoire-brain/src/bounded_store.rs`: adds `RouteCheck` to the existing `pub use placements::{…}` line. Needed for the app to name the type.
- `src/ui_tests.rs`: two lines to include `outline_placement_r112_ui_tests.rs` with `#[path]`, next to `outline_placement_ui_tests`.

Not touched: lock, sign-in, installer, updater, root code, `os/scripts/*`, `flake.lock`, CI workflows, `Cargo.lock`, the v1 format and envelope, round 113's edges/fields/query/projection, round 114's bundle/markdown/study, round 108's connections/schema/queries.

## Integrator notes

- **Undo API.** `PagedBrain::undo_placement_change(GraphOpId)` still exists and calls the new `undo_change(OperationId)`. The app's `last_change` is now `Option<(OperationId, String)>`. Round 108's connection hooks in `outline.rs` may touch the same struct; the change is one field type.
- **Library id.** New publications in a v1-only library take `LibraryId::from_oldest_edit` (SHA-256 of a fixed tag and the oldest v1 `OpId`). Libraries that already published keep their id. Two devices only agree if both see the same oldest v1 edit, which holds for any library that was shared before either published.
- **Partial restore trade-off.** While some members of an old v1 deletion stay deleted, Go back keeps all of them hidden, including members RC36 has restored. The other choice would show notes RC36 still hides. The last member restored writes the v1 Restore and brings all back in Go back.
- **Edge publish check.** It replays edges for the live and the staged history, only for commands with edge changes at `EDGE_PAYLOAD_VERSION`. That is two extra edge replays per edge command, which belongs to the 4906668754 plan. A future-version payload (as `graph_rebuild.rs` uses) is not checked, and a library that already holds a bad edge record from elsewhere can still be written.
- **Shipped Go back test.** I could not run it without the RC35 binary. Its new assertions look at the first two children of Today, because RC35's `recover` adds another note there whose position I could not confirm. Please run it under the new release step before trusting it.

## Plans (not done in round 112)

### 4906653571: keep an RC35 insert's anchor after a mirrored reorder

1. In replay, keep a second forest, "shown in Go back", built from every v1 edit including compatibility-only and mirror members, as RC35 would build it.
2. Translate each plain v1 `Create`/`Move` with an `after` anchor against that forest: find the anchor's next sibling there, and give the new graph position between the anchor's graph key and that sibling's graph key, falling back to the end only when neither is placed under the same parent.
3. Keep compatibility-only members out of the canonical graph, as now.
4. Turn on `old_build_insert_after_mirrored_reorder_keeps_its_place_r112`, and add the two- and three-writer reorderings from `graph_items.rs`.
This changes replay output for existing libraries, so it needs the replay and Go back owners' agreement and a convergence run.

### 4906668754: one history pass per placement edit

1. Add `Journal::append_graph_with(&History, …)` (storage.rs, shared) that takes the history already validated in `GraphCache` and skips `self.graph_history()` in `prepare_graph`.
2. Add `History::advance(&mut self, command, legacy)` that inserts the accepted members and updates tips, pending sets and clock without re-reading the document, with a debug assertion against a full read.
3. Use it in `advance_graph` instead of re-validating, and in `prepare_graph` read only the staged delta.
4. Keep full validation on open, import and reload.
This changes the storage and publication contract, so it is a proposal for the storage owner.

### 4906653593 (repair): libraries already split by random ids

Libraries that already hold commands under two ids fail with `WrongLibrary` on every read. A repair needs a rule in `History::new`, for example: when every id present is the id of a first publication of the same v1 library, choose the id from `from_oldest_edit` (or the smallest) and treat the others as aliases. That is a shared contract change, so it is left for the publication owner.

## Left open

- The shipped RC35 Go back test has not been run here (no binary).
- 4906653571, 4906668754 and the split-library repair are plans only, as above.
- No UI test covers the "…and N more ways in" line; `item_locations_page_their_routes_and_count_the_rest_r112` covers the paging in the store.
