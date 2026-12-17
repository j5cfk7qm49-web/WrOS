# WrOS, Neon round 140, part 5: Astra's review of your work

Your round 140 work is pull request 259 into `development` (branch `neon/sweep-r140`, round 143
merged in). Your part 4 fixes are applied: the coordinator confirmed both new tests fail without
them. Astra (a separate reviewer) then read Neon's rounds line by line and found the two Majors
below. **Start from the current `origin/neon/sweep-r140`**:
`git fetch origin neon/sweep-r140 && git checkout -B neon/sweep-r140 origin/neon/sweep-r140`.

The findings are information: check each against the code.
- Fix the real ones, one commit each, with a test that fails without the fix (each finding names
  the test it wants). Subject: `Fix <finding id>: <what changed>`.
- **Show the test failing first:** run each new test before your fix and put the failure line in
  the report.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every earlier fix and its test working, including part 4's note-image and Contents
  boundary fixes and the deferred figure slot.
- If a fix changes what a writer sees or is told, update `assets/help/40-read-an-epub.md` in the
  same commit (casual, plain, short sentences, no em dashes).

Your files: `crates/grimoire-core/src/epub/chapter.rs` (and its tests), `src/app/read/reader.rs`,
`src/app/read/reader/{capture,marks,worker}.rs`, their tests, and that help topic. Nothing else.
**Do not touch `apps/mobile`.**

**Compile before you deliver:** clean old targets, one target dir, `-j2`, then
`cargo clippy --workspace --all-targets -- -D warnings`, your new tests, the `epub` tests in
grimoire-core and the reader tests in the `grimoire` binary. If the disk runs out, say so plainly.

Deliver `WrOS-Neon-result-r140e.zip` with `NEON_REPORT.md` (a table: finding id, verdict, fix in a
line, test, failure before the fix, result after, as actually run) and
`git format-patch origin/neon/sweep-r140..HEAD`. No credentials, and never ask for any.

## Astra's findings

### NREV-140-001 · Major · real
src/app/read/reader.rs:472–485 Reader::tick, reader/capture.rs:637–648 begin_source, reader/marks.rs:187–199 marks_key. Open highlight A with m Enter. While its chapter loads, use m Down Enter for B. The marks list remains available. B replaces self.source and sets pending_source. The exact reply for A sees a nonempty source, so show_source clears B and selects A. The deferred branch consumes the flag without ever loading B. The writer can quote the wrong passage.

Skip applying the old resolution when a newer source is queued. Preserve the queued request through follow-up window loads, then resolve it. Keep Esc cancellation working. In reader.rs issue two marks_key Enter requests for different exact highlights before polling the worker. Settle the reader and assert the second passage is selected and no recovery panel is open. Repeat with an unresolved first locator.

### NREV-140-002 · Major · real
crates/grimoire-core/src/epub/chapter.rs:519,1291,1404. Opening a chapter with a 768 KiB ASCII id on `<pre>` and 4,000 repetitions of `x<img/>` can exhaust the laptop. handle_image_element retains ActivePre and clones its NodeAnchor into each preceding text block. The id alone occupies about 2.93 GiB before layout. The 4 MiB normalization budget charges the id at entry but misses these copies. flush_active_into repeats the pattern.

Charge the block and owned anchor data before both copies or share the storage. Test parse_xhtml_chapter with a 512 KiB id and ten splits. Expect NormalizedItemBytes before materializing all ten copies, and success with a short id.

