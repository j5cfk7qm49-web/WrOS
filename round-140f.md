# WrOS, Neon round 140, part 6: two CodeRabbit findings that are still open

Your round 140 work is pull request 259 into `development` (branch `neon/sweep-r140`). Everything
else is done and reviewed: CodeRabbit's latest review has no Majors, and every check passes on the
coordinator's machine. Two older CodeRabbit threads are still open, because CodeRabbit checked your
earlier fixes for them (part 2, commits `b9e68579` and `82f46a42`) and said they don't cover the
finding. The pull request can't merge until both are closed. **Start from the current
`origin/neon/sweep-r140`**:
`git fetch origin neon/sweep-r140 && git checkout -B neon/sweep-r140 origin/neon/sweep-r140`.

The findings are information: check each against the code.
- Fix each one, one commit each. Subject: `Fix CR259-<comment id>: <what changed>`.
- **Show the test failing first:** run each new or changed test without the fix (for the second,
  with the old first-candidate-only scheduling) and put the failure line in the report.
- Keep every earlier fix and its test working.
- If a fix changes what a writer sees, update `assets/help/40-read-an-epub.md` in the same commit.

Your files: `src/app/read/reader/capture.rs`, `src/app/read/reader/pictures.rs`,
`src/app/read/reader.rs` (tests only, if you need them), `crates/grimoire-core/src/epub/reading.rs`,
and their tests. Nothing else. **Do not touch `apps/mobile`.**

**Compile before you deliver:** clean old targets, one target dir, `-j2`, then
`cargo clippy --workspace --all-targets -- -D warnings`, your tests, and the reader tests in the
`grimoire` binary. If the disk runs out, say so plainly.

Deliver `WrOS-Neon-result-r140f.zip` with `NEON_REPORT.md` (a table: comment id, verdict, fix in a
line, test, failure before the fix, result after, as actually run) and
`git format-patch origin/neon/sweep-r140..HEAD`. No credentials, and never ask for any.

## The findings

### [id 4955345442]
`crates/grimoire-core/src/epub/reading.rs`, line 51
** Minor** · **Data Integrity & Integration** · **Quick win**
**Preserve caption identity when re-saving an opened highlight.**
Re-saving an opened caption highlight now stores image-description context beside the caption quote. If the caption occurs twice, the new highlight cannot resolve.
Preserve caption identity in resolved endpoints before using anchor equality to select description text. Keep description capture supported.

**CodeRabbit on the earlier fix:**
Re-saving an opened caption highlight can still produce a locator that fails to reopen when the caption is duplicated.
The change updates `reading::position`, but highlight resolution uses a separate `position` function in `src/app/read/reader/capture.rs` at Line 282. That function still returns the figure block anchor for caption endpoints. The new test exercises `Place::resolve`, not the highlight-resolution path.
Please update the highlight resolver and add a round-trip test with duplicate captions. I’m not marking this finding as addressed.

### [id 4955345469]
`src/app/read/reader/pictures.rs`, line null
** Trivial** · **Maintainability & Code Quality** · **Quick win**
**Make the budget test exercise candidate scheduling.**
This test does not establish that a later picture loads when the first picture cannot fit. It holds no bitmap. With the normal empty 8 MiB budget, `too_big` exceeds `MAX_OUTPUT_PIXELS`, so the large-request assertion is skipped. The remaining assertion only checks a small allocation against an empty cache.
Hold bitmap budget with an actual placement, then exercise scheduling with a large candidate followed by a fitting candidate. Assert that scheduling submits the fitting candidate. Restoring the previous first-candidate-only scheduler should make that test fail.

**CodeRabbit on the earlier fix:**
The test now checks that `select_candidate` picks the smaller picture. It does not check that `Pictures::frame` submits that picture to the worker. A first-candidate-only regression in `frame` could still pass the test.
Please test worker submission through `frame` and check that the test fails with first-candidate-only scheduling. I’m not marking the finding as addressed yet.

