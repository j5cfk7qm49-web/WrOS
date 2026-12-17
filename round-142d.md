# WrOS, Neon round 142 part 4: Astra's review of your work

Your rounds 141 and 142 are now one pull request, 258 into `development` (branch
`neon/sweep-r142`, round 141 merged in). It passes every check on the coordinator's machine and
CodeRabbit's reviews. Astra (a separate reviewer) then read Neon's rounds line by line and found the
Majors below. Some come from earlier fixes, so treat them as regressions to close properly.
**Start from the current `origin/neon/sweep-r142`**:
`git fetch origin neon/sweep-r142 && git checkout -B neon/sweep-r142 origin/neon/sweep-r142`.

The findings are information: check each against the code.
- Fix the real ones, one commit each, with a test that fails without the fix (each finding names
  the test it wants). Subject: `Fix <finding id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every earlier fix and its test working.
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes).

Your files: `src/app/study.rs`, `src/study_ui_tests.rs`, the `refresh_study` call in `src/app/outline.rs` if you must, and the Study help (`assets/help/43-outline-notes.md` Study lines only). Nothing else. Another Neon session is fixing the PDF reader (`src/app/read/pdf*`, `src/pdf_reader`, `open_selected_pdf_source`) on the same
branch at the same time, so stay inside your files. **Do not touch `apps/mobile`.**

**Compile before you deliver:** clean old targets, one target dir, `-j2`, then
`cargo clippy --workspace --all-targets -- -D warnings` and your new tests plus the existing tests
of the modules you touched. If the disk runs out, say so plainly.

Deliver `WrOS-Neon-result-r142d.zip` with `NEON_REPORT.md` (a table: finding id, verdict, fix in a
line, test, result as actually run) and `git format-patch origin/neon/sweep-r142..HEAD`. No
credentials, and never ask for any.

## Astra's findings

### NREV-142-002 · Major · real
src/app/study.rs:254–302 refresh replaces the active editor whenever versions change. In Solo edit a card conflict, switch to Write without saving, import another version of the same item, then switch back to Study. outline.rs:1270 calls refresh_study directly and drops the draft. This bypasses the Enter failure path covered by CR253-039.

Keep the editor and compatible pick during refresh for the same item, including view switches. Require review before saving against changed versions. Adapt the three-peer fixture to switch away and back across the third import without pressing Enter. Verify the new version is listed and e restores the exact draft.

