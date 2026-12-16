# WrOS, Neon round 141: bug sweep, Reading: PDF reader, PDF helper, catalogue, shelf

Base: branch `development` of the public repo https://github.com/j5cfk7qm49-web/WrOS at `8288b57c`
or later. Work on a local branch `neon/sweep-r141`.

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
   fix. Number your findings `N141-001`, `N141-002`, ...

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

- `assets/help/42-read-a-pdf.md`
- `src/app/overlays/shelf.rs`
- `src/app/read.rs`
- `src/app/read/pdf.rs`
- `src/app/read/pdf/capture.rs`
- `src/app/read/pdf/library.rs`
- `src/app/read/pdf/page.rs`
- `src/app/read/pdf/state.rs`
- `src/app/read/pdf/text.rs`
- `src/app/read/pdf/worker.rs`
- `src/app/read/reader/state.rs`
- `src/catalogue.rs`
- `src/catalogue/crossref.rs`
- `src/catalogue/fetch.rs`
- `src/catalogue/names.rs`
- `src/catalogue/openlibrary.rs`
- `src/catalogue/query.rs`
- `src/catalogue/review.rs`
- `src/catalogue/search.rs`
- `src/catalogue/webpage.rs`
- `src/library.rs`
- `src/pdf_reader/mod.rs`
- `src/pdf_reader/protocol.rs`
- `src/pdf_reader/sandbox.rs`
- `src/pdf_reader/text.rs`
- `src/pdf_reader/worker.rs`
- `src/ui_tests/pdf.rs`
- `src/ui_tests/pdf_review.rs`
- `tests/pdf_reader.rs`
- `tests/test_isolation.rs`

Tests go inline in these files (their own `#[cfg(test)]` modules) or in the test files listed. Help
changes go only in the help topics listed, written as `CLAUDE.md` says (casual, warm, plain, no em
dashes): any change a writer can see updates its help topic in the same commit.

## Also: the owner's decision on the PDF "image-only" label (CR249-016)

`is_image_only` in `src/pdf_reader/worker.rs` checks only the first 3 pages, and review
(`src/catalogue/review.rs`) then says "Image-only PDF · N pages · no selectable text" for the whole
file. A book that opens with scanned pages followed by text is mislabelled. The owner chose: keep the
quick 3-page check so a label shows at once; then check the remaining pages in the background,
cancellably (Esc or closing review cancels it), and correct the label to readable the moment a page
with text turns up, so "Image-only" ends up true for the whole file. Count characters per page only;
never render. Invisible OCR text layers keep counting as text (they do today). Keep the helper's
existing limits and sandbox. Tests: a PDF whose first 3 pages are images and whose 5th page has text
ends labelled readable; an all-image PDF stays image-only; cancel stops the background check with no
label change after it. Update `42-read-a-pdf.md` if it describes the label.

## Known bugs in your files

### CR249-002 · Minor · `src/app/read.rs`

src/app/read.rs:1095 · draw — With a PDF open, File › Add an EPUB still opens the picker. After the copy succeeds, the picker closes and installs an EPUB review.

*Suggested fix:* Check for an open PDF before offering EPUB import and direct the writer to Library, preserving the current PDF and any pending edits.

*Suggested test:* src/app/read.rs · rc36_cr249_002 — With a PDF open, File › Add an EPUB still opens the picker. After the copy succeeds, the picker closes and installs an EPUB review. Verify the following outcome. Check for an open PDF before offering EPUB import and direct the writer to Library, preserving the current PDF and any pending edits.

### CR214-061 · Minor · `src/app/read.rs`

src/app/read.rs:197 · close_readers / suspend_epub — If a reader-record save fails, opening another project still discards the pending bookmark. The new reset call at src/app/overlays/shelf.rs:487 reaches this assignment.

*Suggested fix:* Keep pending bookmarks when switching projects. Check suspend_epub() before permitting the project switch.

*Suggested test:* src/app/read.rs · rc36_cr214_061 — Keep pending bookmarks when switching projects. Exercise if a reader-record save fails, opening another project still discards the pending bookmark.

### CR214-032 · Minor · `src/app/read/reader/state.rs`

src/app/read/reader/state.rs:35 · load — If an existing record is unreadable but its directory allows replacement, Record::load returns the same empty record as it does for a new book. Opening a chapter schedules a last-place save.

*Suggested fix:* Treat only NotFound as a new record. Mark other failed reads as write-inhibited in memory and fail automatic persistence until a successful reload. Preserve pending bookmarks and bytes.

