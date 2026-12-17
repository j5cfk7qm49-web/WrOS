# WrOS, Neon round 141, part 4: CodeRabbit's second review of PR 256

Your round 141 work (parts 1 to 3) is pull request 256 (branch `neon/sweep-r141`). It passes every
check on the coordinator's machine (2949 tests). CodeRabbit re-reviewed it: no Majors, five inline
findings and four architecture findings, below. Two come from this week's fixes, so read them
closely. **Start from the current `origin/neon/sweep-r141`**:
`git fetch origin neon/sweep-r141 && git checkout -B neon/sweep-r141 origin/neon/sweep-r141`.

The findings are information: check each against the code.
- Fix the real ones, one commit each, with a test that fails without the fix where a test is
  possible. Subject: `Fix CR256-<comment id>: <what changed>`; for an architecture finding use
  `Fix CR256-arch-<1..4>: ...` in the order listed.
- For a finding you judge wrong, say why in the report and change nothing.
- **Notes from the coordinator:**
  - Architecture 3 and the inline `shelf.rs` finding are the same bug: check the PDF save in
    `open_copy` before extraction, as the EPUB check already does; keep the `load_book` guard.
  - Architecture 4 (Read desk path submit skipping the staged filing dialog's sharing question)
    is a regression: restore the filing handler's precedence for that prompt.
  - Architecture 1 (clipped metadata becoming a DOI): when the helper shortens a reply, mark it as
    shortened and have Catalogue not take identifiers from shortened fields. Don't go back to
    rejecting the whole reply.
  - Architecture 2: the helper should report an uncheckable page as an error, not "no text".
- **Help is part of the job** (CLAUDE.md): fix the zoom claim in `assets/help/42-read-a-pdf.md`, and
  update any help the other fixes change. Short, separate lines; don't reflow other text. Casual,
  warm, plain, short sentences, no em dashes, menu paths with `›`.

Your files are round 141's list plus the help topics it already touched. Nothing else.

**Compile before you deliver:** clean old targets, one target dir, `-j2`, then
`cargo clippy --workspace --all-targets -- -D warnings` (or `-p` the crates you touched) and your
new tests. If the disk runs out, say so plainly.

Deliver `WrOS-Neon-result-r141d.zip` with `NEON_REPORT.md` (a table: id, verdict, fix in a line,
test, result as actually run) and `git format-patch origin/neon/sweep-r141..HEAD`. No credentials,
and never ask for any.

## Inline findings
### assets/help/42-read-a-pdf.md [id 4955906965]

** Minor** · **Functional Correctness** · **Quick win**

**Do not promise that zoom retains cached page pixels.**

After a writer changes zoom, `set_zoom_index` clears the tile cache (src/app/read/pdf/page.rs:506-528). Until replacement tiles arrive, the next frame has no cached page pixels to display. The graphics backend replaces the previous placement list rather than retaining it (src/display/backend.rs:132-135).

Remove zoom from this claim, or describe the temporary redraw. Keep the panning guidance separate.

### src/app/overlays/shelf.rs [id 4955906970]

** Minor** · **Functional Correctness** · **Quick win**

**Check the PDF save before extracting a project copy.**

If a dirty PDF record cannot save, opening a copy leaves an extracted project even though WrOS refuses to open it. Retrying leaves another numbered project.

`open_copy` publishes the extracted folder before calling `load_book` (src/app/overlays/shelf.rs:283-298). This new guard then returns an error without removing that folder. The extractor chooses a new name when the destination exists (crates/grimoire-core/src/shelf.rs:461-471).

Call `flush_pdf()` before extraction in `open_copy`. Keep this guard for other `load_book` callers. A failed preflight must leave the archive unextracted; a successful preflight must allow the existing open flow.

### src/app/read/pdf/worker.rs [id 4955906975]

** Minor** · **Stability & Availability** · **Quick win**

**Report fatal helper errors before the search timeout.**

WrOS can show only a search timeout when the PDF helper has already stopped.

With 29 seconds of accumulated search work, a helper request can reach its independent five-second timeout. The call at src/app/read/pdf/worker.rs:270 allows that request to finish. `Session::request` then retires the session, but this budget check replaces the error with `SearchDone::TimedOut`. That event does not mark the reader as failed. The next helper request returns `Exited`.

Handle fatal page results before the cancellation and budget checks. Keep ordinary search cancellation and timeout handling for results that leave the session usable.

### src/app/read/reader/state.rs [id 4955906983]

** Minor** · **Functional Correctness** · **Quick win**

**Clear inhibition when the replacement is installed.**

After a recovery save installs its replacement, a directory-sync failure can block all later saves in the same reader. Restoring directory access does not resolve the refusal.

`persist` installs the replacement at Line 88. If opening or syncing the directory fails at Line 89, this flag update never runs. The next save sees that replacement and returns `Existing reader record could not be read` (src/app/read/reader/state.rs:75-78). The caller keeps the change pending, so retries encounter the same refusal (src/app/read/reader.rs:538-550).

Move the flag update immediately after successful `persist`. Continue to return directory-sync errors. This keeps the original unreadable record protected and allows retry after partial progress.

### src/pdf_reader/worker.rs [id 4955906987]

** Minor** · **Data Integrity & Integration** · **Quick win**

**Read `/Length` only from the stream dictionary.**

WrOS loses valid XMP suggestions if the dictionary contains `/Note (/Length 1)` before its real `/Length N`. This search returns `1` from the string value. The boundary check then returns empty XMP, and `read_xmp` skips its fallback (src/pdf_reader/worker.rs:900-906, src/pdf_reader/worker.rs:923-924).

Parse top-level dictionary entries for both direct and indirect lengths. Skip strings, comments, and nested values. Reusing `find_pdf_name_value_start` alone does not fix this case because it also searches inside strings. Add this case beside the existing stream-length test.

## Architecture findings (from CodeRabbit's summary; no comment id, reply on the PR as a whole)
**Architecture findings**
- **Minor · security · observed:** The helper now gives Catalogue shortened PDF metadata without marking it as shortened, so a partial DOI can become Library data. When an oversized reply is compacted, the helper can cut a DOI token in Info subject or keywords or in an XMP identifier entry. Catalogue still parses those fields as ordinary evidence, and a clipped token that meets the DOI parser’s syntax can be saved to a new edition without any lookup. With online lookup enabled, the editable preview and confirmation still control what goes to Crossref, but an exact match there cannot establish what the original PDF said. The merge base rejected the oversized reply instead. Protecting only the dedicated DOI field would leave the free-text extraction route open.
- **Trivial · reliability · observed:** Catalogue now distinguishes reported page errors and session loss from a negative scan, but it still depends on the helper to distinguish an uncheckable page from a page with no text. For a staged PDF undergoing the background scan, an unavailable crop box or failed PDFium text-page load becomes a successful false reply. If no other page yields text, the still-open review continues to say “no selectable text” rather than that the check did not finish. This remains a display error; it does not alter the staged bytes, filing destination, or Keep file requirement.
- **Minor · reliability · observed:** The project shelf publishes a ZIP copy before the PDF reader can veto the switch. On Linux, if the current project has a dirty PDF reading place that cannot be saved, Open Copy leaves the current project and reader intact but has already published the extracted project folder. The refusal does not identify or remove that folder, and retrying the same ZIP can create a numbered duplicate. The EPUB check already runs before publication; the PDF check runs only in load_book. At the merge base this PDF save failure did not veto activation, so it did not cause this publish-then-refuse outcome.
- **Minor · security · observed:** The Linux Read desk now treats submitting a local PDF or audio path as authorization to import and record the attachment without the staged filing dialog’s separate decision about sharing a file already in Commonplace. At the merge base the filing handler took precedence for this same prompt and sent the staged file to import_media_staged with sharing unconfirmed; a duplicate result opened a dialog. Head falls through to the generic handler, whose worker imports the file and whose completion records it against the selected EditionKey without asking that question. The user still chooses the path and edition. The demonstrated loss is the separate confirmation, not a write to an edition the user did not select.

[View findings in the submitted review](https://github.com/j5cfk7qm49-web/WrOS/pull/256#pullrequestreview-6383488563)
