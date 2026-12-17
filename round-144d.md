# WrOS, Neon round 144d: one EPUB highlight fix for PR 260

PR 260 (`neon/sweep-r144`) is green and nearly ready. CodeRabbit found one real problem left, in the
round 144c change that made a figure's caption win over its generated description.

**Start from the current `origin/neon/sweep-r144`**:
`git fetch origin neon/sweep-r144 && git checkout -B neon/sweep-r144 origin/neon/sweep-r144`.
Change only `src/app/read/reader/capture.rs` (and its tests).

## The finding (CodeRabbit on PR 260, `src/app/read/reader/capture.rs:202`, Minor)

`endpoint_candidates` (around line 189) checks only the saved endpoint's `before` and 24-character
`excerpt`. When the caption matches those, it returns at once and never offers the description.
But the caption can match that start and still fail the *whole* highlight. Then a saved
description highlight resolves to nothing and its mark is placed as `Lost`, though the EPUB never
changed.

Example to turn into the test: let `A` be 24 ASCII `a`. Two figures have alt text `A + "X"`. The
first figure's caption is `"[Image: " + A + "Y]"`, the second's is `"Other"`. Select the first `a`
through the `X` in the first figure's generated description and save. The caption matches the
start point's `before` and `excerpt`, so the description candidate is dropped; the caption then
fails the end of the span (it ends in `Y]`, not `X]`); recovery finds two descriptions and gives
up; the mark is `Lost`.

**Change:** keep both candidates (caption and description) from `endpoint_candidates`, and decide
only once the whole span is checked (around lines 142-166 and 215-279): if both the caption and the
description match the complete highlight, prefer the caption, as 144c intended; if only one does,
use that one. Keep the saved highlight format exactly as it is (no new field), and keep 144c's test
for a caption that repeats its description green.

**Test:** `rc36_cr260_caption_prefix_keeps_description_candidate` with the example above, asserting
the mark is placed on the description, not `Lost`. Show it failing before the fix if you can build;
if the disk is short, say what it should print on the old code.

## Building, and the shared disk

All Neon sessions share one sandbox disk of about 4 GB. This file is in the app, so don't link the
`grimoire-tui` test binary or run workspace clippy. Run `cargo fmt --all --check` and read carefully;
the coordinator runs the full checks. Never touch another session's `/tmp` folders.

Deliver `WrOS-Neon-result-r144d.zip` (Python's `zipfile`) with `NEON_REPORT.md` (finding, verdict,
fix in a line, test, failure before the fix, checks run) and
`git format-patch origin/neon/sweep-r144..HEAD`. No credentials, and never ask for any.