*Suggested test:* src/app/read/reader/state.rs · rc36_cr214_032 — If an existing record is unreadable but its directory allows replacement, Record::load returns the same empty record as it does for a new book. Opening a chapter schedules a last-place save. Verify the following outcome. Treat only NotFound as a new record. Mark other failed reads as write-inhibited in memory and fail automatic persistence until a successful reload. Preserve pending bookmarks and bytes.

### CR249-043 · Minor · `src/catalogue/review.rs`

src/catalogue/review.rs:1027 · apply_record — An exact DOI result can replace the preset book with article-journal without the writer choosing that result. Type is already populated , but the exception at src/catalogue/review.rs:1022-1023 treats it as blank.

*Suggested fix:* Do not replace a nonblank Type during automatic prefill. Limit automatic prefill to actual blanks.

*Suggested test:* src/catalogue/review.rs · rc36_cr249_043 — Do not replace a nonblank Type during automatic prefill. Exercise an exact DOI result can replace the preset book with article-journal without the writer choosing that result.

### CR249-044 · Minor · `src/catalogue/review.rs`

src/catalogue/review.rs:1027 · apply_record — If the PDF names Journal A and an accepted catalogue result names Journal B, the review keeps Journal A as an alternative but replaces the only container marker with Journal B. Pressing Tab restores Journal A's text and provenance, but saving writes it as publisher, not container-title.

*Suggested fix:* Keep the publisher or container role with each alternative. Store the role with each value and swap it with the text.

*Suggested test:* src/catalogue/review.rs · rc36_cr249_044 — Keep the publisher or container role with each alternative. Exercise if the PDF names Journal A and an accepted catalogue result names Journal B, the review keeps Journal A as an alternative but replaces the only container marker with Journal B.

### CR249-061 · Minor · `src/catalogue/review.rs`

src/catalogue/review.rs:1090 · evaluate_candidate — A Crossref book result can contain both the queried DOI and an ISBN. If the form has ISBN 9780807083697 and the result has ISBN 9780140328721, the DOI branch reports conflicting_id = false.

*Suggested fix:* Require a choice when the DOI matches but the ISBN conflicts. Check both identifiers for conflicts before auto-prefill.

*Suggested test:* src/catalogue/review.rs · rc36_cr249_061 — Require a choice when the DOI matches but the ISBN conflicts. Exercise a Crossref book result can contain both the queried DOI and an ISBN.

### CR249-060 · Minor · `src/catalogue/review.rs`

src/catalogue/review.rs:1090 · evaluate_candidate — If a writer starts a lookup for DOI A and changes the form to DOI B while it runs, the reply still counts as exact. The edit does not invalidate the lookup , and the match checks only the original query.

*Suggested fix:* Do not prefill credits after the writer changes the DOI or ISBN. Keep the reply as a candidate if the writer has changed or cleared the queried identifier.

*Suggested test:* src/catalogue/review.rs · rc36_cr249_060 — Do not prefill credits after the writer changes the DOI or ISBN. Exercise if a writer starts a lookup for DOI A and changes the form to DOI B while it runs, the reply still counts as exact.

### CR249-062 · Minor · `src/catalogue/review.rs`

src/catalogue/review.rs:1214 · format_csl_name — Crossref can return a family name without a given name. The form flattens it to plain text , then saves it as a literal name.

*Suggested fix:* Preserve catalogue author names when the writer leaves them unchanged. Keep the original structured author value with the suggestion.

*Suggested test:* src/catalogue/review.rs · rc36_cr249_062 — Preserve catalogue author names when the writer leaves them unchanged. Exercise crossref can return a family name without a given name.

### CR249-059 · Minor · `src/catalogue/review.rs`

src/catalogue/review.rs:161 · stage_local_media — A nonempty text file renamed to notes.mp3 reaches review as FileStatus::Audio. The staging code validates the PDF header but has no equivalent audio check.

*Suggested fix:* Reject non-audio files before showing audio review. Check the actual audio format in shared staging so local and Drive files receive the same validation.

*Suggested test:* src/catalogue/review.rs · rc36_cr249_059 — Reject non-audio files before showing audio review. Exercise a nonempty text file renamed to notes.mp3 reaches review as FileStatus::Audio.

### CR249-042 · Minor · `src/catalogue/review.rs`

