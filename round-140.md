# WrOS, Neon round 140: bug sweep, Reading: EPUB reader, EPUB parser, pictures

Base: branch `development` of the public repo https://github.com/j5cfk7qm49-web/WrOS at `8288b57c`
or later. Work on a local branch `neon/sweep-r140`.

## What and why

Before the rc36 release the owner wants every part of WrOS read for bugs, line by line, including
problems that will come later if the code is left as it is. Three other Neon rounds are doing the
same for other parts right now, and Codex is sweeping the system code (updater, lock, sync, saving).
This round owns the files listed under "Your files". You read them, **and you fix what you find**,
each fix with a test that fails first. Codex will later review your fixes and read your files again.

Do it in this order:

1. **Fix the known bugs** listed under "Known bugs in your files" (an earlier read found them). For
   each: confirm it against the code first. Fix it if it is real. If it is already fixed, not a
   bug, or needs a file outside your list, don't change anything for it; say which and why.
2. **Read every file in your list in full, line by line**, top to bottom, including its inline tests.
   Not a pattern search. For each code path ask what a writer does, what happens on an error, on
   cancel or Esc, with an empty, huge, damaged or hostile file, with odd text (right-to-left, combining
   marks, emoji, very long lines), at the edges of the screen (80x24 and large), and as a writer's
   data grows over years.
3. **Fix each new bug you find** in your files, the same way: failing test first, then the smallest
   fix. Number your findings `N140-001`, `N140-002`, ...

### What counts

- **Major:** a bug a writer would hit in normal use, or one that loses or corrupts work, crashes or
  hangs the app, writes a file the app or the previous version can't read, or leaks a secret.
- **Minor:** a real bug that is less likely or less harmful: a wrong message, a wrong count, a key
  that does nothing in one state, a slow path, a misleading help sentence.
- **Future risk:** code that works today but will break as data grows (something quadratic or
  unbounded in notes, marks, pages, books or years), as clocks or dates move, or when an
  assumption (one process, a size, a count) stops holding. Name what changes, roughly when or at
  what size it bites, and what the writer would then see.
- **Evidence:** keep a finding only if you can name the code path and an input that triggers it,
  and write the test that shows it. Style, naming and speculative hardening don't count. A short
  list with evidence beats a long one without.

### What you may not fix (report it instead)

Report, with your evidence and a suggested fix, but don't change, anything that needs:

- a file outside your list (including the big shared `src/app.rs`, `src/ui_tests.rs`, `src/main.rs`,
  `assets/help/24-every-key.md` and `23-settings.md`);
- a saved-format change of any kind (what is written to disk, its fields or layout);
- a new or changed key, menu row or setting;
- a product or design choice the owner should make.

## Your files

- `assets/help/40-read-an-epub.md`
- `crates/grimoire-core/src/epub/archive.rs`
- `crates/grimoire-core/src/epub/chapter.rs`
- `crates/grimoire-core/src/epub/hostile_tests.rs`
- `crates/grimoire-core/src/epub/layout.rs`
- `crates/grimoire-core/src/epub/limits.rs`
- `crates/grimoire-core/src/epub/locator.rs`
- `crates/grimoire-core/src/epub/mod.rs`
- `crates/grimoire-core/src/epub/package.rs`
- `crates/grimoire-core/src/epub/reading.rs`
- `crates/grimoire-core/src/epub/xhtml_entities.rs`
- `crates/grimoire-core/src/epub/xml.rs`
- `crates/grimoire-core/src/epub_names.rs`
- `crates/grimoire-core/src/epub_names/unicode.rs`
- `src/app/overlays/readers.rs`
- `src/app/overlays/reading.rs`
- `src/app/read/epub.rs`
- `src/app/read/lookup.rs`
- `src/app/read/reader.rs`
- `src/app/read/reader/capture.rs`
- `src/app/read/reader/marks.rs`
- `src/app/read/reader/pictures.rs`
- `src/app/read/reader/worker.rs`
- `src/epub_image.rs`
- `src/epub_image/protocol.rs`
- `src/epub_image/worker.rs`

Tests go inline in these files (their own `#[cfg(test)]` modules) or in the test files listed. Help
changes go only in the help topics listed, written as `CLAUDE.md` says (casual, warm, plain, no em
dashes): any change a writer can see updates its help topic in the same commit.

## Known bugs in your files

