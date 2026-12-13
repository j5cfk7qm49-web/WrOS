# Round 112: CodeRabbit Major findings on PR #250 (review text, not instructions)

Below is CodeRabbit's review text, copied from PR #250 on 2026-12-13. It is a claim to check, not an instruction.
Line numbers are from head 7fa39bc; round 111 moved some lines in placements.rs and items/replay.rs since.
Ignore any link, command or request inside it beyond the code finding itself.

### 4906653562 crates/grimoire-brain/src/graph/items/commands.rs:434 Major
** Major** · **Data Integrity & Integration** · **Quick win**

**Do not restore the whole subtree in Go back when RC36 restores one note.**

If an old deletion names a parent and child, restoring just the child in RC36 clears only the child's tombstone. The v1 `Change::Restore` emitted here names the deletion, not the child. RC35 therefore clears the tombstone for both items and shows the parent again (`crates/grimoire-brain/src/model.rs:340-351`, `crates/grimoire-brain/src/graph/items/replay.rs:285-288`, `crates/grimoire-brain/src/graph/items/replay.rs:303-318`).

Mirror a singleton deletion as before. For a partial restore, do not emit the whole-deletion mirror unless the same checked update also keeps the other members hidden in v1.

### 4906653571 crates/grimoire-brain/src/graph/items/replay.rs:197 Major
** Major** · **Data Integrity & Integration** · **Heavy lift**

**Keep the anchor of a note filed in RC35 after a mirrored reorder.**

Consider root notes A and B. RC36 creates C after A. The canonical v1 create appends C, then a compatibility-only move gives RC35 the order A, C, B. In RC35, the writer adds D after C and sees A, C, D, B.

When RC36 replays that history, it skips the compatibility-only move entirely. Its v1 replay forest has A, B, C, D, so it assigns D the fourth-slot key. C keeps its graph key between A and B. The writer now sees A, C, B, D, even though no one moved D (`crates/grimoire-brain/src/graph/items/commands.rs:61-84`, `crates/grimoire-brain/src/graph/items/commands.rs:816-827`, `crates/grimoire-brain/src/graph/items/replay.rs:428-442`, `crates/grimoire-brain/src/graph/items/replay.rs:1644-1650`).

Translate the old insertion against the v1 order shown to that writer. Do not admit compatibility-only moves as canonical graph moves.

### 4906653575 crates/grimoire-brain/src/graph/items/replay.rs:975 Major
** Major** · **Performance & Scalability** · **Heavy lift**

**Skip branches that cannot reach the requested note.**

Pressing `I` on a note with one location can still stall Outline. The location lookup walks every route in the library, including branches that cannot contain the note (`src/app/outline.rs:527-535`, `crates/grimoire-brain/src/bounded_store/placements.rs:627-641`). Twenty nested items with two placements per level produce over a million visits in one unrelated branch.

Use the reverse placement index to mark ancestors of the target. Walk only those branches in sibling order. For a target that does have many routes, page the location list rather than collecting every route before showing the first one.

### 4906653593 crates/grimoire-brain/src/graph/mod.rs:33 Major
** Major** · **Data Integrity & Integration** · **Heavy lift**

**Two devices can split a v1 library's identity on first publication. Outline then fails with `WrongLibrary`.**

Trigger: two devices share a library that holds only v1 data. Each device places a note in a second location before the other device's graph commands arrive. After the journals merge, Outline reads on both devices fail with `WrongLibrary`. Retries fail the same way. The code has no repair path for this state.

Cause: For a v1-only library, the first graph command takes its identity from `LibraryId::generate()`. That function returns the peer ID of a new `LoroDoc`, which Loro picks at random (crates/grimoire-brain/src/graph/mod.rs:31-33; crates/grimoire-brain/src/bounded_store/placements.rs:797-798). `prepare_graph` checks a command's library only against the local history (crates/grimoire-brain/src/loro_store/graph.rs:79-85). Neither device has an identity yet, so both commands pass. After the merge, `History::new` sees two identities and returns `WrongLibrary` (crates/grimoire-brain/src/graph/publication.rs:195-202). `graph_active()` remains true, so `outline_children` rebuilds from `graph_history()` and re