src/catalogue/review.rs:243 · inspect_staged_pdf — If the helper times out during OPEN, review labels the PDF damaged and requires the writer to press Keep file. The same timeout during metadata retrieval is shown as “PDF ready”.

*Suggested fix:* Do not label a PDF as damaged when its helper times out or stops. Report the inspection failure separately, as for an unavailable helper.

*Suggested test:* src/catalogue/review.rs · rc36_cr249_042 — Do not label a PDF as damaged when its helper times out or stops. Exercise if the helper times out during OPEN, review labels the PDF damaged and requires the writer to press Keep file.

### CR249-006 · Minor · `src/app/read/pdf.rs`, `assets/help/42-read-a-pdf.md`

src/app/read/pdf.rs:975 · poll — If a writer opens a saved highlight and turns to the next page before the original page reply arrives, navigation clears the selection. The late reply installs it again before checking the current target.

*Suggested fix:* Do not restore a source selection after the writer leaves its page. Discard it when the writer moves away, but still restore the highlight if they stay on the source page.

*Suggested test:* src/app/read/pdf.rs · rc36_cr249_006 — Do not restore a source selection after the writer leaves its page. Exercise if a writer opens a saved highlight and turns to the next page before the original page reply arrives, navigation clears the selection.

### CR249-007 · Trivial · `src/app/read/pdf.rs`, `assets/help/42-read-a-pdf.md`

src/app/read/pdf.rs:1603 · draw — Every redraw resolves every mark again, even when only the viewport moved. With 100 marks and 5,000 fitted units, the fitted-span lookup alone visits 500,000 units per frame.

*Suggested fix:* Cache resolved Brain marks between frames. Compute the fitted ranges when page data or marks change.

*Suggested test:* src/app/read/pdf.rs · rc36_cr249_007 — Cache resolved Brain marks between frames. Exercise every redraw resolves every mark again, even when only the viewport moved.

### CR249-008 · Minor · `src/app/read/pdf.rs`, `assets/help/42-read-a-pdf.md`

src/app/read/pdf.rs:1603 · draw — If a match is below the visible area at high zoom, Enter closes the search panel but leaves the match offscreen. The jump records a position , but only Fitted text uses it to scroll.

*Suggested fix:* Scroll Original to the fitted hit bounds after geometry arrives and clamp both axes.

*Suggested test:* src/app/read/pdf.rs · rc36_cr249_008 — Pan to the selected search result in Original page view. Exercise if a match is below the visible area at high zoom, Enter closes the search panel but leaves the match offscreen.

### CR249-072 · Minor · `src/app/read/pdf.rs`, `assets/help/42-read-a-pdf.md`

src/app/read/pdf.rs:1918 · original_page_overlays — If saved marks contribute 4,096 glyph rectangles, they use the entire allowance before the helper reaches the active selection. In Original view, the writer then sees no selection highlight even though Copy can still copy it.

*Suggested fix:* Keep the active selection visible when saved marks fill the overlay limit. Reserve capacity for the active selection before spending the remaining allowance on saved marks.

*Suggested test:* src/app/read/pdf.rs · rc36_cr249_072 — Keep the active selection visible when saved marks fill the overlay limit. Exercise if saved marks contribute 4,096 glyph rectangles, they use the entire allowance before the helper reaches the active selection.

### CR249-073 · Trivial · `src/app/read/pdf.rs`, `assets/help/42-read-a-pdf.md`

src/app/read/pdf.rs:854 · flush_pending_jobs — Poll once after draining the job queue, before injecting Event::Page(0). Assert that the latest target is sent on that poll.

*Suggested fix:* Test deferred dispatch without a stale page reply. Assert that the latest target is sent on that poll.

*Suggested test:* src/app/read/pdf.rs · rc36_cr249_073 — Test deferred dispatch without a stale page reply. Exercise poll once after draining the job queue, before injecting Event::Page(0).

### CR249-004 · Minor · `src/app/read/pdf.rs`, `assets/help/42-read-a-pdf.md`

src/app/read/pdf.rs:419 · on_read_pdf_key — If a writer presses Enter while the replacement PDF is loading, WrOS silently cancels reattach. The key guard accepts Enter , then take() removes the pending action before the cache lookup.

*Suggested fix:* Keep reattach pending until the destination page loads. Check that the destination page is ready before taking the pending action.

*Suggested test:* src/app/read/pdf.rs · rc36_cr249_004 — Keep reattach pending until the destination page loads. Exercise if a writer presses Enter while the replacement PDF is loading, WrOS silently cancels reattach.