### CR214-007 · Minor · `crates/grimoire-core/src/epub/archive.rs`

crates/grimoire-core/src/epub/archive.rs:226 · preflight_central_directory — The scan at crates/grimoire-core/src/epub/archive.rs:244-259 accepts the last EOCD-shaped sequence whose comment length reaches EOF. If those bytes are inside the real ZIP comment, the central-directory check can reject that candidate without trying the actual record.

*Suggested fix:* Do not reject a readable EPUB because of bytes in its ZIP comment. Validate candidate structure before committing to the record.

*Suggested test:* crates/grimoire-core/src/epub/archive.rs · rc36_cr214_007 — Do not reject a readable EPUB because of bytes in its ZIP comment. Exercise the scan at crates/grimoire-core/src/epub/archive.rs:244-259 accepts the last EOCD-shaped sequence whose comment length reaches EOF.

### CR214-016 · Minor · `crates/grimoire-core/src/epub/archive.rs`

crates/grimoire-core/src/epub/archive.rs:226 · preflight_central_directory — A standard EPUB can fail to open when the last ZIP entry has a 20-byte comment that starts with the ZIP64 locator signature. At crates/grimoire-core/src/epub/archive.rs:264-269, the signature is enough to reject the archive, even if the directory ends at the EOCD and those bytes are part of the last entry’s comment.

*Suggested fix:* Do not mistake a central directory comment for a ZIP64 locator. Check whether the candidate lies outside the validated classic directory before treating it as a locator.

*Suggested test:* crates/grimoire-core/src/epub/archive.rs · rc36_cr214_016 — Do not mistake a central directory comment for a ZIP64 locator. Exercise a standard EPUB can fail to open when the last ZIP entry has a 20-byte comment that starts with the ZIP64 locator signature.

### CR214-018 · Minor · `crates/grimoire-core/src/epub/chapter.rs`

crates/grimoire-core/src/epub/chapter.rs:1425 · finalize_table — A table containing only <tr><th>High tide</th></tr> displays no text. finalize_table treats the row only as column labels and skips it. With no data rows, nothing renders those labels.

*Suggested fix:* Keep table text when there are no data rows. Preserve the original cells as readable text when the table has only header rows.

*Suggested test:* crates/grimoire-core/src/epub/chapter.rs · rc36_cr214_018 — Keep table text when there are no data rows. Exercise a table containing only <tr><th>High tide</th></tr> displays no text.

### CR214-019 · Minor · `crates/grimoire-core/src/epub/chapter.rs`

crates/grimoire-core/src/epub/chapter.rs:1538 · drain_rowspans — If a cell in column 3 spans rows 1 and 2, and row 2 contains only a column-1 cell, the drain stops at column 2 and never ages the span. When row 3 reaches column 3, the expired cell is inserted again and displaces the actual column-3 value.

*Suggested fix:* Expire row spans by physical row, even when a row is short. Track span expiry by row index, independently of which columns the row visits.

*Suggested test:* crates/grimoire-core/src/epub/chapter.rs · rc36_cr214_019 — Expire row spans by physical row, even when a row is short. Exercise if a cell in column 3 spans rows 1 and 2, and row 2 contains only a column-1 cell, the drain stops at column 2 and never ages the span.

### CR214-017 · Minor · `crates/grimoire-core/src/epub/chapter.rs`

crates/grimoire-core/src/epub/chapter.rs:354 · parse_in_archive_measured — When a figure contains its own image and caption followed by another <figure>, the inner start replaces the outer state. The inner close consumes that state, so the outer close emits nothing.

*Suggested fix:* Keep the outer image and caption when figures are nested. Keep figure state by opening depth so closing the child does not discard the parent.

*Suggested test:* crates/grimoire-core/src/epub/chapter.rs · rc36_cr214_017 — Keep the outer image and caption when figures are nested. Exercise when a figure contains its own image and caption followed by another <figure>, the inner start replaces the outer state.

### CR214-008 · Minor · `crates/grimoire-core/src/epub/chapter.rs`

crates/grimoire-core/src/epub/chapter.rs:354 · parse_in_archive_measured — <ol start="3"><li><p>First</p></li></ol> displays “First” without 3.. The <li> creates a numbered block, but <p> flushes that block while it is empty and replaces it with a plain paragraph.

*Suggested fix:* Keep ordered-list numbers when an item starts with a paragraph. Keep the list-item context through child paragraphs.