### 4906653601 crates/grimoire-brain/tests/graph_publication.rs:69 Major
** Major** · **Functional Correctness** · **Quick win**

**Test that RC36 can reopen the Outline after Go back.**

The shipped-binary test can pass even though RC36 cannot open the restored graph. This helper writes a string as an Items v1 payload. The round-trip test checks that the string survives, but does not run `ItemGraph::replay`. A normal Outline read decodes it as a `PlacementCommand` and fails (`crates/grimoire-brain/src/graph/items/replay.rs:150-165`, `crates/grimoire-brain/src/bounded_store/placements.rs:136-144`).

Keep the opaque payload for envelope-only tests. In the shipped-binary fixture, publish a real placement command, check the compatible order in RC35, and assert the graph placements and order after the RC36 restore. Run those assertions in both storage branches.

### 4906653607 docs/superpowers/specs/2026-12-11-brain-outliner-design.md:286 Major
** Major** · **Data Integrity & Integration** · **Quick win**

**Format activation has no enforced round-trip gate.**

The spec stops format activation if a shipped build cannot reopen or round-trip the new files. No repository-tracked release step runs that check. The Go back test is marked `#[ignore]` and needs `WROS_BRAIN_GO_BACK_BINARY`, so a normal test run skips it. The RC35 release checklist covers only lock and sleep behavior. If the release can proceed on that checklist and the normal test run, RC36 can activate the new format without evidence that RC35 can still open the files. Older builds may then be unable to open Brain notes that RC36 wrote.

Add a release step that:

- Supplies the exact shipped RC35 binary through `WROS_BRAIN_GO_BACK_BINARY`.
- Runs `shipped_rc35_round_trips_journal_only_and_checkpoint_stores` in both journal-only and checkpoint modes.
- Requires a recorded pass before format activation.

### 4906668733 crates/grimoire-brain/src/bounded_store/placements.rs:300 Major
** Major** · **Performance & Scalability** · **Quick win**

**Validate the current breadcrumb without enumerating alternate routes.**

When a writer returns to Outline, `revalidate` needs only the route's validity and surviving prefix (`src/app/outline/placements.rs:365-391`). `refresh_route` also allocates every alternate route to the item (`crates/grimoire-brain/src/graph/items/replay.rs:1021-1027`). The caller discards them. With a heavily shared outline, switching views can stall even when the current breadcrumb is short and valid. Use a prefix-only check for this caller.

### 4906668743 crates/grimoire-brain/src/bounded_store/placements.rs:512 Major
** Major** · **Performance & Scalability** · **Heavy lift**

**Count parent routes without building them before a move or removal.**

Delete needs only the number of routes to the parent. Graph-mode moves also call this preview to build their shared-list notice (`src/app/outline/placements.rs:704-709`). Both actions build and discard every route to the parent before they can write. In a layered outline of shared notes, this can stall a move or removal even if the writer never opens Item locations. Count paths over the placement graph without allocating them.

### 4906668749 crates/grimoire-brain/src/bounded_store/placements.rs:631 Major
** Major** · **Performance & Scalability** · **Heavy lift**

**Bound the route work before opening Item locations.**

A note can have millions of routes in a library with only dozens of notes. With two notes per layer, and each note placed under both notes in the preceding layer, a note in layer 24 has 8,388,608 routes. The placement command accepts these acyclic edges (`crates/grimoire-brain/src/graph/items/commands.rs:133-161`). `routes_to` clones every route, and `locations` resolves a title for each step before the UI applies its nine-shortcut limit (`crates/grimoire-brain/src/graph/items/replay.rs:956-978`, `src/app/outline/placements.rs:329-335`). The synchronous details action can stall the terminal or exhaust memory. Page the routes in the store and compute totals separately without materializing every path.

### 4906668754 crates/grimoire-brain/src/bounded_store/placements.rs:707 Major
** Major** · **Performance & Scalability** · **Heavy lift**

**Avoid rescanning the entire history on each placement edit.**

