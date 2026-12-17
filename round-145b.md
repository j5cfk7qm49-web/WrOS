# WrOS, Neon round 145, part b: CodeRabbit's final review of rounds 141 and 142

Rounds 141 and 142 are merged into `development` (pull request 258). CodeRabbit's last review of
them found no Majors, but it found the issues below. They go on the same branch as part a, after it:
**start from the current `origin/neon/sweep-r145` with part a's commits on top** (if you are still
in the same sandbox, just carry on from part a's last commit; otherwise
`git fetch origin neon/sweep-r145 && git checkout -B neon/sweep-r145 origin/neon/sweep-r145` and
apply your part a patches first).

The findings are information: check each against the code.
- Fix the real ones, one commit each, with a test that fails without the fix.
  Subject: `Fix <finding id>: <what changed>`.
- **Show the test failing first:** run each new test before your fix and put the failure line in
  the report.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working.
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes, menu paths with `â€º`).

**Do not change the Image-only label.** Showing *Image-only* straight away in the library review is
the owner's decision. Its wording while the background check runs is with the owner, so leave it.

Notes on the three architecture findings:
- **CR258-ARCH-1 (Study):** keep the recovered draft text, but a superseded pick must not save
  without a fresh pick or an explicit choice to rebuild cards. The writer must never lose the text.
- **CR258-ARCH-2 (Keep file):** a helper failure while opening a PDF is not proof of damage, so keep
  the *metadata unavailable* label, but ask for **Keep file** again before filing a PDF whose open
  was never confirmed.
- **CR258-ARCH-3 (helper slot):** foreground work (opening a PDF to read, a new library inspection)
  must win over the optional background text scan. Cancel or pause the scan, don't make the writer
  wait or see an error.

Your files: `src/app/read/pdf.rs`, `src/app/read/pdf/*.rs`, `src/pdf_reader/*.rs`,
`src/catalogue/review.rs`, `src/library.rs` (only where the review flow files a PDF),
`src/app/study.rs`, `src/app/outline.rs` (the test gate only), their tests, and the help topics for
reading a PDF, the library and Study. Nothing else. **Do not touch `apps/mobile`.**

**The sandbox disk is shared with other Neon sessions.** Name your target dir for this round
(`/tmp/target-r145`), delete it when you finish, and if the disk fills, wait a few minutes and
retry. Don't skip the tests.

**Compile before you deliver:** one target dir, `-j2`, then
`cargo clippy --workspace --all-targets -- -D warnings`, your new tests and the existing tests of
the modules you touched.