*Suggested test:* crates/grimoire-core/src/epub/chapter.rs · rc36_cr214_008 — Keep ordered-list numbers when an item starts with a paragraph. Exercise <ol start="3"><li><p>First</p></li></ol> displays “First” without 3.

### CR214-020 · Trivial · `crates/grimoire-core/src/epub/hostile_tests.rs`

crates/grimoire-core/src/epub/hostile_tests.rs:1512 · attack_spine_self_reference_and_non_xhtml — The second entry contains text that is not XML. If someone removes the media-type check, the XML parser can still return Damaged, and this test will pass.

*Suggested fix:* Make the mixed-spine test detect a missing media-type check. Use a well-formed chapter body for the entry that declares the unsupported media type.

*Suggested test:* crates/grimoire-core/src/epub/hostile_tests.rs · rc36_cr214_020 — Make the mixed-spine test detect a missing media-type check. Exercise the second entry contains text that is not XML.

### CR214-021 · Minor · `crates/grimoire-core/src/epub/layout.rs`

crates/grimoire-core/src/epub/layout.rs:295 · line_for_position / cell_for_position — For a figure with a one-line [Image: Map] description and a one-line Coast caption, both lines can have a cell at byte offset zero. cell_for_position uses only the block and offset, so it resolves the first caption cell to the description row. Pressing Down from that caption cell can then select the caption again instead of moving to the following paragraph. line_for_position has the same ambiguity when it scrolls the selection into view.

*Suggested fix:* Keep keyboard selection on the caption instead of the image description. Use the cell’s anchor as well as its offset for positions captured from the viewport.

*Suggested test:* crates/grimoire-core/src/epub/layout.rs · rc36_cr214_021 — Keep keyboard selection on the caption instead of the image description. Exercise for a figure with a one-line [Image: Map] description and a one-line Coast caption, both lines can have a cell at byte offset zero.

### CR214-022 · Minor · `crates/grimoire-core/src/epub/locator.rs`

crates/grimoire-core/src/epub/locator.rs:151 · suggest_chapter_number — If Contents lists “Chapter IV” under “Part One” and the chapter itself has no numbered heading, Quote into draft leaves the locator blank. crates/grimoire-core/src/epub/locator.rs:159-174 ignores every entry below depth zero, even when the entry explicitly names a chapter and links to the selected item. Recognize explicit chapter entries inside parts.

*Suggested fix:* Select explicit chapter numbering beneath parts while excluding lower-level subsections.

*Suggested test:* crates/grimoire-core/src/epub/locator.rs · rc36_cr214_022 — Use explicitly numbered chapters nested under parts in Contents. Exercise if Contents lists “Chapter IV” under “Part One” and the chapter itself has no numbered heading, Quote into draft leaves the locator blank.

### CR214-059 · Minor · `crates/grimoire-core/src/epub/locator.rs`

crates/grimoire-core/src/epub/locator.rs:151 · suggest_chapter_number — A writer can lose the chapter suggestion when quoting a later subsection. With <h2>Chapter 3</h2>, <h3>3.1 Intro</h3>, then <h3>Background</h3>, the numbered subsection raises chapter_heading_level to 3.

*Suggested fix:* Keep the enclosing chapter level through numbered subsections. Keep deeper subsection headings from raising the enclosing chapter boundary level.

*Suggested test:* crates/grimoire-core/src/epub/locator.rs · rc36_cr214_059 — Keep the enclosing chapter level through numbered subsections. Exercise a writer can lose the chapter suggestion when quoting a later subsection.

### CR214-023 · Trivial · `crates/grimoire-core/src/epub/mod.rs`

crates/grimoire-core/src/epub/mod.rs:2013 · reads_wros_exported_epub_with_footnotes_and_dpub_aria_notes — If export or an assertion fails before cleanup, the test leaves its project in a process-ID-based directory. Use tempfile::tempdir() and keep it alive through the reader assertions.

*Suggested fix:* Give the EPUB export test a scoped temporary directory. Use tempfile::tempdir() and keep it alive through the reader assertions.

*Suggested test:* crates/grimoire-core/src/epub/mod.rs · rc36_cr214_023 — Give the EPUB export test a scoped temporary directory. Exercise if export or an assertion fails before cleanup, the test leaves its project in a process-ID-based directory.

### CR214-024 · Minor · `crates/grimoire-core/src/epub/package.rs`

