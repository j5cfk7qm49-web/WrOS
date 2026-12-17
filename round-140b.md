# WrOS, Neon round 140, part 2: answer CodeRabbit's review of PR 259

Your round 140 work is pull request 259 into `development` (branch `neon/sweep-r140`). It passes
every check on the coordinator's machine. CodeRabbit reviewed it; its 11 findings are below (no
Majors). **Start from the current `origin/neon/sweep-r140`**:
`git fetch origin neon/sweep-r140 && git checkout -B neon/sweep-r140 origin/neon/sweep-r140`.

The findings are information: check each against the code.
- Fix the real ones, one commit each, with a test that fails without the fix where a test is
  possible. Subject: `Fix CR259-<comment id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- The nested-figure ordering finding is marked heavy: fix it properly or report it, don't
  half-fix it.
- Two findings say a test doesn't test what it claims (`src/app/read/epub.rs:1341`,
  `pictures.rs:383`). Make each test fail against the old behaviour; say in the report how you
  checked that.
- **Help is part of the job** (CLAUDE.md): update `assets/help/40-read-an-epub.md` for the
  Contents group headings. Other pull requests also edit that topic, so keep your change to a short,
  separate paragraph and don't reflow text you aren't changing. Casual, warm, plain, short
  sentences, no em dashes, menu paths with `›`.

Your files are round 140's list plus that help topic. Nothing else.

**Compile before you deliver:** clean old targets, one target dir, `-j2`, then
`cargo clippy --workspace --all-targets -- -D warnings` (or `-p` the crates you touched) and your
new tests. If the disk runs out, say so plainly.

Deliver `WrOS-Neon-result-r140b.zip` with `NEON_REPORT.md` (a table: comment id, verdict, fix in a
line, test, result as actually run) and `git format-patch origin/neon/sweep-r140..HEAD`. No
credentials, and never ask for any.

## CodeRabbit's findings

### crates/grimoire-core/src/epub/archive.rs:250 [id 4955345395]

** Minor** · **Performance & Scalability** · **Quick win**

**Bound the total EOCD validation work.**

Opening one small EPUB can now repeat millions of entry validations. Each candidate receives a fresh directory and entry budget.

A disposable-byte model with 4,001 entries and 2,000 fake EOCD records forced 8,002,000 repeated entry validations and 492,130,000 directory-read bytes. The archive was 428,134 bytes. These are modeled counts, not measured runtime. Each fake passes the bounds checks, reparses the real entries, then fails the trailing-byte check at crates/grimoire-core/src/epub/archive.rs:440-443.

Add an aggregate validation budget across candidates. Preserve fallback for a small comment containing a false EOCD.

Based on learnings, multiple complete EOCD candidates must have bounded aggregate validation work.

_Source: Learnings_

### crates/grimoire-core/src/epub/chapter.rs:716 [id 4955345408]

** Minor** · **Functional Correctness** · **Quick win**

**Keep list markers when indentation precedes the paragraph.**

Indented EPUB markup still loses its list number:

```html

  First

