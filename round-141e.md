# WrOS, Neon round 141 part 5: Astra's review of your work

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

Your files: `src/app/read/pdf.rs` and `src/app/read/pdf/*.rs`, `src/app/outline.rs` (only `open_selected_pdf_source` and the reattach start), `src/pdf_reader/*.rs`, `src/catalogue/review.rs`, their tests (`src/ui_tests/pdf*.rs`, `tests/pdf_reader.rs`), and `assets/help/42-read-a-pdf.md` (or the topic that describes the import review, for NREV-141-006). Nothing else. Another Neon session is fixing Study (`src/app/study.rs`) on the same
branch at the same time, so stay inside your files. **Do not touch `apps/mobile`.**

**Compile before you deliver:** clean old targets, one target dir, `-j2`, then
`cargo clippy --workspace --all-targets -- -D warnings` and your new tests plus the existing tests
of the modules you touched. If the disk runs out, say so plainly.

Deliver `WrOS-Neon-result-r141e.zip` with `NEON_REPORT.md` (a table: finding id, verdict, fix in a
line, test, result as actually run) and `git format-patch origin/neon/sweep-r142..HEAD`. No
credentials, and never ask for any.

## Astra's findings

### NREV-142-001 · Major · real
src/app/outline.rs:2017–2102 open_selected_pdf_source checks only has_review before replacing read.pdf. In Solo, start a PDF note with a, type a draft, switch via the Outline tile and press Shift-O on a valid PDF source. Successful opening drops book.capture without saving or prompting. Shift-R with a replacement PDF does the same. A failed bookmark write also leaves dirty state that replacement discards. The failed-open test only checks pdf_book_open().

Block replacement during capture and flush dirty records before constructing a new reader. Allow the stale chooser to close. Test both paths with a typed capture and verify its text survives. Force a bookmark write failure and verify the pending bookmark survives until retry.

### NREV-141-001 · Major · real
src/app/read/pdf.rs:693–718 on_read_pdf_key commits stale ReattachPending data. Start Shift-R on a note whose edition has a different PDF. In Solo switch to Outline, Shift-E the same note and save new wording. Return to Read and confirm a page with Enter. Reattach writes the original user_note and old_reference from outline.rs:2094 over saved edits. ReadDesk::refresh leaves the operation intact and bounded_store.rs:677 set_linked_note edits the latest token without checking the old body.

Re-read the capture before committing. Refuse on a changed body or preserve compatible edits as save_epub_retarget does. Change note and title between starting and confirming reattach. Assert both survive and any conflict leaves the saved link intact.

### NREV-141-002 · Major · real
src/app/read/pdf/text.rs:169–189 unit_for_row_col returns line.end beyond a short soft-wrapped row. After the row_for_unit change that position belongs to the following row. Wrap “one abcdefghi” at width 10. From column 7 of row two, Shift-Up lands at index 4, still on row two. Down across such a short row can skip a row entirely.

Clamp vertical movement to the last position owned by the destination row. Keep the exclusive end for hard breaks and the final row. Exercise Up and Shift-Up on this fixture and Down across an interior short wrap. Assert the rendered row changes by one and the selected range follows the caret.

### NREV-141-003 · Major · real
src/app/read/pdf.rs:689–718 ConfirmReattach bypasses the new capture budget logic. MappedPage::selection_snapshot returns the entire raw quote. Reattach to a continuous selection of 1,400 Chinese characters (4,200 UTF-8 bytes). The span check succeeds, then update_pdf_capture calls compose_note_body and fails the 4,096-byte quote check in pdf_reference.rs:180. The same passage can be saved as a new highlight. The old note survives but this reattachment cannot complete as documented.

Apply new-capture limits to replacement highlights, retaining source spans and showing any shortening. Confirm reattach on that span and verify the stored reference parses, resolves the whole highlight and contains a valid UTF-8 quote prefix.

### NREV-141-004 · Major · real
src/pdf_reader/worker.rs:622 clean_meta_string cuts at 4096 bytes before encode_metadata sets shortening flags. Give dc:identifier an rdf:li with 4084 ASCII x characters then “ 10.1000/abc-rest”. The cleaned token ends at 10.1000/abc. This small reply gets no flag. src/catalogue/review.rs:675 and find_doi_in_text accept the partial DOI, so the writer can save or look up a different identifier.

Carry field truncation information through extraction or discard overlong identifier candidates before tokenization. Pass this XMP through extraction, encoding and ReviewForm::from_local. Assert no clipped DOI appears and a separate intact DOI still works.

### NREV-141-005 · Major · real
src/pdf_reader/worker.rs:586 page_has_visible_text probes only the first 4096 characters. Give a four-page PDF three image-only pages then a cropped page with 4096 off-crop characters followed by a visible word. PageHasText returns false and the review announces image-only despite selectable text well within the reader limit of 65536. A negative character count also becomes a successful empty check.

Check to the reader limit, returning an incomplete scan if the count fails or checking hits a limit before finding text. Extend the crop-box helper fixture with the late visible word and assert PageHasText returns true. Assert failed counts cannot yield NoText.

### NREV-141-006 · Major · real
**Owner decision, read this first:** the owner chose this behaviour on 2026-12-16 (CR249-016): the quick check of the first pages gives an immediate label, and the background check corrects it to **PDF ready** as soon as a page with text turns up. So keep the immediate Image-only label while the check runs. The only part to fix is a background check that fails to start (line 403): that must say the text check did not finish, as the help promises, never Image-only.

src/catalogue/review.rs:149–170 FileStatus::summary reports “Image-only PDF · … · no selectable text” while the check is still running. Import a long scan with selectable text only on its last page. Before reaching it both watch flags are false, just as on a completed negative scan. A writer can discard a usable source on this advice. Thread launch failure at line 403 also reports a definitive negative.

Distinguish pending, completed negative and incomplete. Show checking until completion and incomplete on launch failure. Gate the fourth page of an image-first PDF. Assert checking while blocked, then PDF ready on text or image-only after a completed negative scan. Simulate launch failure.