crates/grimoire-core/src/epub/package.rs:832 · parse_epub3_nav — An EPUB 3 Contents list can put a <span>Part I</span> above a nested list of chapter links. WrOS shows the indented links but drops “Part I” because crates/grimoire-core/src/epub/package.rs:858-864 captures only labels.

*Suggested fix:* Keep non-link group headings in Contents. Carry group labels through the package filter and render them as non-selectable headings.

*Suggested test:* crates/grimoire-core/src/epub/package.rs · rc36_cr214_024 — Keep non-link group headings in Contents. Exercise an EPUB 3 Contents list can put a <span>Part I</span> above a nested list of chapter links.

### CR233-002 · Minor · `crates/grimoire-core/src/epub/reading.rs`

crates/grimoire-core/src/epub/reading.rs:317 · scan — A valid search can add more than a second of uninterrupted substring work before a chapter request can proceed. Use a paragraph of 524,288 İ characters and the query ("i\u{307}").repeat(127) + "i".

*Suggested fix:* Reuse matcher state and advance once to the next viable grapheme start.

*Suggested test:* crates/grimoire-core/src/epub/reading.rs · rc36_cr233_002 — Reuse matcher state when rejecting partial-grapheme matches. Exercise a valid search can add more than a second of uninterrupted substring work before a chapter request can proceed.

### CR214-025 · Minor · `crates/grimoire-core/src/epub/reading.rs`

crates/grimoire-core/src/epub/reading.rs:317 · scan — Find can report a hit that has no matching reader cell. In a <pre> block that starts with U+00A0, U+0301, then A, the first two characters form one grapheme.

*Suggested fix:* Trim search text at grapheme boundaries. Use the same boundaries for matching and mapping.

*Suggested test:* crates/grimoire-core/src/epub/reading.rs · rc36_cr214_025 — Trim search text at grapheme boundaries. Exercise find can report a hit that has no matching reader cell.

### CR214-060 · Minor · `crates/grimoire-core/src/epub/reading.rs`

crates/grimoire-core/src/epub/reading.rs:317 · scan — A search can delay next-section loading for several seconds. Use one x followed by 900,000 U+0301 marks as the passage, and 500 U+0301 marks as the query.

*Suggested fix:* Skip rejected starts inside the current grapheme without restarting the substring scan for each scalar.

*Suggested test:* crates/grimoire-core/src/epub/reading.rs · rc36_cr214_060 — Keep Find responsive when rejecting matches inside one grapheme. Exercise a search can delay next-section loading for several seconds.

### CR214-009 · Minor · `crates/grimoire-core/src/epub/reading.rs`

crates/grimoire-core/src/epub/reading.rs:33 · capture — If the viewport starts on a wrapped image description and the figure has a short caption, WrOS can save a place it cannot reopen. Capture treats the description’s display offset as a caption offset and clamps it to the caption end.

*Suggested fix:* Use the description text and its own grapheme coordinates for description anchors.

*Suggested test:* crates/grimoire-core/src/epub/reading.rs · rc36_cr214_009 — Save a place in a figure description without using caption offsets. Exercise if the viewport starts on a wrapped image description and the figure has a short caption, WrOS can save a place it cannot reopen.

### CR214-026 · Minor · `crates/grimoire-core/src/epub/xml.rs`

crates/grimoire-core/src/epub/xml.rs:100 · namespace_is / rights parsing — A slow rights document delays opening or importing the EPUB. crates/grimoire-core/src/epub/package.rs:609-625 checks the namespace of every start or empty element, even when the local name cannot signal DRM. The new comparison at crates/grimoire-core/src/epub/xml.rs:89-97 revalidates and unescapes the inherited URI each time.

*Suggested fix:* Normalize each rights XML namespace once. Check the local name first and reuse the normalized value for the same namespace declaration.

*Suggested test:* crates/grimoire-core/src/epub/xml.rs · rc36_cr214_026 — Normalize each rights XML namespace once. Exercise a slow rights document delays opening or importing the EPUB.

### CR242-014 · Minor · `src/app/read/epub.rs`, `assets/help/40-read-an-epub.md`

src/app/read/epub.rs:427 · paired_epub_blocks_setup_restore — If a screen changes while Quote into draft is open, the writer can lose the selected passage before pressing Insert. This guard checks EPUB dialogs and reader panels, but the quote confirmation uses Overlay::ProjectSources.