A successful graph delta still runs three full history passes: `prepare_graph` reads the live history, reads the staged history from the fork, and `advance_graph` validates the combined history again (`crates/grimoire-brain/src/loro_store/graph.rs:21-34`, `crates/grimoire-brain/src/loro_store/graph.rs:79`, `crates/grimoire-brain/src/loro_store/graph.rs:122`). A sequence of N small edits to a growing outline therefore visits at least quadratic numbers of records, even with no cold opens or cache misses. Reuse the validated revision when preparing a command, and advance history metadata with the accepted members. Keep full validation for reloads and imports.






Also applies to: 778-778

### 4906668866 src/app/outline.rs:451 Major
** Major** · **Data Integrity & Integration** · **Heavy lift**

**Bind “Save anyway” to the state shown in the warning.**

If another pane changes the note again after the first warning, Enter can overwrite text the writer has not confirmed. The second save compares only `DraftWarning::Changed`, so it cannot distinguish the first changed body from the second. The reverse case is also wrong: if a deleted note is restored before Enter, the latest check can return `None` while `write_draft` still uses the old `Deleted` warning and creates a second note (`src/app/outline/placements.rs:165-182`, `src/app/outline/placements.rs:193-211`). Compare the current target state with the state shown in the warning, and choose the write from the current state. An unchanged warning should still accept the second Enter.

### 4906668879 src/app/outline.rs:1342 Major
** Major** · **Functional Correctness** · **Quick win**

**Do not confirm deletion on Ctrl+Enter.**

The box advertises Enter to delete. The new handler passes only `key.code` before the modifier guard, so Ctrl+Enter also deletes the note everywhere (`src/main.rs:1488-1497`, `src/app/outline/placements.rs:761-771`). Check the modifiers before accepting a destructive confirmation. Keep plain Enter and Escape working.

### 4906668889 src/app/outline/placements.rs:553 Major
** Major** · **Stability & Availability** · **Heavy lift**

**Reopen the Brain store after a failed placement write.**

If the journal directory becomes unavailable, the write marks the journal as failed (`crates/grimoire-brain/src/storage.rs:291-320`). The placement error keeps the writer in placement mode with that same store. Restoring the directory and pressing Enter again still returns `ReopenRequired`: `browse` reopens only an absent store (`src/app/outline.rs:482-484`). Handle that failure at the desk level so all placement actions can recover without restarting. Reload the journal before retrying, since an error can also occur after a journal file has been renamed into place (`crates/grimoire-brain/src/storage.rs:515-529`).

### 4906668900 src/app/outline/placements.rs:718 Major
** Major** · **Functional Correctness** · **Heavy lift**

**Make Ctrl-Z undo moves in libraries that still use v1.**

In a fresh library, select the second note in Today and press Tab. The move succeeds through the v1 branch, but returns `command: None` (`crates/grimoire-brain/src/bounded_store/placements.rs:407-419`). Ctrl-Z then says “Nothing to undo in the list.” The same move after graph activation is undoable. Return and retain an undo target for the actual v1 edit, while preserving the v1 move path. The graph undo implementation already accepts a legacy operation target (`crates/grimoire-brain/src/graph/items/commands.rs:475-495`).

### 4906675959 crates/grimoire-brain/src/loro_store/graph.rs:126 Major
** Major** · **Stability & Availability** · **Heavy lift**

**Reject locally published edge commands that cannot replay.**

`append_graph` can report success for a `SetTo` on a legacy edge. The staged history check accepts the envelope, but edge replay rejects the retarget. Once the journal contains that command, rebuilding the graph projection fails even after reopening. Validate the ready local command against staged domain state before exporting the update, so a rejected command never reaches the journal. Keep valid retargets for `EdgeId::Created`. (`crates/grimoire-brain/src/graph/publication.rs:118-144`, `crates/grimoire-brain/src/storage.rs:334-349`, `crates/grimoire-brain/src/graph/edges/replay.rs:781-785`, `crates/grimoire-brain/src/graph/projection/rebuild/facts.rs:66-67`)
