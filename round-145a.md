# WrOS, Neon round 145, part a: PDF scroll and catalogue lookups

Rounds 141 and 142 are pull request 258, now in its final review, so leave that branch alone. Astra (a separate reviewer) kept reading Neon's round 141 files line by line and found the Majors below. They go on a new branch, `neon/sweep-r145`, cut from round 142's branch. **Start from the current `origin/neon/sweep-r145`**:
`git fetch origin neon/sweep-r145 && git checkout -B neon/sweep-r145 origin/neon/sweep-r145`.

The findings are information: check each against the code.
- Fix the real ones, one commit each, with a test that fails without the fix (each finding names
  the test it wants). Subject: `Fix <finding id>: <what changed>`.
- **Show the test failing first:** run each new test before your fix and put the failure line in
  the report.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working.
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes, menu paths with `›`).

Your files: `src/app/read/pdf.rs` and `src/app/read/pdf/*.rs`, `src/catalogue/{review,search,crossref,query}.rs`, their tests, and `assets/help/42-read-a-pdf.md` and the catalogue help topic. Nothing else.  **Do not touch `apps/mobile`.**

**Compile before you deliver:** clean old targets, one target dir, `-j2`, then
`cargo clippy --workspace --all-targets -- -D warnings`, your new tests and the existing tests of
the modules you touched. If the disk runs out, say so plainly.

Deliver `WrOS-Neon-result-r145a.zip` with `NEON_REPORT.md` (a table: finding id, verdict, fix
in a line, test, failure before the fix, result after, as actually run) and
`git format-patch origin/neon/sweep-r145..HEAD`. No credentials, and never ask for any.

## Astra's findings

### NREV-141-008 · Major · real

src/app/read/pdf.rs:1199,1852–1900 Reader::poll restores a selection for Shift-O without requesting a scroll to it. In Fitted text at 80×24 open a highlight on line 50 of a 60-line PDF page. go sets top to 0. The selection exists and Copy acts on it while the reader shows the first screen. Only jump_to_hit sets pending_scroll_to. This is distinct from the late reply and search cases.

Queue a reveal of the restored range after rehydration. Apply it after wrapping and cancel it if the writer changes pages.

Extend the successful restore case to draw a long page at 80×24. Assert the selected words are visible on the first settled frame and copy returns those words.
CR249-037/038 follow-up. With width 5 and text "a abcde", Up from column 3 on row two returns line.end of row one (unit_for_row_col), now the start of row two. Down across a short soft wrap can skip a row. End on a full-width final row appends a space outside the viewport. Check rendered cells and movement, not only spans.

### NREV-141-009 · Major · real

src/catalogue/review.rs ReviewLookup::start clears candidates on every lookup. Repeat a successful ISBN query in the same review. src/catalogue/search.rs Search::edit ignores the unchanged line and submit reuses identical cached hits with status Done. Neither refresh marks a change, so tick never reconciles the new generation. Review reports zero candidates and the writer cannot select the previous match.

Mark a new generation for reconciliation on the next tick even if the cached rows and status are unchanged. Reset any open editions list too.

Repeat exact_isbn_lookup_targets_open_library_and_prefills_blanks with the same plan after settling the first lookup. Assert one selectable candidate after each submission and one fixture request total.

### NREV-141-010 · Major · real

src/catalogue/crossref.rs parse_doi passes the requested DOI straight to work_hit, ignoring message.DOI. A request for 10.1000/a answered with 10.1000/b and its author becomes an exact match for a. ReviewLookup::reconcile_hits then prefills b's author and year under a without a choice. CR249-061 checks another field after this substitution.

Reject a contradictory returned DOI or retain the actual DOI and require explicit selection. Compare case insensitively.

Use FixtureFetch to answer the a endpoint with crossref_single_doi_body for b. Assert no automatic author or year and no hit labelled a. Keep a case-only match as a positive control.

### NREV-141-011 · Major · real

src/catalogue/query.rs classify and is_address exclude every doi.org host from Address even when doi() failed. With online @ search enabled, type https://user:private@doi.org/10.1000/example and pause. Search::edit and Line::prepare treat the entire URL as text after 500 ms, sending credentials to Open Library and Crossref before Enter. LookupPlan::from_input also accepts it despite excluding web URLs.

After exact DOI recognition, treat all remaining HTTP(S) URLs as addresses. Reject userinfo before submission and prevent it entering stored citations.

Extend an_address_is_fetched_only_on_submit with a dummy userinfo DOI URL. Assert zero fixture requests after the pause and rejection by review. Preserve the ordinary DOI URL test.