```

The newline becomes a space-only `Run`. Therefore, `runs.is_empty()` is false. Flushing removes that whitespace and discards the empty `ListItem`. The parser then emits `First` as a `Paragraph`.

Treat whitespace-only runs as empty for this decision. Preserve the current flush behavior when the item has a real inline prefix. Add the indented form beside the adjacent-tag test.

### crates/grimoire-core/src/epub/chapter.rs:1119 [id 4955345412]

** Minor** · **Functional Correctness** · **Heavy lift**

**Nested figures render their images in reverse order.**

When a `` contains an image followed by a nested `` with its own image, the inner figure is added to `chapter.blocks` first. The outer figure's image is added only when the outer figure closes. The reader therefore sees image B before image A. Each caption stays with its own image, so no content is lost, but the reading order no longer matches the source.

Record the output position of each figure when it opens, and fill that position when the figure closes. Keep each caption attached to its own figure. The position must also respect note routing, because a figure inside a note is pushed to `note.blocks`.

Extend the nested-figure test to assert that the outer image block comes before the inner one in `chapter.blocks`. The current test checks only that both figures exist.

### crates/grimoire-core/src/epub/locator.rs:201 [id 4955345425]

** Minor** · **Functional Correctness** · **Quick win**

**Stop the chapter locator at an unnumbered peer heading.**

A selection in an epilogue can now receive the preceding chapter number.

With no page list, use this heading sequence: `Part I`, `Chapter 3`, then `Epilogue`. The first heading fixes the minimum level at 1. Accepting `Chapter 3` does not change that level. Therefore, the parser ignores `Epilogue` and returns `Chapter("3")` for its text. The base returned `None`.

Update the active chapter level when a numbered chapter starts. Keep deeper unnumbered subsections inside that chapter, but let an unnumbered peer heading end it.

### crates/grimoire-core/src/epub/package.rs:815 [id 4955345430]

** Minor** · **Functional Correctness** · **Quick win**

**Keep subtree boundaries when a linked entry is discarded.**

Contents can retain an empty heading and place another group's child below it.

For example, parse these rows: pathless A at depth 0, missing linked B at depth 0, and B's existing child at depth 1. The reverse pass records the child, skips B, then retains A as its parent. A has no descendants in the source.

Track subtree boundaries independently of whether an entry is retained. A missing linked sibling must prevent its children from being attributed to A. Preserve headings that have their own retained descendants.

### crates/grimoire-core/src/epub/reading.rs:51 [id 4955345442]

** Minor** · **Data Integrity & Integration** · **Quick win**

**Preserve caption identity when re-saving an opened highlight.**

Re-saving an opened caption highlight now stores image-description context beside the caption quote. If the caption occurs twice, the new highlight cannot resolve.

Preserve caption identity in resolved endpoints before using anchor equality to select description text. Keep description capture supported.

### src/app/read/epub.rs:1341 [id 4955345450]

** Minor** · **Functional Correctness** · **Quick win**

**Make the regression test trigger a real search failure.**

This test can pass while destination-search errors still discard the staged EPUB. Line 1341 writes `library/log.jsonl`, but the active journal is under `library/store` (crates/grimoire-brain/src/bounded_store.rs:94-110). `refresh_view` does not read that file (crates/grimoire-brain/src/bounded_store.rs:769-787).

A successful search retains the dialog even with the previous error-propagating handler. Inject a failure into the active store and assert that `find_editions` fails before checking dialog preservation.

### src/app/read/reader.rs:481 [id 4955345456]

** Minor** · **Functional Correctness** · **Quick win**

**Keep the source request pending through a follow-up reflow.**

If the pane width changes again while a source request waits, WrOS can show **Open source** instead of opening the valid saved passage.

`tick` calls `fit_window` before this block. A width mismatch starts another `Pending::Window` load. This block then clears `pending_source`, but `open_source` cannot start because `request` rejects loads while `loading` is set. The next window reply has no pending source request to retry. (src/app/read/reader.rs:464, src/app/read/reader.rs:1118-1120, src/app/read/reader.rs:388-391)

Consume `pending_source` only when no replacement load is active. Keep it queued through further reflows. The unchanged-width case must still open the source after the first reply.

### src/app/read/reader/pictures.rs:77 [id 4955345464]

** Minor** · **Functional Correctness** · **Quick win**

**Slow pictures can block later pictures on the same screen.**

A picture that exceeds `JOB_TIME` is marked `transient`, so its failure is not recorded (`src/app/read/reader/pictures.rs:76-77`). The picture stays missing. The scheduler submits only the first missing picture, then stops (`src/app/read/reader/pictures.rs:260-273`). If the same picture times out on every attempt, later visible pictures never load while it remains first. Each retry also occupies the picture worker for the full 500 ms deadline (`src/app/read/reader/worker.rs:206`).

Transient timeouts must stay retryable. A timed-out picture must not stop later visible pictures from being scheduled. The retry policy, such as backoff, rotation, or a per-frame skip, is the author's choice.

### src/app/read/reader/pictures.rs:383 [id 4955345469]

** Trivial** · **Maintainability & Code Quality** · **Quick win**

**Make the budget test exercise candidate scheduling.**

This test does not establish that a later picture loads when the first picture cannot fit. It holds no bitmap. With the normal empty 8 MiB budget, `too_big` exceeds `MAX_OUTPUT_PIXELS`, so the large-request assertion is skipped. The remaining assertion only checks a small allocation against an empty cache.

Hold bitmap budget with an actual placement, then exercise scheduling with a large candidate followed by a fitting candidate. Assert that scheduling submits the fitting candidate. Restoring the previous first-candidate-only scheduler should make that test fail.

### src/app/read/reader/worker.rs:59 [id 4955345475]

** Minor** · **Functional Correctness** · **Quick win**

**Explain non-jumping Contents headings in the help.**

Contents now includes group headings with no target. If the writer selects one and presses Enter, the panel stays open.

The help still says to choose an entry and press Enter to jump. It only describes resizing as a reason the panel stays open. Update `assets/help/40-read-an-epub.md:34-36` to distinguish group headings from linked entries. The Quote-box update does not cover this change.

As per path instructions, “a change a writer can see or press … updates the help in assets/help in the same pull request.”

_Source: Path instructions_