### CR249-005 · Minor · `src/app/read/pdf.rs`, `assets/help/42-read-a-pdf.md`

src/app/read/pdf.rs:419 · on_read_pdf_key — If the replacement PDF returns a page-facts error, the reader caches an error entry with no page facts. That entry passes the reattach check.

*Suggested fix:* Do not replace a source reference with a page the reader could not open. Reject error entries without changing the saved note.

*Suggested test:* src/app/read/pdf.rs · rc36_cr249_005 — Do not replace a source reference with a page the reader could not open. Exercise if the replacement PDF returns a page-facts error, the reader caches an error entry with no page facts.

### CR249-070 · Minor · `src/app/read/pdf.rs`, `assets/help/42-read-a-pdf.md`

src/app/read/pdf.rs:854 · flush_pending_jobs — If a slow search keeps the worker busy, repeated search submissions can fill the queue without setting the reader's busy flag. A label lookup then enters pending_label and sets busy and scan.

*Suggested fix:* Release the label lookup state when Esc cancels an unsent request. Clear the state owned by the discarded lookup.

*Suggested test:* src/app/read/pdf.rs · rc36_cr249_070 — Release the label lookup state when Esc cancels an unsent request. Exercise if a slow search keeps the worker busy, repeated search submissions can fill the queue without setting the reader's busy flag.

### CR249-071 · Minor · `src/app/read/pdf.rs`, `assets/help/42-read-a-pdf.md`

src/app/read/pdf.rs:896 · snapshot — On a two-column page with 65 short left-column lines interleaved with right-column lines in native order, the writer can select and copy the left column. But snapshot forwards 65 runs, and capture returns None because its limit is 64.

*Suggested fix:* Tell the writer when a selection exceeds the highlight limit. Distinguish an unsupported selection from no selection.

*Suggested test:* src/app/read/pdf.rs · rc36_cr249_071 — Tell the writer when a selection exceeds the highlight limit. Exercise on a two-column page with 65 short left-column lines interleaved with right-column lines in native order, the writer can select and copy the left column.

### CR249-074 · Minor · `src/app/read/pdf/capture.rs`

src/app/read/pdf/capture.rs:129 · selection_snapshot — If a selected column produces 65 source spans, this returns None despite the nonempty selection. A page with 65 alternating left/right rows can produce that input.

*Suggested fix:* Keep a rejected selection distinct from no selection. Return a distinct limit error.

*Suggested test:* src/app/read/pdf/capture.rs · rc36_cr249_074 — Keep a rejected selection distinct from no selection. Exercise if a selected column produces 65 source spans, this returns None despite the nonempty selection.

### CR249-075 · Minor · `src/app/read/pdf/capture.rs`

src/app/read/pdf/capture.rs:319 · for_new_capture — A valid split selection can no longer fit the stored record. For 64 left-column lines of 40 ASCII characters, the form retains 64 spans, 64 rectangles, a 2623-byte quote, and a 1024-byte exact quote.

*Suggested fix:* Budget the complete record before accepting a capture. Preserve the selected quote through a more compact representation, or explain the selection limit before the writer completes the form.

*Suggested test:* src/app/read/pdf/capture.rs · rc36_cr249_075 — Budget the complete record before accepting a capture. Exercise a valid split selection can no longer fit the stored record.

### CR249-032 · Minor · `src/app/read/pdf/capture.rs`

src/app/read/pdf/capture.rs:459 · toggle_discretionary_hyphens — If the writer edits the Quote field and then presses Ctrl-H, src/app/read/pdf/capture.rs:476-477 replaces the edited text with the original snapshot. This also clears the editor’s undo history.

*Suggested fix:* Preserve quote edits when toggling line-end hyphens. Apply an undoable transformation to the current quote, or disable the toggle after manual edits.

*Suggested test:* src/app/read/pdf/capture.rs · rc36_cr249_032 — Preserve quote edits when toggling line-end hyphens. Exercise if the writer edits the Quote field and then presses Ctrl-H, src/app/read/pdf/capture.rs:476-477 replaces the edited text with the original snapshot.

### CR249-033 · Minor · `src/app/read/pdf/capture.rs`

src/app/read/pdf/capture.rs:510 · handle_key — With 4095 ASCII bytes in Quote, typing é passes current_len < limit at src/app/read/pdf/capture.rs:540-541 and produces 4097 bytes. Saving then fails with “Invalid PDF quote” because the reference limit is 4096 bytes.