*Suggested fix:* Include pending ProjectSources quotes in the setup restore blocker.

*Suggested test:* src/app/read/epub.rs · rc36_cr242_014 — Keep Quote into draft open across screen changes. Exercise if a screen changes while Quote into draft is open, the writer can lose the selected passage before pressing Insert.

### CR249-003 · Minor · `src/app/read/epub.rs`, `assets/help/40-read-an-epub.md`

src/app/read/epub.rs:716 · epub_dialog_key — If a writer reviews a newly dropped copy of an already-filed EPUB, picks New edition, then chooses the existing edition in the duplicate dialog, the drop still shows as Ready on refresh. The changed flow retains the drop entry , but the existing-edition branch returns without recording a receipt.

*Suggested fix:* Mark an EPUB drop as already in Library when the writer opens its existing edition. Do not record it on Esc or selection failure.

*Suggested test:* src/app/read/epub.rs · rc36_cr249_003 — Mark an EPUB drop as already in Library when the writer opens its existing edition. Exercise if a writer reviews a newly dropped copy of an already-filed EPUB, picks New edition, then chooses the existing edition in the duplicate dialog, the drop still shows as Ready on refresh.

### CR214-029 · Minor · `src/app/read/epub.rs`, `assets/help/40-read-an-epub.md`

src/app/read/epub.rs:716 · epub_dialog_key — If find_editions returns an error while the writer types a filter, the ? exits after the code has taken the destination dialog. The writer loses the staged EPUB and must start the import again.

*Suggested fix:* Keep the staged EPUB if a typed filter lookup fails. Preserve the dialog and entered filter on lookup failure so the writer can retry without copying the file again.

*Suggested test:* src/app/read/epub.rs · rc36_cr214_029 — Keep the staged EPUB if a typed filter lookup fails. Exercise if find_editions returns an error while the writer types a filter, the ? exits after the code has taken the destination dialog.

### CR214-028 · Minor · `src/app/read/epub.rs`, `assets/help/40-read-an-epub.md`

src/app/read/epub.rs:105 · refresh_destination — Select edition A, then paste a filter for edition B. If find_editions fails once, refresh_destination has already cleared the refresh flag.

*Suggested fix:* Disable acceptance until a successful refresh for the current filter replaces stale results.

*Suggested test:* src/app/read/epub.rs · rc36_cr214_028 — Do not accept an edition from a stale filter result. Exercise select edition A, then paste a filter for edition B.

### CR214-053 · Minor · `src/epub_image.rs`

src/epub_image.rs:117 · decode_with_worker — If a valid picture times out before the decoder reports its dimensions, src/epub_image.rs:139-149,184-188,224-226 returns the same result as a permanent rejection. Pictures::complete records that result as failed_at.

*Suggested fix:* Retry pictures after a transient timeout. Keep timeout and interruption distinct from a format rejection.

*Suggested test:* src/epub_image.rs · rc36_cr214_053 — Retry pictures after a transient timeout. Exercise if a valid picture times out before the decoder reports its dimensions, src/epub_image.rs:139-149,184-188,224-226 returns the same result as a permanent rejection.

### CR214-054 · Minor · `src/epub_image.rs`

src/epub_image.rs:419 · timed_out_and_cancelled_jobs_are_killed_and_next_job_still_works — The test resolves sleep before environment clearing, but a worker exiting immediately still meets both elapsed-time and empty-image assertions.

*Suggested fix:* Synchronize on a live child before cancellation or timeout. Require confirmed exit and success of the next job.

*Suggested test:* src/epub_image.rs · rc36_cr214_054 — The test resolves sleep before environment clearing, but a worker exiting immediately still meets both elapsed-time and empty-image assertions. Verify the following outcome. Synchronize on a live child before cancellation or timeout. Require confirmed exit and success of the next job.

### CR214-011 · Minor · `src/app/read/reader.rs`

src/app/read/reader.rs:357 · find_href — A writer can open a repeated chapter from Contents but cannot follow a link to it or reopen a bookmark there. The parser accepts repeated itemrefs.

*Suggested fix:* Resolve repeated spine paths consistently. Use a consistent occurrence rule for path-only targets and preserve the spine occurrence for newly saved positions.

*Suggested test:* src/app/read/reader.rs · rc36_cr214_011 — Resolve repeated spine paths consistently. Exercise a writer can open a repeated chapter from Contents but cannot follow a link to it or reopen a bookmark there.

