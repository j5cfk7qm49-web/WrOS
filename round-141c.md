# WrOS, Neon round 141, part 3: answer CodeRabbit's review of PR 256

Your round 141 work is now pull request 256 into `development` (branch `neon/sweep-r141`). The
coordinator made it build and pass every test, and fixed CodeRabbit's two Majors and two related
items itself (reader-record recovery for EPUB and PDF, search cancel retiring the PDF helper, PDF
save on project switch). **Start from the current `origin/neon/sweep-r141`**, not your old branch:
`git fetch origin neon/sweep-r141 && git checkout -B neon/sweep-r141 origin/neon/sweep-r141`.

Below are CodeRabbit's other findings. They are information: check each against the code.
- Fix the real ones, one commit each, with a test that fails without the fix where a test is
  possible. Subject: `Fix CR256-<comment id>: <what changed>`.
- For a finding you judge wrong or not worth it, say why in the report and change nothing.
- **Help is part of the job.** Grimoire's rule (CLAUDE.md): a change a writer can see updates
  `assets/help` in the same change. Update `assets/help/42-read-a-pdf.md` (and `40-read-an-epub.md`
  and `26-your-projects.md` where a finding touches them) so they describe what the app does now:
  the quick-then-background image-only check and "PDF ready", record-budget quote shortening,
  Ctrl-H after editing Quote, search pan in Original view, the search time limit, and that a project
  switch is refused while a reading place can't be saved. Casual, warm, plain, short sentences,
  no em dashes, menu paths with `›`. Search the help for the old behaviour and correct every place.
- The xref-stream finding (worker.rs:761) is heavy: if you can't do it properly, report it.

Your files are still round 141's list plus the help topics named above. Nothing else.

**Compile before you deliver**, as in part 2: clean old targets, one target dir, `-j2`,
`cargo clippy -p grimoire-tui --all-targets -- -D warnings` then your new tests. If the disk
runs out, say so plainly; the coordinator builds and tests everything again anyway.

Deliver `WrOS-Neon-result-r141c.zip` with `NEON_REPORT.md` (a table: comment id, verdict, fix in a
line, test, checks actually run) and `git format-patch origin/neon/sweep-r141..HEAD`. No
credentials, and never ask for any.

## CodeRabbit's findings

### src/app/overlays/shelf.rs:457 [id 4952765673]

** Minor** · **Maintainability & Code Quality** · **Quick win**

**Update the help for the new reader save restrictions.**

Writers can now be refused a project switch or copy open when an EPUB record cannot save. The PR also adds unreadable-record errors, PDF span-limit feedback and reattach loading/error messages. The diff contains no `assets/help` updates.

Update the relevant project, EPUB and PDF help with these conditions and recovery steps. As per path instructions, “a change a writer can see or press … updates the help in assets/help in the same pull request.”

_Source: Path instructions_

### src/app/read/pdf/capture.rs:317 [id 4952765734]

** Minor** · **Functional Correctness** · **Quick win**

**PDF capture drops the selection when an author contains a control character.**

An EPUB creator name is copied into the Edition author without sanitizing it. If the name still contains a control character, such as a newline, `edition_credits` keeps it. `compose_note_body` then rejects the credits. `fits` returns false for any error, so `fit_capture_to_record_budget` treats the failure as a size problem. It shortens the anchor context and the quote until both are empty. The capture form opens without the selected text. Correcting the author does not restore it, so the reader must select the passage again.

Limit the shrinking loops to size failures. A credits validation error should leave the quote and anchor unchanged, so the save error can show and the user can fix the author. As an alternative, normalize control characters in the credits before validation. Either change must keep a valid selection intact.

### src/app/read/pdf/capture.rs:354 [id 4952765749]

** Minor** · **Functional Correctness** · **Heavy lift**

**Ctrl-H can add source text to a quote that budget fitting shortened.**

When a selection contains a line-end hyphen and the quote is too large for the record budget, fitting shortens the raw quote and the dehyphenated quote separately. The dehyphenated quote is cut at the raw quote's new byte length (src/app/read/pdf/capture.rs:354). The dehyphenated text is shorter, because it drops the hyphen and line-break characters. The same byte count therefore reaches further into the source. After Ctrl-H, the quote editor shows text past the end of the fitted passage.

Both variants must end at the same source character. Build the dehyphenated variant from the same cut as the raw variant, not from the raw byte length. Keep the budget check in mind for both variants, because `fits` currently measures only the raw quote.

### src/app/read/pdf/capture.rs:585 [id 4952765763]

** Minor** · **Functional Correctness** · **Quick win**

**Update the PDF help for the changed capture behavior.**

