# rc36 Minor-bug inventory

Built 2026-12-15. development at fba769de, #250 head 748467be. Re-run `collect.py` and `build.py` to refresh.

Duplicates removed: the deferred lists on #246 and #234 are the same findings as threads CR214-001/006-011, CR233-002/003 and CR242-011..016.

Sources: every CodeRabbit thread on the 23 PRs merged into development since rc35, plus #250, that CodeRabbit did not resolve itself; findings outside the diff in review bodies; the deferred lists on #246 and #234. Full text of each finding is in `inventory.json` and `raw/`.

## Status counts

| Status | Count |
|---|---|
| candidate | 140 |
| candidate (#250, recheck after it merges) | 87 |
| candidate (outdated thread, may be fixed) | 22 |
| done: reply says fixed | 16 |
| candidate (deferred on thread) | 16 |
| Duet: #250 merge gate (Neon r112-r126), not in this pass | 12 |
| done: answered on thread (kept as is) | 9 |
| done: fixed before #249 merged (r104-r106, 3f57db2) | 6 |
| check: file gone from development | 2 |
| done: landed with #247 (help topic 41, Foot removed) | 2 |

**Candidates for the rc36 pass: 267**, grouped by area below. "outdated" means the code moved after the comment and the finding may already be gone. #250 rows are rechecked once it merges.

## Brain (86)

- CR251-001 [Minor, #251] `crates/grimoire-brain/src/bounded_store.rs:553` Restore the Library link when an EPUB save reuses a note.
- CR251-002 [Minor, #251] `crates/grimoire-brain/src/bounded_store.rs:626` Keep captured quotes out of Study after an ordinary Outline edit.
- CR251-003 [Minor, #251] `crates/grimoire-brain/src/bounded_store.rs:672` Remove obsolete Study cards when a writer edits an older PDF capture.
- CR250-066 [Minor, #250] `crates/grimoire-brain/src/bounded_store/placements.rs:460` Report when a legacy move appends instead of using its anchor. *(#250, recheck after it merges)*
- CR250-090 [Minor, #250] `crates/grimoire-brain/src/graph/bundle/authority.rs:1279` Reject a historical writer ID in the restore plan. *(#250, recheck after it merges)*
- CR250-087 [Minor, #250] `crates/grimoire-brain/src/graph/bundle/authority.rs:260` Enforce the byte limit on the serialized update payload. *(#250, recheck after it merges)*
- CR250-088 [Minor, #250] `crates/grimoire-brain/src/graph/bundle/authority.rs:290` Keep the source head separate from the delivered frontier. *(#250, recheck after it merges)*
- CR250-089 [Minor, #250] `crates/grimoire-brain/src/graph/bundle/authority.rs:533` Do not classify a checkpoint with new parked updates as already present. *(#250, recheck after it merges)*
- CR250-091 [Minor, #250] `crates/grimoire-brain/src/graph/bundle/export.rs:157` Clean up staging if its final sync fails. *(#250, recheck after it merges)*
- CR250-092 [Minor, #250] `crates/grimoire-brain/src/graph/bundle/export.rs:158` Enforce the no-overwrite rule at publication. *(#250, recheck after it merges)*
- CR250-093 [Minor, #250] `crates/grimoire-brain/src/graph/bundle/export.rs:163` Report when export has published but durability is uncertain. *(#250, recheck after it merges)*
- CR250-094 [Minor, #250] `crates/grimoire-brain/src/graph/bundle/export.rs:277` Report a media size mismatch as a size mismatch. *(#250, recheck after it merges)*
- CR250-095 [Minor, #250] `crates/grimoire-brain/src/graph/bundle/format.rs:255` Keep bundle file reads inside the bundle directory. *(#250, recheck after it merges)*
- CR250-067 [Minor, #250] `crates/grimoire-brain/src/graph/bundle/restore.rs:184` Remove staging on every pre-activation error. *(#250, recheck after it merges)*
- CR250-096 [Minor, #250] `crates/grimoire-brain/src/graph/bundle/restore.rs:184` Do not delete the destination before activation can succeed. *(#250, recheck after it merges)*
- CR250-097 [Minor, #250] `crates/grimoire-brain/src/graph/bundle/restore.rs:191` Distinguish an activated restore from a failed restore. *(#250, recheck after it merges)*
- CR250-098 [Minor, #250] `crates/grimoire-brain/src/graph/bundle/restore.rs:626` Hash the record bytes that validation actually parses. *(#250, recheck after it merges)*
- CR250-099 [Minor, #250] `crates/grimoire-brain/src/graph/bundle/restore.rs:695` Include graph state in the restore inspection. *(#250, recheck after it merges)*
- CR250-001 [Minor, #250] `crates/grimoire-brain/src/graph/edges.rs:56` Select the label with the highest operation ID. *(#250, recheck after it merges)*
- CR250-002 [Minor, #250] `crates/grimoire-brain/src/graph/edges/read.rs:133` Use pending item IDs, not pending edit IDs, for edge recovery. *(#250, recheck after it merges)*
- CR250-004 [Minor, #250] `crates/grimoire-brain/src/graph/edges/replay.rs:1193` Initialize the causal frontier before editing a replayed state. *(#250, recheck after it merges)*
- CR250-012 [Minor, #250] `crates/grimoire-brain/src/graph/edges/replay.rs:399` Return unresolved edges in the documented ID order. *(#250, recheck after it merges)*
- CR250-003 [Minor, #250] `crates/grimoire-brain/src/graph/edges/replay.rs:425` Do not apply incremental changes with missing dependencies. *(#250, recheck after it merges)*
- CR250-013 [Minor, #250] `crates/grimoire-brain/src/graph/edges/replay.rs:426` Reject a different command that reuses an applied operation ID. *(#250, recheck after it merges)*
- CR250-014 [Minor, #250] `crates/grimoire-brain/src/graph/edges/replay.rs:946` Undo a presence edit using its prior value. *(#250, recheck after it merges)*
- CR250-016 [Minor, #250] `crates/grimoire-brain/src/graph/fields/preview.rs:118` Check the proposal candidate limit before applying the next change. *(#250, recheck after it merges)*
- CR250-017 [Minor, #250] `crates/grimoire-brain/src/graph/fields/preview.rs:144` Report saved queries affected by entry deletion. *(#250, recheck after it merges)*
- CR250-018 [Minor, #250] `crates/grimoire-brain/src/graph/fields/preview.rs:216` Keep cancellation and the deadline active through dependency collection. *(#250, recheck after it merges)*
- CR250-019 [Minor, #250] `crates/grimoire-brain/src/graph/fields/preview.rs:365` Track dependencies for queries with a variable field. *(#250, recheck after it merges)*
- CR250-015 [Minor, #250] `crates/grimoire-brain/src/graph/fields/preview.rs:75` Restore effective memberships when previewing type reactivation. *(#250, recheck after it merges)*
- CR250-020 [Trivial, #250] `crates/grimoire-brain/src/graph/fields/store.rs:433`  Trivial *(#250, recheck after it merges)*
- CR250-021 [Minor, #250] `crates/grimoire-brain/src/graph/fields/validate.rs:698` Do not report a value as agreed without a field definition. *(#250, recheck after it merges)*
- CR250-022 [Minor, #250] `crates/grimoire-brain/src/graph/fields/validate.rs:788` Check label uniqueness after adding ID suffixes. *(#250, recheck after it merges)*
- CR250-005 [Minor, #250] `crates/grimoire-brain/src/graph/items/order.rs:142` Do not report a successful insert into an interval that cannot represent it. *(#250, recheck after it merges)*
- CR250-007 [Minor, #250] `crates/grimoire-brain/src/graph/items/replay.rs:1305` Reject a direct move of a removed placement. *(#250, recheck after it merges)*
- CR250-008 [Minor, #250] `crates/grimoire-brain/src/graph/items/replay.rs:1389` Restore placements hidden only by the item deletion. *(#250, recheck after it merges)*
- CR250-009 [Minor, #250] `crates/grimoire-brain/src/graph/items/replay.rs:1546` Do not partially apply a multi-placement command in `advance`. *(#250, recheck after it merges)*
- CR250-068 [Minor, #250] `crates/grimoire-brain/src/graph/markdown.rs:153` Include Unfiled notes in the default export. *(#250, recheck after it merges)*
- CR250-069 [Minor, #250] `crates/grimoire-brain/src/graph/markdown.rs:199` Do not publish a stage that is missing reported files. *(#250, recheck after it merges)*
- CR250-070 [Minor, #250] `crates/grimoire-brain/src/graph/markdown/filenames.rs:133` Escape Markdown link labels. *(#250, recheck after it merges)*
- CR250-071 [Minor, #250] `crates/grimoire-brain/src/graph/markdown/publish.rs:129` Check cancellation after choosing the backup path. *(#250, recheck after it merges)*
- CR250-073 [Minor, #250] `crates/grimoire-brain/src/graph/markdown/publish.rs:133` Distinguish installed output from a failed installation. *(#250, recheck after it merges)*
- CR250-077 [Minor, #250] `crates/grimoire-brain/src/graph/markdown/render.rs:1008` Avoid full-graph scans for each item in a reference export. *(#250, recheck after it merges)*
- CR250-074 [Minor, #250] `crates/grimoire-brain/src/graph/markdown/render.rs:255` Choose the canonical placement in document order. *(#250, recheck after it merges)*
- CR250-075 [Minor, #250] `crates/grimoire-brain/src/graph/markdown/render.rs:511` Keep a leading code fence in the exported note body. *(#250, recheck after it merges)*
- CR250-076 [Minor, #250] `crates/grimoire-brain/src/graph/markdown/render.rs:649` Keep invalid field values alongside agreed values. *(#250, recheck after it merges)*
- CR250-010 [Trivial, #250] `crates/grimoire-brain/src/graph/mod.rs:2`  Trivial *(#250, recheck after it merges)*
- CR250-023 [Minor, #250] `crates/grimoire-brain/src/graph/projection/codec.rs:34` Reject continuations from an earlier view even when the frontier is unchanged. *(#250, recheck after it merges)*
- CR250-026 [Minor, #250] `crates/grimoire-brain/src/graph/projection/rebuild.rs:1051` Honor cancellation before committing `ACTIVE`. *(#250, recheck after it merges)*
- CR250-024 [Minor, #250] `crates/grimoire-brain/src/graph/projection/rebuild.rs:534` Do not mark a skipped journal update as covered. *(#250, recheck after it merges)*
- CR250-027 [Minor, #250] `crates/grimoire-brain/src/graph/projection/rebuild/facts.rs:298` Emit active bindings even when their owner has no members. *(#250, recheck after it merges)*
- CR250-039 [Minor, #250] `crates/grimoire-brain/src/graph/projection/rebuild/generations.rs:1082` Clean up files when finalization or the final space check fails. *(#250, recheck after it merges)*
- CR250-032 [Minor, #250] `crates/grimoire-brain/src/graph/projection/rebuild/generations.rs:1111` Do not let an older rebuild replace a fresher active generation. *(#250, recheck after it merges)*
- CR250-028 [Minor, #250] `crates/grimoire-brain/src/graph/projection/rebuild/generations.rs:409` Do not report a reference cache as healthy when its data is not loaded. *(#250, recheck after it merges)*
- CR250-029 [Minor, #250] `crates/grimoire-brain/src/graph/projection/rebuild/generations.rs:540` Open pinned SQLite generations without a writer transaction. *(#250, recheck after it merges)*
- CR250-030 [Minor, #250] `crates/grimoire-brain/src/graph/projection/rebuild/generations.rs:812` Do not remove another manager's live staging files. *(#250, recheck after it merges)*
- CR250-031 [Minor, #250] `crates/grimoire-brain/src/graph/projection/rebuild/generations.rs:975` Retire a superseded generation when its last open attempt fails. *(#250, recheck after it merges)*
- CR250-033 [Minor, #250] `crates/grimoire-brain/src/graph/projection/rebuild/journal.rs:163` Read unpaged Loro edits before the first checkpoint. *(#250, recheck after it merges)*
- CR250-034 [Minor, #250] `crates/grimoire-brain/src/graph/projection/rebuild/journal.rs:192` Keep pinned journal updates readable through checkpoint pruning. *(#250, recheck after it merges)*
- CR250-041 [Minor, #250] `crates/grimoire-brain/src/graph/projection/reference.rs:403` Exclude bindings owned by retired types from field reads. *(#250, recheck after it merges)*
- CR250-042 [Minor, #250] `crates/grimoire-brain/src/graph/query/check.rs:648` Do not narrow a projected parent type through negation. *(#250, recheck after it merges)*
- CR250-043 [Minor, #250] `crates/grimoire-brain/src/graph/query/check.rs:652` Check comparisons after their positive bindings are known. *(#250, recheck after it merges)*
- CR250-045 [Minor, #250] `crates/grimoire-brain/src/graph/query/parser.rs:1530` Reject malformed hash literals without panicking. *(#250, recheck after it merges)*
- CR250-046 [Minor, #250] `crates/grimoire-brain/src/graph/query/parser.rs:1538` Make saved queries with note parents parse again. *(#250, recheck after it merges)*
- CR250-044 [Minor, #250] `crates/grimoire-brain/src/graph/query/parser.rs:216` Keep link literals typed when rendering a saved query. *(#250, recheck after it merges)*
- CR250-050 [Minor, #250] `crates/grimoire-brain/src/graph/query/runner.rs:138` Do not mark a final continuation page as the full result set. *(#250, recheck after it merges)*
- CR250-051 [Minor, #250] `crates/grimoire-brain/src/graph/query/runner.rs:397` Reject reuse of a seeded database path. *(#250, recheck after it merges)*
- CR250-052 [Minor, #250] `crates/grimoire-brain/src/graph/query/runner.rs:538` Enforce the configured SQLite progress interval. *(#250, recheck after it merges)*
- CR250-053 [Minor, #250] `crates/grimoire-brain/src/graph/query/runner.rs:753` Scratch budget does not bound ORDER BY sort spill. *(#250, recheck after it merges)*
- CR250-054 [Minor, #250] `crates/grimoire-brain/src/graph/query/runner.rs:849` Register cleanup before creating each rule's temp objects. *(#250, recheck after it merges)*
- CR250-059 [Minor, #250] `crates/grimoire-brain/src/graph/query/sql.rs:1806` Apply the legacy FTS candidate cap in the reference evaluator. *(#250, recheck after it merges)*
- CR250-056 [Minor, #250] `crates/grimoire-brain/src/graph/query/sql.rs:398` Reject conjunctions that exceed SQLite's join capacity. *(#250, recheck after it merges)*
- CR250-060 [Trivial, #250] `crates/grimoire-brain/src/graph/study.rs:165`  Trivial *(#250, recheck after it merges)*
- CR250-078 [Minor, #250] `crates/grimoire-brain/src/graph/study/capture.rs:399` Keep source captures card-free after conflict resolution. *(#250, recheck after it merges)*
- CR250-079 [Minor, #250] `crates/grimoire-brain/src/graph/study/replay.rs:77` Undo saved card definitions with the note text. *(#250, recheck after it merges)*
- CR250-061 [Minor, #250] `crates/grimoire-brain/src/graph/study/session.rs:170` Reject a StudyState from a different revision than the pinned read. *(#250, recheck after it merges)*
- CR250-062 [Trivial, #250] `crates/grimoire-brain/src/graph/study/session.rs:216`  Trivial *(#250, recheck after it merges)*
- CR250-080 [Minor, #250] `crates/grimoire-brain/src/graph/study/session.rs:92` Avoid rescanning the reference projection for each page of a child answer. *(#250, recheck after it merges)*
- CR250-036 [Minor, #250] `crates/grimoire-brain/src/graph/taxonomy/cycle.rs:194` Skip branches that cannot reach the requested ancestor. *(#250, recheck after it merges)*
- CR250-011 [Minor, #250] `crates/grimoire-brain/src/graph/taxonomy/replay.rs:649` Resolve hierarchies once at the end of full history replay. *(#250, recheck after it merges)*
- CR251-006 [Minor, #251] `crates/grimoire-brain/src/projection.rs:63` Invalidate the EPUB marks cache across version changes.
- CR250-037 [Minor, #250] `crates/grimoire-brain/tests/graph_items.rs:1295` Assert which commands take the delta path. *(#250, recheck after it merges)*
- CR250-081 [Trivial, #250] `crates/grimoire-brain/tests/graph_markdown.rs:1070`  Trivial *(#250, recheck after it merges)*
- CR250-063 [Minor, #250] `crates/grimoire-brain/tests/graph_rebuild.rs:363` Leave a staging file for the restart to clean up. *(#250, recheck after it merges)*
- CR250-064 [Minor, #250] `crates/grimoire-brain/tests/graph_rebuild.rs:900` Check that note 2 keeps its original placement after rebuild. *(#250, recheck after it merges)*
- CR250-065 [Minor, #250] `crates/grimoire-brain/tests/graph_rules.rs:1014` (untitled) *(#250, recheck after it merges)*

## EPUB (37)

- CR214-014 [Major, #214] `crates/grimoire-brain/src/bounded_store/epub.rs:1012` Keep the backup link present throughout a repair.
- CR214-006 [Minor, #214] `crates/grimoire-brain/src/bounded_store/epub.rs:1049` Do not commit a filing rename after the source entry changes. *(deferred on thread)*
- CR214-001 [Minor, #214] `crates/grimoire-brain/src/bounded_store/epub.rs:158` Refile the verified EPUB when no readable name survived the restore. *(deferred on thread)*
- CR214-012 [Minor, #214] `crates/grimoire-brain/src/bounded_store/epub.rs:321` Rebuild a missing backup link before rejecting a duplicate import.
- CR214-013 [Minor, #214] `crates/grimoire-brain/src/bounded_store/epub.rs:667` Report a committed import separately from a cleanup failure.
- CR251-004 [Minor, #251] `crates/grimoire-brain/src/epub_reference.rs:275` Preserve a point note that matches its source line.
- CR251-005 [Minor, #251] `crates/grimoire-brain/src/epub_reference.rs:304` Ordinary notes that begin with the marker text lose that line in Outline.
- CR214-007 [Minor, #214] `crates/grimoire-core/src/epub/archive.rs:251` Do not reject a readable EPUB because of bytes in its ZIP comment. *(deferred on thread)*
- CR214-016 [Minor, #214] `crates/grimoire-core/src/epub/archive.rs:265` Do not mistake a central directory comment for a ZIP64 locator.
- CR214-018 [Minor, #214] `crates/grimoire-core/src/epub/chapter.rs:1490` Keep table text when there are no data rows.
- CR214-019 [Minor, #214] `crates/grimoire-core/src/epub/chapter.rs:1545` Expire row spans by physical row, even when a row is short.
- CR214-017 [Minor, #214] `crates/grimoire-core/src/epub/chapter.rs:615` Keep the outer image and caption when figures are nested.
- CR214-008 [Minor, #214] `crates/grimoire-core/src/epub/chapter.rs:708` Keep ordered-list numbers when an item starts with a paragraph. *(deferred on thread)*
- CR214-020 [Trivial, #214] `crates/grimoire-core/src/epub/hostile_tests.rs:1613`  Trivial
- CR214-021 [Minor, #214] `crates/grimoire-core/src/epub/layout.rs:311` Keep keyboard selection on the caption instead of the image description.
- CR214-022 [Minor, #214] `crates/grimoire-core/src/epub/locator.rs:160` Use explicitly numbered chapters nested under parts in Contents.
- CR214-059 [Minor, #214] `crates/grimoire-core/src/epub/locator.rs:189` Keep the enclosing chapter level through numbered subsections.
- CR214-023 [Trivial, #214] `crates/grimoire-core/src/epub/mod.rs:2085`  Trivial
- CR214-024 [Minor, #214] `crates/grimoire-core/src/epub/package.rs:868` Keep non-link group headings in Contents.
- CR233-002 [Minor, #233] `crates/grimoire-core/src/epub/reading.rs:334` Reuse matcher state when rejecting partial-grapheme matches. *(deferred on thread)*
- CR214-025 [Minor, #214] `crates/grimoire-core/src/epub/reading.rs:345` Trim search text at grapheme boundaries.
- CR214-060 [Minor, #214] `crates/grimoire-core/src/epub/reading.rs:363` Keep Find responsive when rejecting matches inside one grapheme.
- CR214-009 [Minor, #214] `crates/grimoire-core/src/epub/reading.rs:52` Save a place in a figure description without using caption offsets. *(deferred on thread)*
- CR214-026 [Minor, #214] `crates/grimoire-core/src/epub/xml.rs:96` Normalize each rights XML namespace once.
- CR214-027 [Trivial, #214] `crates/grimoire-core/tests/epub_budget.rs:459`  Trivial
- CR214-036 [Minor, #214] `nixos/tests/epub-reader.nix:317` Check the draft for locked input after unlock and save.
- CR214-037 [Minor, #214] `nixos/tests/epub-reader.nix:372` Check whether the console launched a picture worker, not whether one is still running.
- CR242-014 [Minor, #242] `src/app/read/epub.rs:381` Keep Quote into draft open across screen changes. *(deferred on thread)*
- CR249-003 [Minor, #249] `src/app/read/epub.rs:765` Mark an EPUB drop as already in Library when the writer opens its existing edition.
- CR214-029 [Minor, #214] `src/app/read/epub.rs:773` Keep the staged EPUB if a typed filter lookup fails. *(outdated thread, may be fixed)*
- CR214-028 [Minor, #214] `src/app/read/epub.rs:99` Do not accept an edition from a stale filter result. *(outdated thread, may be fixed)*
- CR251-007 [Minor, #251] `src/app/read/epub_capture.rs:74` Open EPUB help from the Outline edit form.
- CR214-052 [Minor, #214] `src/epub_image.rs:100` Build the picture helper in the graphical source-run workflow. *(outdated thread, may be fixed)*
- CR214-053 [Minor, #214] `src/epub_image.rs:226` Retry pictures after a transient timeout. *(outdated thread, may be fixed)*
- CR214-054 [Minor, #214] `src/epub_image.rs:475` Make the timeout test prove that a live child was stopped. *(outdated thread, may be fixed)*
- CR251-012 [Trivial, #251] `src/ui_tests/epub_capture.rs:138`  Trivial
- CR214-057 [Minor, #214] `tests/epub_pictures.rs:796` Report unavailable memory samples as unavailable. *(outdated thread, may be fixed)*

## Read and Library (35)

- CR249-064 [Minor, #249] `crates/grimoire-brain/src/bounded_store/filing.rs:216` Verify the existing Library copy before recording a Drop receipt.
- CR249-065 [Minor, #249] `crates/grimoire-brain/src/bounded_store/filing.rs:218` Check the readable PDF when it no longer shares the backup inode.
- CR249-022 [Minor, #249] `crates/grimoire-brain/src/bounded_store/filing.rs:243` Return an error when neither attachment copy exists.
- CR249-024 [Minor, #249] `crates/grimoire-brain/src/bounded_store/filing.rs:933` Make the staged copy usable after publication rolls back.
- CR249-051 [Minor, #249] `src/app/overlays/import.rs:1110` Keep writers in Review drops when the file check stops.
- CR249-066 [Minor, #249] `src/app/overlays/import/inbox.rs:1082` Tell writers how to refresh when a selected EPUB disappears.
- CR249-055 [Minor, #249] `src/app/overlays/import/inbox.rs:1142` Find exact duplicates outside the first 120 Library editions.
- CR249-056 [Minor, #249] `src/app/overlays/import/inbox.rs:1304` Let Page Up and Page Down reach the inbox paging handler.
- CR249-057 [Minor, #249] `src/app/overlays/import/inbox.rs:1339` Return to the previous combined page.
- CR249-058 [Minor, #249] `src/app/overlays/import/inbox.rs:1546` Reuse the checked copy for metadata review.
- RB249-004 [Minor, #249] `src/app/overlays/import/inbox.rs:1685` Library Drop rows cannot be clicked.
- CR249-067 [Trivial, #249] `src/app/overlays/import/inbox.rs:1962`  Trivial
- CR249-052 [Minor, #249] `src/app/overlays/import/inbox.rs:259` Do not save a receipt file that the next scan rejects.
- CR249-053 [Minor, #249] `src/app/overlays/import/inbox.rs:285` Clear the badge when a local file changes but keeps its modification time.
- CR249-054 [Minor, #249] `src/app/overlays/import/inbox.rs:471` Bound the number of directory entries inspected, not just the number displayed.
- CR249-002 [Minor, #249] `src/app/read.rs:1104` Do not hide EPUB import review behind an open PDF.
- CR214-061 [Minor, #214] `src/app/read.rs:183` Keep pending bookmarks when switching projects. *(outdated thread, may be fixed)*
- CR214-011 [Minor, #214] `src/app/read/reader.rs:338` Resolve repeated spine paths consistently. *(deferred on thread)*
- CR251-008 [Minor, #251] `src/app/read/reader.rs:469` Ignore source-specific replies after retargeting is cancelled.
- CR233-003 [Minor, #233] `src/app/read/reader.rs:478` Keep the navigation notice when a save also fails. *(deferred on thread)*
- CR214-030 [Minor, #214] `src/app/read/reader.rs:821` Keep an End press made during resize reflow. *(outdated thread, may be fixed)*
- CR251-009 [Minor, #251] `src/app/read/reader/capture.rs:641` Do not treat a busy reader as an unresolved source.
- CR251-011 [Minor, #251] `src/app/read/reader/marks.rs:104` Open the note when the selection covers the whole mark.
- CR251-010 [Minor, #251] `src/app/read/reader/marks.rs:67` Do not draw a mark that Open source cannot locate.
- CR214-047 [Minor, #214] `src/app/read/reader/pictures.rs:186` Remove the blank image rows when decoding fails. *(outdated thread, may be fixed)*
- CR214-031 [Minor, #214] `src/app/read/reader/pictures.rs:244` Try the next visible picture when the first one cannot fit. *(outdated thread, may be fixed)*
- CR214-032 [Minor, #214] `src/app/read/reader/state.rs:42` Do not overwrite bookmarks after a failed read. *(outdated thread, may be fixed)*
- CR214-033 [Minor, #214] `src/app/read/reader/worker.rs:468` Resume the current section at the exact scan-byte limit. *(outdated thread, may be fixed)*
- CR249-043 [Minor, #249] `src/catalogue/review.rs:1050` Do not replace a nonblank Type during automatic prefill.
- CR249-044 [Minor, #249] `src/catalogue/review.rs:1064` Keep the publisher or container role with each alternative.
- CR249-061 [Minor, #249] `src/catalogue/review.rs:1128` Require a choice when the DOI matches but the ISBN conflicts.
- CR249-060 [Minor, #249] `src/catalogue/review.rs:1134` Do not prefill credits after the writer changes the DOI or ISBN.
- CR249-062 [Minor, #249] `src/catalogue/review.rs:1233` Preserve catalogue author names when the writer leaves them unchanged.
- CR249-059 [Minor, #249] `src/catalogue/review.rs:178` Reject non-audio files before showing audio review.
- CR249-042 [Minor, #249] `src/catalogue/review.rs:229` Do not label a PDF as damaged when its helper times out or stops.

## PDF (33)

- CR249-006 [Minor, #249] `src/app/read/pdf.rs:1042` Do not restore a source selection after the writer leaves its page.
- CR249-007 [Trivial, #249] `src/app/read/pdf.rs:1647`  Trivial *(outdated thread, may be fixed)*
- CR249-008 [Minor, #249] `src/app/read/pdf.rs:1699` Pan to the selected search result in Original page view.
- CR249-072 [Minor, #249] `src/app/read/pdf.rs:1944` Keep the active selection visible when saved marks fill the overlay limit.
- CR249-073 [Trivial, #249] `src/app/read/pdf.rs:2152`  Trivial
- CR249-004 [Minor, #249] `src/app/read/pdf.rs:578` Keep reattach pending until the destination page loads.
- CR249-005 [Minor, #249] `src/app/read/pdf.rs:578` Do not replace a source reference with a page the reader could not open.
- CR249-079 [Minor, #249] `src/app/read/pdf.rs:582` Document the new reattach rejection and recovery.
- CR249-070 [Minor, #249] `src/app/read/pdf.rs:877` Release the label lookup state when Esc cancels an unsent request.
- CR249-071 [Minor, #249] `src/app/read/pdf.rs:927` Tell the writer when a selection exceeds the highlight limit. *(outdated thread, may be fixed)*
- CR249-074 [Minor, #249] `src/app/read/pdf/capture.rs:170` Keep a rejected selection distinct from no selection.
- CR249-075 [Minor, #249] `src/app/read/pdf/capture.rs:349` Budget the complete record before accepting a capture.
- CR249-032 [Minor, #249] `src/app/read/pdf/capture.rs:469` Preserve quote edits when toggling line-end hyphens.
- CR249-033 [Minor, #249] `src/app/read/pdf/capture.rs:533` Include the incoming character in the byte-limit check.
- CR249-034 [Trivial, #249] `src/app/read/pdf/library.rs:244`  Trivial
- CR249-009 [Minor, #249] `src/app/read/pdf/page.rs:149` Keep the whole page visible at Fit.
- CR249-076 [Minor, #249] `src/app/read/pdf/page.rs:215` Keep rendered pixels visible during a small pan.
- CR249-010 [Minor, #249] `src/app/read/pdf/page.rs:859` Isolate the bitmap budget assertions from other tests.
- CR249-035 [Minor, #249] `src/app/read/pdf/review.rs:919` Record the Drop receipt after the duplicate choice, not before it.
- CR249-011 [Minor, #249] `src/app/read/pdf/state.rs:37` Do not overwrite PDF bookmarks after a read error.
- CR249-037 [Minor, #249] `src/app/read/pdf/text.rs:140` Keep navigation on the row that shows the caret.
- CR249-038 [Minor, #249] `src/app/read/pdf/text.rs:613` Show the caret after the last character.
- CR249-039 [Minor, #249] `src/app/read/pdf/worker.rs:209` Keep a cancelled label lookup from completing the next lookup.
- CR249-040 [Minor, #249] `src/app/read/pdf/worker.rs:254` Apply the remaining scan budget to the next page.
- CR249-041 [Minor, #249] `src/app/read/pdf/worker.rs:285` Stop adding matches after the writer cancels search.
- I246-8 [Minor, #246 (from #249)] `src/pdf_reader/protocol.rs` PDF metadata accepts Unicode format characters (Cf, e.g. U+202E); strip or reject in protocol.rs and worker.rs
- CR249-077 [Minor, #249] `src/pdf_reader/text.rs:541` Do not scan the whole page for every search hit.
- CR249-013 [Minor, #249] `src/pdf_reader/text.rs:807` Use a consistent sort order for lines without a visual box.
- CR249-014 [Minor, #249] `src/pdf_reader/text.rs:984` Search can hold the PDF reader on one page for a long time.
- CR249-015 [Minor, #249] `src/pdf_reader/worker.rs:408` Keep readable PDFs fileable when optional metadata exceeds the reply limit.
- CR249-016 [Minor, #249] `src/pdf_reader/worker.rs:427` Do not label the entire PDF image-only after sampling three pages.
- CR249-017 [Minor, #249] `src/pdf_reader/worker.rs:521` Read XMP from the active PDF catalog.
- CR249-018 [Minor, #249] `src/pdf_reader/worker.rs:678` Decode XMP entities without rescanning the rest of the field.

## other app code (25)

- CR210-001 [Major, #210] `crates/grimoire-core/Cargo.toml:37` The model-integrity audit fails with the Harper 3.2.0 lock.
- CR214-015 [Minor, #214] `crates/grimoire-core/src/citations.rs:307` Reject multiline page labels before formatting a citation.
- CR214-034 [Minor, #214] `crates/grimoire-core/src/editor.rs:55` Give cloned editors distinct revision identities.
- CR214-042 [Major, #214] `src/app/overlays/bar/mod.rs:190` Keep the View menu within its row limit when paired.
- CR214-041 [Minor, #214] `src/app/overlays/bar/mod.rs:97` Keep the book open when the writer cancels EPUB import.
- CR249-030 [Minor, #249] `src/app/overlays/bar/mod.rs:99` Keep the File menu within its twelve-row limit.
- RB249-001 [Minor, #249] `src/app/overlays/help.rs:57` Open PDF help from the PDF citation and quote previews.
- RB249-002 [Minor, #249] `src/app/overlays/menu.rs:253–254` Describe the PDF quote action in the View menu.
- CR249-031 [Minor, #249] `src/app/overlays/shelf.rs:487` Save the PDF reading place before switching projects.
- CR214-043 [Minor, #214] `src/app/overlays/sources/draw.rs:528` Show the full locator before the writer confirms.
- CR214-044 [Minor, #214] `src/app/overlays/sources/input.rs:596` Do not join separate page numbers on paste. *(outdated thread, may be fixed)*
- CR214-045 [Minor, #214] `src/app/pair.rs:188` Retry saving a closed arrangement after a write failure. *(check: file gone from development)*
- CR214-046 [Minor, #214] `src/app/pair.rs:235` Remove pair commands that cannot run on the text console. *(check: file gone from development)*
- RB248-001 [Minor, #248] `src/app/shell/draw.rs:326` Keep the manual Google Drive linking code readable in Daylight Slate.
- CR214-055 [Minor, #214] `src/main.rs:1358` Do not override a saved Ctrl-Alt-S shortcut. *(outdated thread, may be fixed)*
- CR250-086 [Minor, #250] `src/palette.rs:569` Reject incompatible actions while choosing a placement. *(#250, recheck after it merges)*
- CR248-001 [Minor, #248] `src/session_ui_tests.rs:260` Check boot requests instead of `busy`.
- I246-7 [Minor, #246 (from #248)] `src/session_ui_tests.rs` Light-theme boot-theme test cannot fail; use a recording backend, keep a dark control
- CR214-056 [Minor, #214] `src/ui.rs:222` Point writers to a visible way to open a scene. *(outdated thread, may be fixed)*
- CR249-046 [Trivial, #249] `src/ui_tests/pdf.rs:407`  Trivial
- CR249-047 [Trivial, #249] `src/ui_tests/pdf.rs:659`  Trivial
- CR249-063 [Minor, #249] `src/ui_tests/pdf_review.rs:262` Assert that Esc closes the preview and then the review.
- CR249-078 [Minor, #249] `src/ui_tests/pdf_review.rs:469` Make the race test exercise the stale reply before saving.
- CR249-019 [Minor, #249] `tests/pdf_reader.rs:701` Run the real metadata test when PDFium is compiled in.
- CR214-058 [Minor, #214] `tests/test_isolation.rs:94` Fail the guard when source enumeration fails. *(outdated thread, may be fixed)*

## Outline and Brain UI (17)

- CR242-012 [Minor, #242] `src/app/outline.rs:1065` Keep a newer Ctrl+Alt+Tab focus choice when an open is queued. *(deferred on thread)*
- CR249-027 [Minor, #249] `src/app/outline.rs:1274` Route clipboard input to the PDF source form.
- CR249-028 [Minor, #249] `src/app/outline.rs:1520` Resolve the existing review before opening a source.
- RB249-003 [Minor, #249] `src/app/outline.rs:274` Preserve unsaved PDF source edits across date changes.
- RB251-002 [?, #251] `src/app/outline.rs:327` Keep unfinished EPUB edits across the date change.
- RB251-001 [?, #251] `src/app/outline.rs:386–392` Route Undo and Redo to the EPUB edit form.
- CR250-082 [Minor, #250] `src/app/outline.rs:586` Keep the edited placement selected after saving. *(#250, recheck after it merges)*
- CR250-083 [Minor, #250] `src/app/outline.rs:636` Document the numbered location keys in Every key. *(#250, recheck after it merges)*
- RB251-003 [?, #251] `src/app/outline.rs:851–859` Recognize the EPUB form as an active desk editor.
- CR242-011 [Minor, #242] `src/app/outline.rs:873` Prepare Study before switching to it after a failed restore. *(deferred on thread)*
- CR214-038 [Minor, #214] `src/app/outline.rs:928` Prepare project notes again when the Outline slot changes.
- CR214-010 [Minor, #214] `src/app/outline.rs:936` Keep Outline beside Write usable after closing a pair. *(deferred on thread)*
- CR214-039 [Minor, #214] `src/app/outline.rs:972` Keep the open Outline prompt when pairing views.
- CR214-040 [Minor, #214] `src/app/outline.rs:983` Cancel a queued quote when closing the Read companion.
- CR249-029 [Minor, #249] `src/app/outline/commands.rs:258` Do not report a recoverable PDF as unresolved.
- CR250-084 [Minor, #250] `src/app/outline/placements.rs:518` Reject a numbered location if its placement is gone. *(#250, recheck after it merges)*
- CR250-085 [Minor, #250] `src/app/outline/placements.rs:593` Record Undo before reloading the list after a successful placement. *(#250, recheck after it merges)*

## help and docs (12)

- CR210-002 [Minor, #210] `CHANGELOG.md:20` Editor-only sources lose their title when the author is suppressed.
- RB247-001 [Minor, #247] `CHANGELOG.md:99–100` Remove the obsolete Foot description.
- RB242-002 [Minor, #242] `assets/help/04-focus-mode.md:27` Document typewriter scrolling for larger layouts.
- RB242-005 [Minor, #242] `assets/help/04-focus-mode.md:27` Include larger layouts in the typewriter guidance.
- RB242-004 [Minor, #242] `assets/help/04-focus-mode.md:27–28` Describe typewriter scrolling for larger layouts.
- RB242-006 [Minor, #242] `assets/help/04-focus-mode.md:29` Describe typewriter scrolling for larger layouts.
- RB242-001 [?, #242] `assets/help/22-on-disk.md:71` Update the documented layout save location.
- CR249-001 [Minor, #249] `assets/help/24-every-key.md:125` Describe the overflow-dependent navigation keys.
- RB214-001 [?, #214] `assets/help/24-every-key.md:18–23` Qualify the global shortcuts that change inside an EPUB.
- CR249-020 [Minor, #249] `assets/help/27-the-menu.md:23` Tell writers to return to Library before reviewing drops.
- CR249-025 [Minor, #249] `docs/keyboard-reference.html:130` Limit the `s` instruction to PDF and audio review.
- CR214-035 [Minor, #214] `docs/superpowers/specs/2026-12-04-epub-reader-and-side-by-side-design.md:331` Distinguish the 500 ms deadline from the time to finish the picture job.

## Wayland and desk (9)

- CR249-045 [Minor, #249] `src/display/desk.rs:1252` Use the current pointer position on the first click in an inactive Read tile.
- CR214-048 [Minor, #214] `src/display/desk.rs:256` Keep a newer Close when an older layout request fails. *(outdated thread, may be fixed)*
- RB242-003 [Minor, #242] `src/display/desk.rs:475` Remember the open EPUB in a saved Read-only layout.
- CR214-049 [Major, #214] `src/display/desk.rs:585` Do not save focus on a view the writer just replaced. *(outdated thread, may be fixed)*
- CR214-050 [Major, #214] `src/display/desk.rs:611` Keep keyboard focus in the visible editor in full-screen Write. *(outdated thread, may be fixed)*
- CR242-015 [Minor, #242] `src/display/desk.rs:620` Do not restore an EPUB that the writer already closed. *(deferred on thread)*
- CR242-013 [Minor, #242] `src/display/desk.rs:670` Clear the save error when the EPUB retry succeeds. *(deferred on thread)*
- CR214-051 [Minor, #214] `src/display/sway.rs:278` Read the primary tile’s width after swapping the containers. *(outdated thread, may be fixed)*
- CR242-016 [Minor, #242] `src/display/sway.rs:467` Keep the divider movable when an unchanged edge falls between two share values. *(deferred on thread)*

## Carry-over bugs (8)

- I244 [Bug, #244] `crates/wros-wayland/src/client.rs` Wayland client: keyboard and pointer capability removal is not handled
- I192 [Bug, #192] `crates/wros-wayland/src/client.rs` The pointer is slow for the first seconds after start-up (recheck under sway first; may already be gone)
- I186 [Bug, #186] `nixos/scripts/wros-update-engine.py` Retry firmware cleanup after an update proves it starts (updater, root, sensitive)
- I187 [Bug, #187] `nixos/scripts/wros-update-engine.py` Walk update bundles through open directories, so a swapped folder cannot redirect the root checker (root, sensitive)
- I188 [Bug, #188] `nixos/scripts/wros-update-engine.py` A failed update at restart hangs on the error instead of starting the running version (updater, sensitive)
- I191 [Bug, #191] `nixos/scripts/wros-update-engine.py` A failed install leaves its generation behind and blocks later boot menus (updater, sensitive)
- I185 [Bug, #185] `nixos/scripts/wros-update-engine.py` Read firmware sticks without kernel filesystem mounts (root, sensitive, large; the firmware helper may live elsewhere)
- I243 [Bug, #243] `src/console_lock.rs` Sleep: Grimoire resumes and reports unlocked before the real unlock (lock code, sensitive)

## NixOS and scripts (5)

- CR249-048 [Minor, #249] `os/scripts/wros-backup:1958` Keep Drive pagination stable when files leave the inbox.
- CR249-049 [Minor, #249] `os/scripts/wros-backup:2070` Library Drop can file a copy that was never checked against a Drive MD5.
- CR249-026 [Minor, #249] `os/scripts/wros-backup:2075` Tell the writer when Drive verification needs reauthorization.
- CR249-050 [Minor, #249] `os/scripts/wros-backup:2092` Clear the offline status after a verified Drive retry.
- CR217-001 [Minor, #217] `tools/pdf-bakeoff/src/main.rs:97` Keep horizontal line breaks in the vertical-text fix. *(deferred on thread)*

Already fixed and waiting for the owner's laptop check (not in this pass): #183, #184, #193, #194, #195, #197, #198, #199, #200, #201, #202, #204.