*Suggested fix:* Include the incoming character in the byte-limit check. Check current_len + ch.len_utf8() before insertion, as paste already does.

*Suggested test:* src/app/read/pdf/capture.rs · rc36_cr249_033 — Include the incoming character in the byte-limit check. Exercise with 4095 ASCII bytes in Quote, typing é passes current_len < limit at src/app/read/pdf/capture.rs:540-541 and produces 4097 bytes.

### CR249-034 · Trivial · `src/app/read/pdf/library.rs`

src/app/read/pdf/library.rs:226 · on_read_filing_key — on_read_pdf_key handles Enter for every absolute PDF or audio path accepted here before on_read_filing_key runs. The second path at src/app/read/pdf/library.rs:240-286 has its own worker and files directly without metadata review.

*Suggested fix:* Remove the shadowed attachment pipeline. Remove that path and its staging state and poller.

*Suggested test:* src/app/read/pdf/library.rs · rc36_cr249_034 — Remove the shadowed attachment pipeline. Exercise on_read_pdf_key handles Enter for every absolute PDF or audio path accepted here before on_read_filing_key runs.

### CR249-009 · Minor · `src/app/read/pdf/page.rs`

src/app/read/pdf/page.rs:132 · compute — In a 640×384 pixel pane, a 50,000-point square page needs a scale of 0.00768 to fit. The 0.01 minimum renders it at 500×500 pixels, so Fit still requires vertical panning.

*Suggested fix:* Keep the whole page visible at Fit. Remove the minimum scale and keep the lower bound on the final pixel dimensions.

*Suggested test:* src/app/read/pdf/page.rs · rc36_cr249_009 — Keep the whole page visible at Fit. Exercise in a 640×384 pixel pane, a 50,000-point square page needs a scale of 0.00768 to fit.

### CR249-076 · Minor · `src/app/read/pdf/page.rs`

src/app/read/pdf/page.rs:668 · frame — One wheel step can blank the entire Original view until new tiles arrive. At 4× in a 640×384 pane, moving from vertical offset 432 to 480 changes all four clipped tile keys.

*Suggested fix:* Keep rendered pixels visible during a small pan. Reuse the intersecting parts of cached tiles while requesting newly exposed pixels.

*Suggested test:* src/app/read/pdf/page.rs · rc36_cr249_076 — Keep rendered pixels visible during a small pan. Exercise one wheel step can blank the entire Original view until new tiles arrive.

### CR249-010 · Minor · `src/app/read/pdf/page.rs`

src/app/read/pdf/page.rs:1017 · high_zoom_allocation_eviction_and_budget_hold_across_pans — The PDF tests use a mutex local to this module, but the EPUB pictures test allocates from the same process-wide budget without taking that mutex. If the tests overlap, the PDF assertions at src/app/read/pdf/page.rs:1012 and src/app/read/pdf/page.rs:1018 can fail even when the PDF reader releases every byte it owns.

*Suggested fix:* Isolate the bitmap budget assertions from other tests. Use an isolated budget for these tests or share a guard across all tests that allocate from the production budget.

*Suggested test:* src/app/read/pdf/page.rs · rc36_cr249_010 — Isolate the bitmap budget assertions from other tests. Exercise the PDF tests use a mutex local to this module, but the EPUB pictures test allocates from the same process-wide budget without taking that mutex.

### CR249-011 · Minor · `src/app/read/pdf/state.rs`

src/app/read/pdf/state.rs:34 · load — If an existing sidecar cannot be read but its directory is writable, WrOS treats the sidecar as empty. The first loaded page then saves that empty record over the existing file.

*Suggested fix:* Distinguish NotFound from an invalid or unreadable PDF sidecar. Block replacement until reload succeeds and retain unsaved changes.

*Suggested test:* src/app/read/pdf/state.rs · rc36_cr249_011 — If an existing sidecar cannot be read but its directory is writable, WrOS treats the sidecar as empty. The first loaded page then saves that empty record over the existing file. Verify the following outcome. Distinguish NotFound from an invalid or unreadable PDF sidecar. Block replacement until reload succeeds and retain unsaved changes.

### CR249-037 · Minor · `src/app/read/pdf/text.rs`