After a writer edits Quote, Ctrl-H now does nothing. However, `assets/help/42-read-a-pdf.md:106-112` still describes the toggle without this restriction. The new record-budget fitting can also shorten a quote without help explaining that behavior. This PR does not update `assets/help`.

Update the capture help to describe both changes. As per path instructions, “a change a writer can see or press … updates the help in assets/help in the same pull request.”

_Source: Path instructions_

### src/app/read/pdf/page.rs:149 [id 4952765776]

** Minor** · **Maintainability & Code Quality** · **Quick win**

**Update the PDF help for the visible reader changes.**

Writers now get different large-page Fit behavior, automatic search panning in Original view, and cached pixels during tile replacement. The caret changes in src/app/read/pdf/text.rs:140-148 and src/app/read/pdf/text.rs:625 also change visible behavior. No file in `assets/help` changes in this PR.

Update `assets/help/42-read-a-pdf.md` for these behaviors. As per path instructions, “Changes visible or actionable to writers must update the relevant in-app help in the same commit, including changed behavior and messages.”

Also applies to: 562-562, 835-835

_Source: Path instructions_

### src/app/read/pdf/page.rs:600 [id 4952765790]

** Minor** · **Functional Correctness** · **Quick win**

**Keep a fitting search rectangle fully inside the pane.**

At high zoom, a search jump can leave part of the matched title outside the pane. On a 500pt square page at 8× zoom in an 80×24-cell body, glyph bounds `(100, 200, 120, 250)` project to vertical pixels `1536..1844`. The 308px rectangle fits the 384px viewport, but this calculation sets pan to `1562` and clips its top 26px.

The search caller then clears the pending jump (src/app/read/pdf.rs:1848-1851). When the rectangle fits, constrain the preferred pan to `[bottom - vp.vp_h, top]` before applying page limits. This preserves one-third positioning when it does not clip the rectangle.

### src/app/read/pdf/worker.rs:265 [id 4952765813]

** Minor** · **Functional Correctness** · **Quick win**

**Update PDF help for the changed search stopping behavior.**

A search can now stop during page extraction when its remaining active-work budget expires. The matching step uses the same deadline. However, this PR does not update `assets/help`.

Update `assets/help/42-read-a-pdf.md:63-72` to explain the active-work limit, the timeout result, and retention of results from completed pages. The timeout status already existed; the changed within-page stopping behavior needs documentation.

As per path instructions, “a change a writer can see or press … updates the help in assets/help in the same pull request.”

_Source: Path instructions_

### src/catalogue/review.rs:150 [id 4952765857]

** Minor** · **Functional Correctness** · **Quick win**

**Update in-app help for the changed import review.**

`assets/help/42-read-a-pdf.md:9-32` still describes the old workflow, and this PR does not update `assets/help`. Explain that a scan can switch to `PDF ready`, that helper failures can leave metadata unavailable without requiring **Keep file**, and that an audio file can be rejected if its header does not match its format. Also explain when catalogue prefill keeps the current Type or requires an explicit choice.

As per path instructions, “a change a writer can see or press … updates the help in assets/help in the same pull request.”

_Source: Path instructions_

### src/catalogue/review.rs:359 [id 4952765869]

** Minor** · **Functional Correctness** · **Quick win**

**Do not report “no selectable text” after an incomplete scan.**

If the helper times out on page 4, the background scan stops before checking page 5. The status still says “no selectable text,” just as it does after a complete all-image scan. Track an incomplete scan separately. If a page error is local and the session is still usable, continue to later pages; if the helper is gone, show that the check could not finish. Keep `PDF ready` when the scan actually finds text.

Also applies to: 394-394

### src/catalogue/review.rs:1307 [id 4952765883]

** Minor** · **Data Integrity & Integration** · **Quick win**

**Compare catalogue field data, not just display text.**

If a PDF already supplies `Plato` and the writer applies a Crossref result whose author is `{"family":"Plato"}`, `same_text` skips the new author data. Save then writes `{"literal":"Plato"}`. The publisher row has the same problem: applying a catalogue `container-title` with the same text as the current publisher leaves the old role in place.

For explicit application, treat a different author structure or publisher role as a field change even when the text matches. Use that same identity when saving alternatives. Continue to protect edited fields and leave nonblank fields alone during automatic prefill.

### src/catalogue/review.rs:1379 [id 4952765898]

** Minor** · **Functional Correctness** · **Quick win**

**Treat equivalent ISBN-10 and ISBN-13 values as the same identifier.**