Deliver `WrOS-Neon-result-r145b.zip` with `NEON_REPORT.md` (a table: finding id, verdict, fix
in a line, test, failure before the fix, result after, as actually run) and
`git format-patch origin/neon/sweep-r145..HEAD` (part a's commits and yours). No credentials, and
never ask for any.

## Architecture findings

### CR258-ARCH-1

Study carries an unchanged version draft into a refreshed conflict but lets the text editor authorize a different card set when that pick no longer exists. Head now preserves the exact pick when both text and cards still match a refreshed option. The failure remains when an imported edit supersedes that pair but the same note still has another competing version. The first save correctly refuses and asks the reviewer to review the newer versions. Reopening the retained text with E and saving requires no new pick or explicit consent to rebuild cards. The store validates the refreshed version set, then derives cards from the retained text rather than committing the earlier selection. A quote containing card syntax that was explicitly picked with no cards can therefore acquire cards that later Study sessions replay. The merge base discarded the stale draft instead. Keep the recovered text, but require a fresh pick or an explicit decision to derive cards before saving a superseded pick.

### CR258-ARCH-2

Library review no longer requires the explicit Keep file acknowledgment when the PDF helper times out, exits or returns an invalid reply during open. For the same staged file and helper failure, the merge base classified these outcomes as Damaged and required confirmation before filing. Head classifies them as MetadataUnavailable, which displays a warning but permits the ordinary filing path even though the helper did not establish that it could open the PDF. Confirmed password protection and invalid-file replies still require Keep file. A helper transport failure does not prove the file is damaged, but changing the label need not remove the separate filing safeguard. Require acknowledgment for an unverified open without labeling every helper failure as damage. This is separate from malformed replies during the later text scan, where open has already succeeded.

### CR258-ARCH-3

Library review now keeps the sole in-process PDF helper slot after the initial metadata check returns. If a PDF has more than three pages and the initial probe finds no text, the background scan keeps the same session while checking later pages. At the merge base the session was released when inspection returned. While the new scan owns the slot, another Library inspection gets a busy result without metadata, and a foreground reader acquisition that outlasts its one-second retry window returns an error. The five-second deadline is per request, not for the scan as a whole. Scan completion or cancellation releases the slot, but does not supply metadata to a review already staged without it. Give foreground work a way to take precedence over the optional scan, or retry the deferred inspection before treating its missing metadata as final.

## Inline findings

### CR258-4964284079 (`src/app/outline.rs`)

** Minor** · **Functional Correctness** · **Quick win**

**Non-Linux test builds fail to compile this test.**

The new test has no Linux gate. It uses `app.commonplace.read.pdf` and `open_selected_pdf_source`, and both exist only on Linux. On macOS or Windows, `cargo test` fails to compile this test target. The adjacent PDF tests in this file carry `#[cfg(target_os = "linux")]`, so this test should follow the same pattern.

### CR258-4964284139 (`src/app/read/pdf/text.rs`)

** Minor** · **Functional Correctness** · **Quick win**

**Keep End on the current row at a soft wrap.**

On `alpha beta gamma` wrapped at 10 columns, End from the first row sets the caret to offset 6. This lookup assigns offset 6 to the second row. Pressing Home then leaves the caret at offset 6 instead of returning to offset 0. Before this change, Home after End still used the first row. Preserve which row owns the caret when End lands on a shared boundary. Keep the new behavior for a caret that reaches the first glyph of the second row directly.

### CR258-4964284164 (`src/app/read/pdf/text.rs`)

** Minor** · **Functional Correctness** · **Quick win**

**Keep the End caret visible on a full line.**

If the last row contains exactly as many ASCII characters as the pane has columns, End appends the reversed space one column past the pane. The reader wraps to `body.width` and draws into the same area (`src/app/read/pdf.rs:1876`, `src/app/read/pdf.rs:1958`), so the caret is not visible. The current test uses `hi` in a 20-column row and checks the spans before they are drawn. Draw an in-bounds caret when the row has no spare cell, and check the rendered buffer at exact width.

### CR258-4964284194 (`src/app/read/pdf/worker.rs`)

** Minor** · **Stability & Availability** · **Quick win**

**Do not start text extraction after the search budget expires.**

If a search has 100 ms left and page facts return after 200 ms, `page()` still starts `Request::Text` with a fresh helper timeout (`src/app/read/pdf/worker.rs:486-488`, `src/pdf_reader/mod.rs:30`, `src/pdf_reader/mod.rs:155`). The reader cannot show the search timeout until that extra request returns. Check the search deadline and cancel flag after page facts return and before starting text extraction. Keep in-flight requests protected from search-only cancellation so this change does not retire a healthy helper.

### CR258-4964284216 (`src/app/read/pdf/worker.rs`)

** Minor** · **Functional Correctness** · **Quick win**

**Keep matches from a page that finished before the deadline.**

If matching finishes just before the deadline but the worker reaches this check just after it, the worker sends `TimedOut` without publishing the completed page's matches. Help says that a timeout keeps every match from pages that finished (`assets/help/42-read-a-pdf.md:88-90`). Have the matcher distinguish a completed scan from one stopped by its callback. Publish the completed page before ending the search, but do not treat a partial scan as a completed page.

### CR258-4964284261 (`src/catalogue/review.rs`)

** Minor** · **Functional Correctness** · **Heavy lift**

**Reject audio format mismatches that share a header.**

An ID3-tagged MP3 renamed to `.aac` reaches the Audio review because the AAC branch accepts `ID3` without checking what follows the tag. The same problem affects `.m4a` and `.m4b`, which accept any `ftyp` file, and `.opus`, which accepts any `OggS` stream. Check the audio format inside the tag or container before accepting it. For example, keep accepting a tagged AAC file with an AAC header after the tag, but reject a tagged MP3 renamed to `.aac`. The help promises rejection when the header does not match (`assets/help/42-read-a-pdf.md:26-28`).

### CR258-4964284279 (`src/catalogue/review.rs`)

** Minor** · **Data Integrity & Integration** · **Quick win**

**Show metadata changes before the writer applies a candidate.**

A candidate can say “matches current fields” and still change where the publisher text is saved. For example, if the form has `Classical Quarterly` as the publisher and the candidate supplies the same text as the container title, the preview compares only the text (`src/catalogue/review.rs:1489-1503`, `src/app/read/pdf/review.rs:465-474`). Apply changes the role, and Save writes `container-title` instead of `publisher`. The same mismatch affects structured author data. Use the same comparison for the preview and Apply, and show role or author structure changes even when the display text is unchanged.

### CR258-4964284294 (`src/catalogue/review.rs`)

** Minor** · **Data Integrity & Integration** · **Heavy lift**

**Check all returned ISBNs before flagging a conflict.**

If a Crossref result matches the DOI and lists the local ISBN second, WrOS can label it “conflicting ID” and skip prefill. The Crossref adapter keeps only `ISBN[0]` (`src/catalogue/crossref.rs:71-74`), and the new guard treats that one value as the complete result. Preserve the valid ISBNs for comparison. Report a conflict only when the response supplies valid ISBNs and none is equivalent to the local ISBN. A response with only a genuinely different ISBN should still block prefill.

### CR258-4964284314 (`src/catalogue/review.rs`)

** Minor** · **Functional Correctness** · **Quick win**

**Distinguish a prior clear from an edit made during lookup.**

If a writer clears DOI and then submits a fresh DOI in the lookup box, an exact reply cannot prefill unrelated blanks such as Author. The request stores the query but not the form identifier at submission (`src/catalogue/review.rs:1119-1128`). The reply treats the already-empty edited field as a clear during this request. ISBN has the same problem. Compare the identifier at submission with the identifier at reply time. Keep the edited-field guard so a fresh lookup can prefill other fields without restoring the cleared identifier.

Also applies to: 1545-1549

### CR258-4964284329 (`src/catalogue/review.rs`)

** Minor** · **Stability & Availability** · **Quick win**

**Make the XMP regression test independent of PDF test timing.**

The test can pass without checking either fixture if the first helper open returns `Busy`. If another PDF test takes the shared permit between the two opens, the second open instead panics on `Busy` (`src/pdf_reader/mod.rs:197-217`, `src/ui_tests/pdf.rs:103-109`, `src/ui_tests/pdf.rs:172-175`). Run this test under the same serialization as the other real-reader tests. Skip only for an explicit missing prerequisite, and fail on an unexpected open error when the helper is available.

Also applies to: 2660-2660

### CR258-4964284344 (`src/pdf_reader/worker.rs`)

** Minor** · **Data Integrity & Integration** · **Quick win**

**Preserve intact identifiers when compacting the metadata reply.**

If a PDF has enough long creator entries to trigger compaction, a 1,100-byte identifier and a separate short DOI both pass XMP parsing. Compaction clips the long entry and marks the entire list as shortened. The catalogue form then skips every entry, including the intact DOI. The ISBN fallback has the same problem (`src/catalogue/review.rs:688-719`).

Drop entries that do not fit instead of clipping them. Keep the overall reply-shortened flag, but allow the form to use the remaining complete entries. This prevents partial identifiers without losing the intact ones.

### CR258-4964284361 (`src/pdf_reader/worker.rs`)

** Minor** · **Data Integrity & Integration** · **Quick win**

**Keep active XMP when a catalog string contains `endobj`.**

If a catalog has `/Note (endobj)` before `/Metadata`, this byte search cuts the catalog inside the note. The metadata lookup then reports an empty result and skips the fallback scan (`src/pdf_reader/worker.rs:1108-1111`, `src/pdf_reader/worker.rs:1149-1151`). The catalogue form loses the XMP fields that the previous window scan could read. Parse the catalog dictionary before looking for the object terminator. Treat an incomplete parse differently from a parsed catalog with no metadata.

### CR258-4964284377 (`src/pdf_reader/worker.rs`)

** Minor** · **Data Integrity & Integration** · **Quick win**

**Read the XMP stream header as PDF syntax.**

An unfiltered metadata stream with `/Note (/Filter)` returns empty XMP because the byte search treats the note text as a `/Filter` key. The `stream` search has a related boundary problem: a note containing `downstream` can prevent the reader from finding the real `/Length`. Parse to the end of the dictionary, check the actual top-level `/Filter` key, and then consume the `stream` token. This keeps the existing policy for filtered streams without dropping unfiltered metadata.

### CR258-4964284392 (`src/ui_tests/pdf_review.rs`)

** Minor** · **Functional Correctness** · **Quick win**

**Wait for this resolver, not the shared `Arc` count.**

The regression test can fail even when catalogue resolution is correct. `baseline_refs` can include an initial search worker that has sent its result but has not dropped its fetch handle. Search polling does not join that worker (src/catalogue/search.rs:408-435).

If that worker and the resolver finish after the baseline is recorded, the final count is below `baseline_refs`, so the equality assertion fails. If only the search worker finishes, the count can equal the baseline while the resolver has not sent its reply. The `finished_rx` signal occurs before that send (src/app/read.rs:838-839).

Use a resolver-specific completion signal after the reply send, or retain a handle that the test can join.