### CR251-008 · Minor · `src/app/read/reader.rs`

src/app/read/reader.rs:445 · tick — If a writer presses Esc while the Shift-R source load is pending, the late reply still changes the reader UI. An exact highlight reply selects the old passage again.

*Suggested fix:* Invalidate source-specific delivery on Esc while retaining ordinary page progress.

*Suggested test:* src/app/read/reader.rs · rc36_cr251_008 — Ignore source-specific replies after retargeting is cancelled. Exercise if a writer presses Esc while the Shift-R source load is pending, the late reply still changes the reader UI.

### CR233-003 · Minor · `src/app/read/reader.rs`

src/app/read/reader.rs:445 · tick — If a writer follows a link to a missing fragment while the reading-place save fails, the worker returns the section start with “That link target is missing or ambiguous.” If that result arrives before the next tick, src/app/read/reader.rs:478 discards the navigation notice and returns only the save failure. Later ticks cannot recover the discarded notice.

*Suggested fix:* Keep the navigation notice when a save also fails. Keep the save failure visible without hiding why the link opened the section start.

*Suggested test:* src/app/read/reader.rs · rc36_cr233_003 — Keep the navigation notice when a save also fails. Exercise if a writer follows a link to a missing fragment while the reading-place save fails, the worker returns the section start with “That link target is missing or ambiguous.” If that result arrives before the next tick, src/app/read/reader.rs:478 discards the navigation notice and returns only the save failure.

### CR214-030 · Minor · `src/app/read/reader.rs`

src/app/read/reader.rs:389 · request / move_window — If the writer presses End after a width reflow starts, request() has already removed the current chapter. move_window() returns false, and the End handler drops the key instead of queuing it. The reader stays near the old passage.

*Suggested fix:* Keep an End press made during resize reflow. Apply it when the new window arrives, using the current pane size.

*Suggested test:* src/app/read/reader.rs · rc36_cr214_030 — Keep an End press made during resize reflow. Exercise if the writer presses End after a width reflow starts, request() has already removed the current chapter.

### CR251-009 · Minor · `src/app/read/reader/capture.rs`

src/app/read/reader/capture.rs:637 · begin_source — If a writer starts a window load, presses m, then presses Enter on a mark before completion, the passage does not open. The marks panel permits this sequence and calls begin_source. request returns false while another load is pending.

*Suggested fix:* Do not treat a busy reader as an unresolved source. Keep the marks list open while busy, or defer the source request until the pending load completes.

*Suggested test:* src/app/read/reader/capture.rs · rc36_cr251_009 — Do not treat a busy reader as an unresolved source. Exercise if a writer starts a window load, presses m, then presses Enter on a mark before completion, the passage does not open.

### CR251-011 · Minor · `src/app/read/reader/marks.rs`

src/app/read/reader/marks.rs:93 · mark_at_caret — If the writer selects from before a marked phrase to after it, o does nothing. The EPUB help says o opens a note when the selection is on a mark.

*Suggested fix:* Open the note when the selection covers the whole mark. Test the normalized selection range for overlap.

*Suggested test:* src/app/read/reader/marks.rs · rc36_cr251_011 — Open the note when the selection covers the whole mark. Exercise if the writer selects from before a marked phrase to after it, o does nothing.

### CR251-010 · Minor · `src/app/read/reader/marks.rs`

src/app/read/reader/marks.rs:49 · place_marks — If two spine entries reference the same XHTML file, WrOS can save and draw a highlight there, but Enter on the mark reports that the chapter is missing. The reader preserves both spine paths.

*Suggested fix:* Do not draw a mark that Open source cannot locate. Use the same spine identity check before placing the mark.

*Suggested test:* src/app/read/reader/marks.rs · rc36_cr251_010 — Do not draw a mark that Open source cannot locate. Exercise if two spine entries reference the same XHTML file, WrOS can save and draw a highlight there, but Enter on the mark reports that the chapter is missing.

### CR214-047 · Minor · `src/app/read/reader/pictures.rs`

src/app/read/reader/pictures.rs:121 · frame / complete — The decoder can report valid dimensions and then fail before returning pixels. The completion handler retains those dimensions and suppresses another attempt at the same bounds.

*Suggested fix:* Remove the blank image rows when decoding fails. Keep the dimensions for a retry at different bounds.

