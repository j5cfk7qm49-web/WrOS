# WrOS, Neon round 144, part b: the EPUB note draft and picture-description highlights

Rounds 140 and 143 are merged into `development` (pull request 259). Astra (a separate reviewer)
kept reading Neon's areas line by line and found the Majors below, so they're a new round on a new
branch, `neon/sweep-r144`, cut from `development`. **Start from the current
`origin/neon/sweep-r144`**:
`git fetch origin neon/sweep-r144 && git checkout -B neon/sweep-r144 origin/neon/sweep-r144`.

The findings are information: check each against the code.
- Fix the real ones, one commit each, with a test that fails without the fix (each finding names
  the test it wants). Subject: `Fix <finding id>: <what changed>`.
- **Show the test failing first:** run each new test before your fix and put the failure line in
  the report.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working.
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes, menu paths with `›`).

Your files: `src/app/read/epub.rs`, `src/app/read/epub_capture.rs`, `src/app/read/reader.rs`, `src/app/read/reader/*.rs`, `src/display/desk.rs` (only if the setup deferral needs it), `crates/grimoire-core/src/epub/{layout,reading}.rs`, their tests, and `assets/help/40-read-an-epub.md`. Nothing else. Another Neon session is fixing the export overlay (`src/app/overlays/readers.rs`, `src/app.rs`) on the
same branch at the same time, so stay inside your files. **Do not touch `apps/mobile`.**

**Compile before you deliver:** clean old targets, one target dir, `-j2`, then
`cargo clippy --workspace --all-targets -- -D warnings`, your new tests and the existing tests of
the modules you touched. If the disk runs out, say so plainly.

Deliver `WrOS-Neon-result-r144b.zip` with `NEON_REPORT.md` (a table: finding id, verdict, fix
in a line, test, failure before the fix, result after, as actually run) and
`git format-patch origin/neon/sweep-r144..HEAD`. No credentials, and never ask for any.

## Astra's findings

### NREV-140-005 · Major · real

src/app/read/epub.rs:441–456 paired_epub_blocks_setup_restore misses ReadEpub.capture. Select text, open Add note to Brain, type a draft and connect a screen with no saved layout. open_epub_capture requires the reader panel to be closed (epub_capture.rs:130–163). Desk::load_project (src/display/desk.rs:941–959) can therefore suspend successfully and clear the book. ReadEpub::draw hides the note and on_epub_capture_key at epub_capture.rs:166–170 drops it on the next key without saving. CR242-014 protects the separate Quote into draft overlay only.

Defer setup changes while epub.capture is Some, as for the quote dialog.

Extend the setup restore test with a typed Brain note. Assert load_project returns false, the draft remains editable and the pending setup applies after save or cancel.

### NREV-140-006 · Major · real

src/app/read/reader/capture.rs:55–92,219 capture_span and span_text discard the endpoint anchors. With alt='Map' and figcaption ‘Figure: Sea’, select Map in [Image: Map] (bytes 8 through 10 inclusive) and save a Brain highlight. block_text returns only the caption. The form offers Sea and the stored exact_quote disagrees with the description context. Reader::draw_text also highlights both strings because position_order at reader.rs:1557 ignores the anchor. CR214-021 fixes layout navigation only. Quote into draft already distinguishes the two in extract_figure_slices.

Keep description and caption identities through selection, paint, extraction and resolution. Refuse an unrepresentable span explicitly before saving instead of substituting caption text.

Use ChapterRows at width 76 with that figure. Select the three description cells and check only Map is highlighted. Save and reopen the Brain mark and verify Map, then repeat for Sea.