src/app/read/pdf/text.rs:135 · row_for_unit — At a soft wrap, the caret can appear at the start of the second row, but Home takes it to the start of the first. row_for_unit includes the first row’s exclusive end, while the renderer draws that index in the next row. The caller also uses the wrong row to keep the caret onscreen.

*Suggested fix:* Keep navigation on the row that shows the caret. Use the same boundary rule for navigation and rendering.

*Suggested test:* src/app/read/pdf/text.rs · rc36_cr249_037 — Keep navigation on the row that shows the caret. Exercise at a soft wrap, the caret can appear at the start of the second row, but Home takes it to the start of the first.

### CR249-038 · Minor · `src/app/read/pdf/text.rs`

src/app/read/pdf/text.rs:549 · render_page_lines — On a short final row, pressing End sets the caret to line.end. The render loop excludes that index, and this branch draws a caret cell only on an empty row.

*Suggested fix:* Show the caret after the last character. Draw the end-of-row caret on the row that owns the position, including when that row contains text.

*Suggested test:* src/app/read/pdf/text.rs · rc36_cr249_038 — Show the caret after the last character. Exercise on a short final row, pressing End sets the caret to line.end.

### CR249-039 · Minor · `src/app/read/pdf/worker.rs`, `assets/help/42-read-a-pdf.md`

src/app/read/pdf/worker.rs:141 · run_loop — Start label lookup A, press Esc, then turn to an uncached page before A runs. The worker can serve that page first.

*Suggested fix:* Keep a cancelled label lookup from completing the next lookup. Carry the lookup ID or its cancellation token in Event::Labels.

*Suggested test:* src/app/read/pdf/worker.rs · rc36_cr249_039 — Keep a cancelled label lookup from completing the next lookup. Exercise start label lookup A, press Esc, then turn to an uncached page before A runs.

### CR249-040 · Minor · `src/app/read/pdf/worker.rs`, `assets/help/42-read-a-pdf.md`

src/app/read/pdf/worker.rs:141 · run_loop — A search at 29.9 seconds of active scan time can start another page. That page can use separate five-second windows for facts and text, and the worker can publish its hits before checking the scan limit again.

*Suggested fix:* Apply the remaining scan budget to the next page. Carry the remaining budget through both requests and result publication.

*Suggested test:* src/app/read/pdf/worker.rs · rc36_cr249_040 — Apply the remaining scan budget to the next page. Exercise a search at 29.9 seconds of active scan time can start another page.

### CR249-041 · Minor · `src/app/read/pdf/worker.rs`, `assets/help/42-read-a-pdf.md`

src/app/read/pdf/worker.rs:141 · run_loop — If the writer presses Esc while a page is being processed, the UI records Cancelled without changing the search ID. The worker can still send that page’s hits , and the receiver adds them because the ID still matches.

*Suggested fix:* Stop adding matches after the writer cancels search. Reject hit events when their search is no longer running.

*Suggested test:* src/app/read/pdf/worker.rs · rc36_cr249_041 — Stop adding matches after the writer cancels search. Exercise if the writer presses Esc while a page is being processed, the UI records Cancelled without changing the search ID.

### I246-8 · Minor · `src/pdf_reader/protocol.rs`

src/pdf_reader/protocol.rs:80 · DocumentMetadata::valid — Control checks miss format characters like U+202E.

*Suggested fix:* Apply common format validation during extraction and protocol checks. Reject U+202E and accept accented titles.

*Suggested test:* src/pdf_reader/protocol.rs · rc36_i246_8 — Apply common format validation during extraction and protocol checks. Exercise control checks miss format characters like U+202E.

### CR249-077 · Minor · `src/pdf_reader/text.rs`

src/pdf_reader/text.rs:340 · source_spans — A one-character search on a dense PDF now delays other reader jobs while it builds source spans. With 65,536 glyphs and 200 hits, source_spans visits 13,107,200 units before sorting.

*Suggested fix:* Do not scan the whole page for every search hit. Index the source offsets once per projection, then build exact spans from the matched range.

*Suggested test:* src/pdf_reader/text.rs · rc36_cr249_077 — Do not scan the whole page for every search hit. Exercise a one-character search on a dense PDF now delays other reader jobs while it builds source spans.

### CR249-013 · Minor · `src/pdf_reader/text.rs`

src/pdf_reader/text.rs:795 · compare_line_top — A blank line can make fitted reading order unreliable on an otherwise separable two-column page. Put a visible line at top 80, a whitespace-only line, and a visible line at top 10 in that source order in the left column.