If the local ISBN is `0807083690` and the matching DOI result carries `9780807083697`, WrOS marks the result conflicting and skips prefill. These are equivalent ISBNs. `query::isbn` removes formatting but retains the original length, so a string comparison does not establish a conflict. Compare canonical ISBNs in both the local conflict and exact-match checks. Keep the original value for display. ([isbn-international.org](https://www.isbn-international.org/content/isbn-calculator))

### src/pdf_reader/worker.rs:162 [id 4952765919]

** Minor** · **Functional Correctness** · **Quick win**

**Pages with text only outside the crop box can show "PDF ready".**

`page_has_visible_text` returns true for any non-whitespace, non-control character. It does not check where that character is drawn. PDFium's text page includes characters outside the crop box by default, as its text-API header notes. The text reader skips those glyphs (`src/pdf_reader/worker.rs:325-326`). A scan whose only text is outside the crop box can therefore switch to "PDF ready" while the reader has nothing to select.

Count only characters whose bounds intersect the crop box, using the same test as the text path. Pass the crop box into the probe, as the text request already does. Add a case with one glyph outside the crop box, and expect no text.

### src/pdf_reader/worker.rs:761 [id 4952765930]

** Minor** · **Functional Correctness** · **Heavy lift**

**Catalogue prefill can use XMP from an older PDF revision.**

When the newest cross-reference section is an xref stream that replaces the XMP object under the same object number, WrOS can prefill the old title and DOI. The xref-stream branch reads `/Root` and `/Prev` but does not record the stream's own object entries. The walk then reaches an older classic table, which supplies the old offset. `read_xmp` accepts that old packet and does not fall back. PDF requires the most recent copy of an object to take precedence ([udp.adobe.io](https://udp.adobe.io/document-services/docs/assets/35e4369068f86065372c18787171a17e/PDF_ISO_32000-1.pdf#page=56)).

Decode the entries in xref streams, and give them precedence over older sections. If a newer section cannot be resolved, do not report XMP from an older section as the active metadata. Add a test with a stream update of the same object number, next to the classic-table test.

### src/pdf_reader/worker.rs:776 [id 4952765942]

** Minor** · **Data Integrity & Integration** · **Quick win**

**Use `/Length` to delimit the XMP stream.**

An XMP title such as `About endstream` or `About endobj` can make WrOS drop the entire packet. The two byte searches can cut the stream inside the title. The XML closing tag is then missing, and the helper returns empty XMP without trying the fallback. Use the declared stream length within the existing byte limit. Check the object and stream terminators after the data, not inside it. ([udp.adobe.io](https://udp.adobe.io/document-services/docs/assets/35e4369068f86065372c18787171a17e/PDF_ISO_32000-1.pdf#page=56))

Also applies to: 803-804

### src/pdf_reader/worker.rs:788 [id 4952765957]

** Minor** · **Data Integrity & Integration** · **Quick win**

**Read the active XMP when the catalogue uses an escaped PDF name.**

A catalogue entry such as `/Meta#64ata 2 0 R` is equivalent to `/Metadata 2 0 R`. The byte search misses the escaped name and returns empty XMP as a successful result. That skips the fallback scan that previously found the packet, so the review loses its XMP suggestions. Decode PDF names before looking up the catalogue key. Keep the empty result for a catalogue that actually has no metadata entry. ([udp.adobe.io](https://udp.adobe.io/document-services/docs/assets/35e4369068f86065372c18787171a17e/PDF_ISO_32000-1.pdf#page=56))

### src/pdf_reader/worker.rs:980 [id 4952765967]

** Minor** · **Data Integrity & Integration** · **Quick win**

**Decode valid XML character references with leading zeros.**

A title containing `&#00000000065;` used to prefill as `A`. The new 12-byte limit leaves the reference as literal text even though it is valid XML. Keep the short lookahead for named entities, but parse numeric references in one forward pass with checked arithmetic. Preserve malformed references and the linear handling of repeated ampersands. ([w3.org](https://www.w3.org/TR/xml/))

### src/ui_tests/pdf_review.rs:273 [id 4952765973]

** Minor** · **Functional Correctness** · **Quick win**

**Assert that the second Esc returns to Library.**

The test only checks that `Local Sample` disappears. It would also pass if Esc sent the writer to an unrelated screen that makes no requests and saves nothing. Assert a Library-specific heading or view state after the second Esc.

### src/ui_tests/pdf_review.rs:527 [id 4952765982]

** Minor** · **Functional Correctness** · **Quick win**

**Wait for the stale record, not just the fetch.**

`finished_rx` fires inside `GatedFetch::fetch`, before the resolver sends its record. Ten yields do not ensure that the record arrives before Save. If the Crossref UI stops cancelling the old resolve, this test can still pass because the review closes before the stale record arrives.

Synchronize on the resolver's send attempt, then tick the open review before saving. That tests whether the stale result can replace the Crossref details while the review is still active.

