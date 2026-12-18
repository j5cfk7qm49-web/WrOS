# WrOS, Neon round 160b: the EPUB reopen test selects one letter short

A full local test run found that your round 160 assertion (e41657ea, CR251-012) fails:

`ui_tests::epub_capture::epub_capture_opens_its_source_and_every_unsure_case_asks_the_writer`,
`src/ui_tests/epub_capture.rs:21` (inside `assert_selected_in_bank_paragraph`): left `"The tid"`,
right `"The tide"`.

**Start from the current branch:** `git fetch origin neon/sweep-r160 && git checkout -B neon/sweep-r160 origin/neon/sweep-r160`.

Work out which is wrong:
- **Your test helper** `epub_selection_text` (`src/app/read/epub.rs`) slices
  `block[start.byte_offset..end.byte_offset]`. If the reader's selection end is **inclusive** (the
  cursor sits on the last selected character), the helper must extend `end` past that character.
  Compare with how real code uses `selection_context()`: `src/app/read/epub.rs` around line 573
  (saving a highlight) and `src/app/read/reader.rs` around line 1903.
- **Or the reopen itself** really selects one character too few. Then that's a bug in reopening a
  saved highlight: fix it, and say what a writer would have seen.

Explain the evidence in the report. One commit. No saved-format changes. Build with
`cargo check -j2 -p grimoire-tui --tests` (`CARGO_TARGET_DIR=/tmp/target-r160b`, `CARGO_INCREMENTAL=0`,
debug info off) only if `df -h /` shows 2 GB free; paste the last lines. Deliver
`WrOS-Neon-result-r160b.zip` (Python's `zipfile`) with `NEON_REPORT.md` and
`git format-patch origin/neon/sweep-r160..HEAD`. No credentials.