*Suggested fix:* Use one transitive tuple key for all lines, including unboxed lines, with stable index ties.

*Suggested test:* src/pdf_reader/text.rs · rc36_cr249_013 — Use a consistent sort order for lines without a visual box. Exercise a blank line can make fitted reading order unreliable on an otherwise separable two-column page.

### CR249-014 · Minor · `src/pdf_reader/text.rs`

src/pdf_reader/text.rs:982 · push_unique / match_from — A page with long runs of hyphen glyphs, combined with a long hyphen-heavy query, makes each match attempt expensive. push_unique scans the whole next list on every insert. With up to 256 query characters, one unit can cost tens of thousands of comparisons.

*Suggested fix:* Poll cancellation in the outer search loop and deduplicate reachable query indices with reusable markers.

*Suggested test:* src/pdf_reader/text.rs · rc36_cr249_014 — Search can hold the PDF reader on one page for a long time. Exercise a page with long runs of hyphen glyphs, combined with a long hyphen-heavy query, makes each match attempt expensive.

### CR249-015 · Minor · `src/pdf_reader/worker.rs`

src/pdf_reader/worker.rs:383 · document_metadata — A readable PDF with sixteen 4,096-byte XMP creator strings passes the individual field and list limits, but the strings alone fill the 64 KiB frame. JSON overhead then makes document_metadata return Failure::Limit.

*Suggested fix:* Drop or truncate optional oversized fields on UTF-8 boundaries before framing a valid metadata reply.

*Suggested test:* src/pdf_reader/worker.rs · rc36_cr249_015 — Keep readable PDFs fileable when optional metadata exceeds the reply limit. Exercise a readable PDF with sixteen 4,096-byte XMP creator strings passes the individual field and list limits, but the strings alone fill the 64 KiB frame.

### CR249-017 · Minor · `src/pdf_reader/worker.rs`

src/pdf_reader/worker.rs:503 · read_xmp — Library review can show an old title or DOI as the current PDF's XMP metadata. If a PDF saves updated metadata as an incremental revision, the old packet can still appear earlier in the bytes. read_xmp returns that packet without resolving the active catalog's /Metadata reference.

*Suggested fix:* Read XMP from the active PDF catalog. Resolve the active catalog's metadata stream and bound the decoded data.

*Suggested test:* src/pdf_reader/worker.rs · rc36_cr249_017 — Read XMP from the active PDF catalog. Exercise library review can show an old title or DOI as the current PDF's XMP metadata.

### CR249-018 · Minor · `src/pdf_reader/worker.rs`

src/pdf_reader/worker.rs:672 · decode_xml_entities — Library review can spend its metadata request budget scanning a field it will truncate anyway. The packet limit permits a long list item containing literal ampersands with no semicolon, and the parser decodes it before enforcing the field cap.

*Suggested fix:* Decode XMP entities without rescanning the rest of the field. Use a single forward pass that stops an entity candidate at the next & or another invalid delimiter.

*Suggested test:* src/pdf_reader/worker.rs · rc36_cr249_018 — Decode XMP entities without rescanning the rest of the field. Exercise library review can spend its metadata request budget scanning a field it will truncate anyway.

### CR249-031 · Minor · `src/app/overlays/shelf.rs`

src/app/overlays/shelf.rs:455 · load_book — If a writer moves to a cached PDF page and switches projects before the next save, reopening the PDF returns to the previous saved page. The cache-hit path only sets dirty.

*Suggested fix:* Save the PDF reading place before switching projects. Flush before moving Commonplace to the new project.

*Suggested test:* src/app/overlays/shelf.rs · rc36_cr249_031 — Save the PDF reading place before switching projects. Exercise if a writer moves to a cached PDF page and switches projects before the next save, reopening the PDF returns to the previous saved page.

### CR249-046 · Trivial · `src/ui_tests/pdf.rs`

src/ui_tests/pdf.rs:277 · pdf_search_selection_copy_and_eviction_in_the_terminal — pdf_evict_non_current_pages retains the page that owns the selection. These assertions can pass if rehydration is broken.

*Suggested fix:* Exercise selection restoration, not just adjacent-page eviction. Add a case that actually rehydrates the selection.

*Suggested test:* src/ui_tests/pdf.rs · rc36_cr249_046 — Exercise selection restoration, not just adjacent-page eviction. Exercise pdf_evict_non_current_pages retains the page that owns the selection.

### CR249-047 · Trivial · `src/ui_tests/pdf.rs`