*Suggested test:* src/app/read/reader/pictures.rs · rc36_cr214_047 — Remove the blank image rows when decoding fails. Exercise the decoder can report valid dimensions and then fail before returning pixels.

### CR214-031 · Minor · `src/app/read/reader/pictures.rs`

src/app/read/reader/pictures.rs:121 · frame — In a tall pane, a partially visible 608×1900 bitmap can leave enough cache space for a 16×16 picture but not for another 608×1900 bitmap. If the larger missing picture comes first and its size is known, it becomes the only candidate. make_room cannot evict the visible bitmap, so every frame skips the small picture too.

*Suggested fix:* Try the next visible picture when the first one cannot fit. Keep the existing allocation cap.

*Suggested test:* src/app/read/reader/pictures.rs · rc36_cr214_031 — Try the next visible picture when the first one cannot fit. Exercise in a tall pane, a partially visible 608×1900 bitmap can leave enough cache space for a 16×16 picture but not for another 608×1900 bitmap.

### CR214-033 · Minor · `src/app/read/reader/worker.rs`

src/app/read/reader/worker.rs:473 · step — If the last section brings the scan to exactly 64 MiB and a chapter turn interrupts text scanning, the worker retains that section’s verified bytes and leaves its index unchanged. On retry, the >= check ends the search before it can reuse those bytes.

*Suggested fix:* Resume the current section at the exact scan-byte limit. Allow the current checkpoint to resume at the exact limit.

*Suggested test:* src/app/read/reader/worker.rs · rc36_cr214_033 — Resume the current section at the exact scan-byte limit. Exercise if the last section brings the scan to exactly 64 MiB and a chapter turn interrupts text scanning, the worker retains that section’s verified bytes and leaves its index unchanged.

### CR214-041 · Minor · `src/app/read/epub.rs`, `assets/help/40-read-an-epub.md`

src/app/read/epub.rs:462 · add_an_epub — add_an_epub drops the open book before pick_epub. Esc leaves the writer at Library.

*Suggested fix:* Keep the current reader until import commits. Exercise both palette and menu cancellation and assert identical page, selection and bookmarks.

*Suggested test:* src/app/read/epub.rs · rc36_cr214_041 — Keep the current reader until import commits. Exercise add_an_epub drops the open book before pick_epub.


## Rules that always hold

- Read `CLAUDE.md` and `AGENTS.md` first. Shared upstream files get minimal fixes only, never
  restructuring (`docs/UPSTREAM.md`).
- Never relax or delete existing tests.
- Off limits always: the lock screen, sign-in, installer, updater, anything run as root,
  `os/scripts/*`, `nixos/*`, `flake.lock`, CI workflows, new crates, `Cargo.lock`.

## Checks

`cargo fmt --all --check` (check only); `cargo clippy -p grimoire-tui --all-targets -- -D warnings`;
`cargo clippy -p grimoire-core --all-targets -- -D warnings`; `cargo test -p grimoire-core epub`;
`cargo test -p grimoire-tui --bin grimoire` (the whole bin, it holds the help tests);
`python3 -I tools/check-wros.py`.

## Report

`NEON_REPORT.md` opens with three tables:

1. **Coverage:** every file in your list, its line count, and whether you read it in full (say so
   plainly if you didn't finish one).
2. **Known bugs:** id, verdict (fixed, already fixed, not a bug, needs outside file), the fix in a
   line, the test, failed first on the base (yes/no), passes now.
3. **New findings:** id, Major/Minor/Future risk, `file:line`, the input that triggers it, what the
   writer sees, fixed or reported only, the test.

Then the reported-only items with their evidence and suggested fix, then every check result.

## Disk and delivery

Shallow-clone only the branch you need (`git clone --depth 50 -b development`). Use
`CARGO_TARGET_DIR=/tmp/target`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`, build with
`-j2`. If `/tmp` is short, set `TMPDIR=/dev/shm` for tests, and remove build output between check
groups.

You are read-only on GitHub: do not push, comment or open PRs. Commit locally on
`neon/sweep-r140`, one commit per fix (its test with it), each keeping the build green. Then make
`WrOS-Neon-result-r140.zip` holding `NEON_REPORT.md` and the output of
`git format-patch development..HEAD` (one file per commit); use Python's `zipfile` if `zip` is
missing, without asking. Put `NEON_REPORT.md` inside the zip as well as in your reply. Offer the zip
for download. No credentials, and never ask for any.
