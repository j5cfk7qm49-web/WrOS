# WrOS, Neon round 140, part 3: answer CodeRabbit's second review of PR 259

Your round 140 work is pull request 259 into `development` (branch `neon/sweep-r140`). It passes
every check on the coordinator's machine, including your part 2 fixes. CodeRabbit reviewed it
again; its 3 findings are below, plus one architecture note (no Majors). **Start from the current
`origin/neon/sweep-r140`**:
`git fetch origin neon/sweep-r140 && git checkout -B neon/sweep-r140 origin/neon/sweep-r140`.

The findings are information: check each against the code.
- Fix the real ones, one commit each, with a test that fails without the fix where a test is
  possible. Subject: `Fix CR259-<comment id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- The figure-order finding touches your part 2 nested-figure fix: keep the nested-figure order and
  note routing working, and add a test for a paragraph followed by an image inside one figure.
- The architecture note (picture retries crowding out a later picture) is marked trivial. Fix it
  only if it's small and safe (for example, first attempts go before retries); otherwise explain in
  the report.
- No help change is expected; if a fix changes what a writer sees, update
  `assets/help/40-read-an-epub.md` in a short, separate line.

Your files are round 140's list plus that help topic. Nothing else.

**Compile before you deliver:** clean old targets, one target dir, `-j2`, then
`cargo clippy --workspace --all-targets -- -D warnings` (or `-p` the crates you touched) and your
new tests. If the disk runs out, say so plainly.

Deliver `WrOS-Neon-result-r140c.zip` with `NEON_REPORT.md` (a table: comment id, verdict, fix in a
line, test, result as actually run) and `git format-patch origin/neon/sweep-r140..HEAD`. No
credentials, and never ask for any.

## CodeRabbit's findings

### crates/grimoire-core/src/epub/chapter.rs: [id 4957682839]

** Minor** · **Functional Correctness** · **Quick win**

**Keep introductory text before its picture.**

With `Explanation before image`, WrOS now displays the picture before the paragraph. Line 626 reserves the figure block before parsing its children. The paragraph then appends after that slot, and figure completion replaces the earlier slot. Layout preserves this order (crates/grimoire-core/src/epub/layout.rs:732-761).

Previously, the paragraph preceded the figure. Preserve preceding child blocks when choosing the figure slot. Keep the nested-figure ordering and note-routing fixes.

### crates/grimoire-core/src/epub/package.rs: [id 4957682844]

** Minor** · **Functional Correctness** · **Quick win**

**Preserve subtree boundaries when an href cannot resolve.**

Contents can show a chapter under an unrelated heading. This occurs when an empty pathless heading precedes a sibling with an external, missing, or blank href and that sibling has a valid child.

This condition drops the sibling before `usable_navigation` can preserve its boundary. The filter then treats the child as a descendant of the preceding heading. The reader displays that incorrect grouping (src/app/read/reader/worker.rs:50-67).

Preserve the list-item boundary before discarding the unresolved anchor. Keep the anchor non-navigable. The new missing-file test does not cover this case because `missing.xhtml` resolves to a path.


### src/app/read/epub.rs:494 [outside the diff, no comment id; use id 6385627282-scroll]

** Minor** · **Functional Correctness** · **Quick win**

**Block wheel input to the reader behind an import dialog.**

After starting Add an EPUB, wheel input over the import review moves the hidden book. Canceling the review then returns the writer to a different reading position.

Keeping book is correct, but Read::scroll still forwards wheel input whenever book exists (src/app/read.rs:308-312). The import completion clears Overlay before opening Review (src/app/overlays/import/epub.rs:175-178). Reader::scroll checks only its own panel, so it changes and saves the hidden reading position (src/app/read/reader.rs:659-669; src/app/read/reader.rs:708-732).

Keep the preserved book. Add an active EPUB-dialog guard before forwarding wheel input in Read::scroll. Normal reading must still scroll after the dialog closes.

### Architecture note [use id 6385627282-arch]

** Trivial**

The picture scheduler now shares one decode slot between first attempts and retries, but does not give first attempts priority. When several earlier visible pictures repeatedly time out and their combined work outlasts the cooldown, an earlier retry can be eligible at every scheduling turn. A later picture that could decode successfully can therefore remain unscheduled at stable viewport bounds. The single-timeout case is improved, but the merge-base scheduler skipped each timed-out picture at those bounds, so the later picture could get a turn after the earlier failures. Per-attempt deadlines still contain individual jobs; changing the viewport to exclude the slow pictures removes this source of contention.