src/ui_tests/pdf.rs:493 · pdf_original_page_renders_rotated_tile_selects_and_switches_views — The test checks for a tile before retirement, then presses Esc and discards the frame. It passes even if the PDF branch of retire_paired_reader_pictures does nothing.

*Suggested fix:* Check tile retirement before leaving the PDF. Draw once in Original page immediately after retirement, before polling worker results, and assert that the old tile is absent.

*Suggested test:* src/ui_tests/pdf.rs · rc36_cr249_047 — Check tile retirement before leaving the PDF. Exercise the test checks for a tile before retirement, then presses Esc and discards the frame.

### CR249-063 · Minor · `src/ui_tests/pdf_review.rs`

src/ui_tests/pdf_review.rs:202 · review_cancel_and_lookup_preview_opt_in_make_zero_requests_and_save_nothing — This test passes if both Esc presses leave the preview open. It only checks the request count before dropping the desk, and the synthetic attachment cannot be saved.

*Suggested fix:* Assert that Esc closes the preview and then the review. Assert that the first Esc returns to the review form and the second returns to Library before dropping the desk.

*Suggested test:* src/ui_tests/pdf_review.rs · rc36_cr249_063 — Assert that Esc closes the preview and then the review. Exercise this test passes if both Esc presses leave the preview open.

### CR249-078 · Minor · `src/ui_tests/pdf_review.rs`

src/ui_tests/pdf_review.rs:360 · slow_open_library_resolution_cannot_overwrite_later_crossref_choice — The 300 ms sleep does not establish that the Open Library resolver has finished. If the worker is delayed, the test can save the Crossref result and pass even if the UI stops cancelling the earlier receiver.

*Suggested fix:* Gate the older reply until after Crossref selection and wait for deterministic resolution before saving.

*Suggested test:* src/ui_tests/pdf_review.rs · rc36_cr249_078 — Make the race test exercise the stale reply before saving. Exercise the 300 ms sleep does not establish that the Open Library resolver has finished.

### CR249-019 · Minor · `tests/pdf_reader.rs`

tests/pdf_reader.rs:699 · real_helper_reads_info_xmp_contradictions_and_image_only_flag — If a developer builds with WROS_PDFIUM_LIB and runs the test binary without that variable, the helper still has the library path. The real page fixture test runs, but this metadata test returns before checking Info fields, XMP, or the image-only flag.

*Suggested fix:* Run the real metadata test when PDFium is compiled in. Use the same compile-time availability check for both tests, matching the helper's configuration.

*Suggested test:* tests/pdf_reader.rs · rc36_cr249_019 — Run the real metadata test when PDFium is compiled in. Exercise if a developer builds with WROS_PDFIUM_LIB and runs the test binary without that variable, the helper still has the library path.

### CR214-058 · Minor · `tests/test_isolation.rs`

tests/test_isolation.rs:75 · collect_rs_files — If a new source subdirectory cannot be read, this guard can pass without checking its set_data_dir references. Lines 91–92 silently skip the directory.

*Suggested fix:* Fail the guard when source enumeration fails. Propagate both types of enumeration error and fail the test with the affected path.

*Suggested test:* tests/test_isolation.rs · rc36_cr214_058 — Fail the guard when source enumeration fails. Exercise if a new source subdirectory cannot be read, this guard can pass without checking its set_data_dir references.


## Rules that always hold

- Read `CLAUDE.md` and `AGENTS.md` first. Shared upstream files get minimal fixes only, never
  restructuring (`docs/UPSTREAM.md`).
- Never relax or delete existing tests.
- Off limits always: the lock screen, sign-in, installer, updater, anything run as root,
  `os/scripts/*`, `nixos/*`, `flake.lock`, CI workflows, new crates, `Cargo.lock`.

## Checks

`cargo fmt --all --check` (check only); `cargo clippy -p grimoire-tui --all-targets -- -D warnings`;
`cargo test -p grimoire-tui --test pdf_reader` and `--test test_isolation`;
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
`neon/sweep-r141`, one commit per fix (its test with it), each keeping the build green. Then make
`WrOS-Neon-result-r141.zip` holding `NEON_REPORT.md` and the output of
`git format-patch development..HEAD` (one file per commit); use Python's `zipfile` if `zip` is
missing, without asking. Put `NEON_REPORT.md` inside the zip as well as in your reply. Offer the zip
for download. No credentials, and never ask for any.
