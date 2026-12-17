# WrOS, Neon round 157: PDF capture, the PDF helper and catalogue review

These batches were written by Astra (a separate reviewer) after a full scan of WrOS. They say "Codex
Astra" in places: the owner has given them to Neon, and Astra reviews your fixes afterwards. Ignore
any line about who runs GitHub VMs, which scripts to run on Windows, or who pushes: the coordinator
does all of that.

**Start from the current `origin/neon/sweep-r157`**:
`git fetch origin neon/sweep-r157 && git checkout -B neon/sweep-r157 origin/neon/sweep-r157`.

The findings are information: check each against the code.
- Fix the real ones, one commit each, with the regression test the batch names (it must fail without
  the fix). Subject: `Fix <finding id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working. No new dependencies.
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes, menu paths with `›`), then run
  `python3 -I tools/generate-keyboard-reference.py` and `python3 -I tools/check-wros.py`.
- Do not touch `apps/mobile`, `crates/grimoire-brain/src/storage.rs`, `bounded_store/` or
  `graph/bundle/` (held for a later decision).

**Saved formats:** do not add, remove or rename fields in anything WrOS saves. If a fix needs that,
stop on that finding and say so in the report instead.

**This is a queue.** Read `queue.md` on neon/prompts first
(https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/queue.md). Work down the
batches in order and take as many findings as you can; package when done or near your limit. Some
findings may already be fixed: if so name the commit and test and change nothing.

**Building, and the shared disk:** every Neon session shares one sandbox disk of about 4 GB.
Use `CARGO_TARGET_DIR=/tmp/target-r157`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`,
`CARGO_PROFILE_TEST_DEBUG=0`, `-j2`, and check `df -h /` first (under 1.5 GB free: don't build).
- App code (`src/`) is in `grimoire-tui`: you can't link its tests, but **do compile them**:
  `cargo check -j2 -p grimoire-tui --tests` (needs about 2 GB free; skip and say so if less). Say what
  each new test should print on the old code; the coordinator runs it.
- Don't run workspace-wide clippy or link the `grimoire-tui` test binary. Delete `/tmp/target-r157`
  before you package. Never touch another session's `/tmp` folders.

Other Neon sessions work at the same time on Brain's crate, `shelf.rs`, and `details.rs`. Stay in the files each batch lists.

Deliver `WrOS-Neon-result-r157.zip` (Python's `zipfile`) with `NEON_REPORT.md` (a table: finding id,
verdict, fix in a line, test, failure before the fix (as run, or as expected if you couldn't run it),
checks run) and `git format-patch origin/neon/sweep-r157..HEAD`. No credentials, and never ask for any.

# A13-pdf-capture · section A

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — none.

Files — src/app/read/pdf/capture.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Distinguish no selection from rejected spans. Check serialized size and UTF-8 boundaries for paste and typing. Preserve manual edits and original source geometry.

Existing guards — two_column_selection_quotes_saves_to_brain_and_highlights_only_left_column, contiguous_selection_and_pre_change_v1_highlight_reopen_cleanly

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### A · CR249-074 · Minor · Keep a rejected selection distinct from no selection

src/app/read/pdf/capture.rs:129 — selection_snapshot

Failure case — If a selected column produces 65 source spans, this returns None despite the nonempty selection. A page with 65 alternating left/right rows can produce that input. During reattachment, src/app/read/pdf.rs:607-634 treats this result as no selection. It clears the saved anchor, retains the old quote, and reports success. New captures also lose the selected quote, while highlights incorrectly request a selection. Return a distinct limit error. Keep the existing reference and reattachment session until the writer selects a smaller passage or explicitly chooses page-only reattachment. Preserve the current behavior for selections within the limit.

First regression — src/app/read/pdf/capture.rs · rc36_cr249_074 — Keep a rejected selection distinct from no selection. Exercise if a selected column produces 65 source spans, this returns None despite the nonempty selection.

Change — Keep a rejected selection distinct from no selection. Return a distinct limit error.

### A · CR249-075 · Minor · Budget the complete record before accepting a capture

src/app/read/pdf/capture.rs:319 — for_new_capture

Failure case — A valid split selection can no longer fit the stored record. For 64 left-column lines of 40 ASCII characters, the form retains 64 spans, 64 rectangles, a 2623-byte quote, and a 1024-byte exact quote. A compact-JSON calculation puts those fields alone above 8192 bytes, before required metadata. compose_note_body therefore rejects Save with “PDF source record exceeds size limit”. The form stays open, but an unchanged retry cannot succeed. Account for the combined serialized size when preparing the capture. Preserve the selected quote through a more compact representation, or explain the selection limit before the writer completes the form. Do not rely only on the separate field limits.

First regression — src/app/read/pdf/capture.rs · rc36_cr249_075 — Budget the complete record before accepting a capture. Exercise a valid split selection can no longer fit the stored record.

Change — Budget the complete record before accepting a capture. Preserve the selected quote through a more compact representation, or explain the selection limit before the writer completes the form.

### A · CR249-032 · Minor · Preserve quote edits when toggling line-end hyphens

src/app/read/pdf/capture.rs:459 — toggle_discretionary_hyphens

Failure case — If the writer edits the Quote field and then presses Ctrl-H, src/app/read/pdf/capture.rs:476-477 replaces the edited text with the original snapshot. This also clears the editor’s undo history. Toggling back does not restore the correction, and saving stores the replacement text. Apply an undoable transformation to the current quote, or disable the toggle after manual edits. Keep the existing toggle behavior for an unchanged quote.

First regression — src/app/read/pdf/capture.rs · rc36_cr249_032 — Preserve quote edits when toggling line-end hyphens. Exercise if the writer edits the Quote field and then presses Ctrl-H, src/app/read/pdf/capture.rs:476-477 replaces the edited text with the original snapshot.

Change — Preserve quote edits when toggling line-end hyphens. Apply an undoable transformation to the current quote, or disable the toggle after manual edits.

### A · CR249-033 · Minor · Include the incoming character in the byte-limit check

src/app/read/pdf/capture.rs:510 — handle_key

Failure case — With 4095 ASCII bytes in Quote, typing é passes current_len < limit at src/app/read/pdf/capture.rs:540-541 and produces 4097 bytes. Saving then fails with “Invalid PDF quote” because the reference limit is 4096 bytes. Check current_len + ch.len_utf8() before insertion, as paste already does. The form remains available after this failure, so Backspace currently permits recovery.

First regression — src/app/read/pdf/capture.rs · rc36_cr249_033 — Include the incoming character in the byte-limit check. Exercise with 4095 ASCII bytes in Quote, typing é passes current_len < limit at src/app/read/pdf/capture.rs:540-541 and produces 4097 bytes.

Change — Include the incoming character in the byte-limit check. Check current_len + ch.len_utf8() before insertion, as paste already does.

## Boundaries and checks

Distinguish no selection from rejected spans. Check serialized size and UTF-8 boundaries for paste and typing. Preserve manual edits and original source geometry.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Read an EPUB (40), Read a PDF (42) and Library entry points in Every key (24). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

# A16-pdf-helper · section A

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — none.

Files — src/pdf_reader/protocol.rs, src/pdf_reader/text.rs, src/pdf_reader/worker.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Check empty and malformed optional metadata separately from file failure. Use active catalog fixtures, bounded entity work and a total ordering for mixed boxes. Keep wire compatibility.

Existing guards — two_column_source_spans_unit_bounds_and_search_exclude_right_column, single_column_contiguous_source_spans_stays_single_span

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### A · I246-8 · Minor · Apply common format validation during extraction and protocol checks

src/pdf_reader/protocol.rs:80 — DocumentMetadata::valid

Failure case — Control checks miss format characters like U+202E.

First regression — src/pdf_reader/protocol.rs · rc36_i246_8 — Apply common format validation during extraction and protocol checks. Exercise control checks miss format characters like U+202E.

Change — Apply common format validation during extraction and protocol checks. Reject U+202E and accept accented titles.

### A · CR249-077 · Minor · Do not scan the whole page for every search hit

src/pdf_reader/text.rs:340 — source_spans

Failure case — A one-character search on a dense PDF now delays other reader jobs while it builds source spans. With 65,536 glyphs and 200 hits, source_spans visits 13,107,200 units before sorting. The previous code visited 200 units for the same span calculation. These are operation counts, not measured timings. The worker checks cancellation and serves page turns between pages, not between those scans. Index the source offsets once per projection, then build exact spans from the matched range. This also avoids the full-page scan on each Shift-arrow update without losing split-column selections.

First regression — src/pdf_reader/text.rs · rc36_cr249_077 — Do not scan the whole page for every search hit. Exercise a one-character search on a dense PDF now delays other reader jobs while it builds source spans.

Change — Do not scan the whole page for every search hit. Index the source offsets once per projection, then build exact spans from the matched range.

### A · CR249-013 · Minor · Use a consistent sort order for lines without a visual box

src/pdf_reader/text.rs:795 — compare_line_top

Failure case — A blank line can make fitted reading order unreliable on an otherwise separable two-column page. Put a visible line at top 80, a whitespace-only line, and a visible line at top 10 in that source order in the left column. The first two comparisons use source index, but the comparison between the visible lines uses their tops. That creates a cycle. Rust does not guarantee the resulting order for this comparator, but the reader reports it as Confident.

First regression — src/pdf_reader/text.rs · rc36_cr249_013 — Use a consistent sort order for lines without a visual box. Exercise a blank line can make fitted reading order unreliable on an otherwise separable two-column page.

Change — Use one transitive tuple key for all lines, including unboxed lines, with stable index ties.

### A · CR249-014 · Minor · Search can hold the PDF reader on one page for a long time

src/pdf_reader/text.rs:982 — push_unique / match_from

Failure case — A page with long runs of hyphen glyphs, combined with a long hyphen-heavy query, makes each match attempt expensive. push_unique scans the whole next list on every insert. With up to 256 query characters, one unit can cost tens of thousands of comparisons. A single search over that page can run for a long time. Cancellation and the search time budget are checked only between pages. The search call on src/app/read/pdf/worker.rs:251 does not receive the cancel flag. A cancel request, or a request for another page, waits until the current page's search returns. Require two changes: - A cancel request must stop an in-progress page search within a short, bounded delay. Pass the cancel flag into FittedText::search and check it in the start loop. - Bound the cost of deduplication in match_from. Track reachable query indices with a per-index marker, not a linear contains scan, so each unit costs O(m). The marker change alone does not fix the cancellation gap. Cancellation must also reach the search loop.

First regression — src/pdf_reader/text.rs · rc36_cr249_014 — Search can hold the PDF reader on one page for a long time. Exercise a page with long runs of hyphen glyphs, combined with a long hyphen-heavy query, makes each match attempt expensive.

Change — Poll cancellation in the outer search loop and deduplicate reachable query indices with reusable markers.

### A · CR249-015 · Minor · Keep readable PDFs fileable when optional metadata exceeds the reply limit

src/pdf_reader/worker.rs:383 — document_metadata

Failure case — A readable PDF with sixteen 4,096-byte XMP creator strings passes the individual field and list limits, but the strings alone fill the 64 KiB frame. JSON overhead then makes document_metadata return Failure::Limit. Staging treats that as a reader-limit error and never opens the review form. Keep the frame limit. Return a smaller metadata result, or distinguish metadata overflow from a document limit so review can continue without the optional fields. Do not change the rejection for PDFs that actually exceed an open-time limit.

First regression — src/pdf_reader/worker.rs · rc36_cr249_015 — Keep readable PDFs fileable when optional metadata exceeds the reply limit. Exercise a readable PDF with sixteen 4,096-byte XMP creator strings passes the individual field and list limits, but the strings alone fill the 64 KiB frame.

Change — Drop or truncate optional oversized fields on UTF-8 boundaries before framing a valid metadata reply.

### A · CR249-017 · Minor · Read XMP from the active PDF catalog

src/pdf_reader/worker.rs:503 — read_xmp

Failure case — Library review can show an old title or DOI as the current PDF's XMP metadata. If a PDF saves updated metadata as an incremental revision, the old packet can still appear earlier in the bytes. read_xmp returns that packet without resolving the active catalog's /Metadata reference. Review then receives the old values as document XMP , even though the writer can edit them before filing. Resolve the active catalog's metadata stream and bound the decoded data. If that stream cannot be read, retain PDF Info and leave XMP unavailable rather than using an unrelated packet.

First regression — src/pdf_reader/worker.rs · rc36_cr249_017 — Read XMP from the active PDF catalog. Exercise library review can show an old title or DOI as the current PDF's XMP metadata.

Change — Read XMP from the active PDF catalog. Resolve the active catalog's metadata stream and bound the decoded data.

### A · CR249-018 · Minor · Decode XMP entities without rescanning the rest of the field

src/pdf_reader/worker.rs:672 — decode_xml_entities

Failure case — Library review can spend its metadata request budget scanning a field it will truncate anyway. The packet limit permits a long list item containing literal ampersands with no semicolon, and the parser decodes it before enforcing the field cap. Every ampersand scans the rest of the item for ;. An isolated count went from 7.2 billion suffix bytes at 120,000 ampersands to 28.8 billion at 240,000. This was a control-flow count, not a Rust timing result. Use a single forward pass that stops an entity candidate at the next & or another invalid delimiter. Preserve normal entities such as &. The host timeout limits the wait, but if it fires, review falls back to no extracted metadata.

First regression — src/pdf_reader/worker.rs · rc36_cr249_018 — Decode XMP entities without rescanning the rest of the field. Exercise library review can spend its metadata request budget scanning a field it will truncate anyway.

Change — Decode XMP entities without rescanning the rest of the field. Use a single forward pass that stops an entity candidate at the next & or another invalid delimiter.

## Boundaries and checks

Check empty and malformed optional metadata separately from file failure. Use active catalog fixtures, bounded entity work and a total ordering for mixed boxes. Keep wire compatibility.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Read an EPUB (40), Read a PDF (42) and Library entry points in Every key (24). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

# A11-catalogue · section A

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — none.

Files — src/catalogue/review.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Test conflicting identifiers, manual values and late fixture replies. Preserve provenance through swaps. Use local fake media helpers only.

Existing guards — competing_matches_and_title_only_searches_never_auto_prefill, staging_validates_type_magic_bytes_symlinks_and_preserves_extension, exact_isbn_lookup_targets_open_library_and_prefills_blanks

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### A · CR249-043 · Minor · Do not replace a nonblank Type during automatic prefill

src/catalogue/review.rs:1027 — apply_record

Failure case — An exact DOI result can replace the preset book with article-journal without the writer choosing that result. Type is already populated , but the exception at src/catalogue/review.rs:1022-1023 treats it as blank. It also counts this replacement in the “Prefilled … blank fields” message. Limit automatic prefill to actual blanks. Keep Type changes available through explicit candidate selection.

First regression — src/catalogue/review.rs · rc36_cr249_043 — Do not replace a nonblank Type during automatic prefill. Exercise an exact DOI result can replace the preset book with article-journal without the writer choosing that result.

Change — Do not replace a nonblank Type during automatic prefill. Limit automatic prefill to actual blanks.

### A · CR249-044 · Minor · Keep the publisher or container role with each alternative

src/catalogue/review.rs:1027 — apply_record

Failure case — If the PDF names Journal A and an accepted catalogue result names Journal B, the review keeps Journal A as an alternative but replaces the only container marker with Journal B. Pressing Tab restores Journal A's text and provenance, but saving writes it as publisher, not container-title. Store the role with each value and swap it with the text. This also distinguishes a publisher and a container with the same display text.

First regression — src/catalogue/review.rs · rc36_cr249_044 — Keep the publisher or container role with each alternative. Exercise if the PDF names Journal A and an accepted catalogue result names Journal B, the review keeps Journal A as an alternative but replaces the only container marker with Journal B.

Change — Keep the publisher or container role with each alternative. Store the role with each value and swap it with the text.

### A · CR249-061 · Minor · Require a choice when the DOI matches but the ISBN conflicts

src/catalogue/review.rs:1090 — evaluate_candidate

Failure case — A Crossref book result can contain both the queried DOI and an ISBN. If the form has ISBN 9780807083697 and the result has ISBN 9780140328721, the DOI branch reports conflicting_id = false. The review can then add credits from the conflicting result while retaining the original ISBN. Check both identifiers for conflicts before auto-prefill. A match with no conflicting identifier should still fill blanks.

First regression — src/catalogue/review.rs · rc36_cr249_061 — Require a choice when the DOI matches but the ISBN conflicts. Exercise a Crossref book result can contain both the queried DOI and an ISBN.

Change — Require a choice when the DOI matches but the ISBN conflicts. Check both identifiers for conflicts before auto-prefill.

### A · CR249-060 · Minor · Do not prefill credits after the writer changes the DOI or ISBN

src/catalogue/review.rs:1090 — evaluate_candidate

Failure case — If a writer starts a lookup for DOI A and changes the form to DOI B while it runs, the reply still counts as exact. The edit does not invalidate the lookup , and the match checks only the original query. The form keeps DOI B but can fill blank author and publication fields from A. Saving then files the mixed record. Before auto-prefill, compare the reply with the current form. Keep the reply as a candidate if the writer has changed or cleared the queried identifier. Continue to prefill for an unchanged match or an identifier explicitly entered in the preview when the form has no conflicting value.

First regression — src/catalogue/review.rs · rc36_cr249_060 — Do not prefill credits after the writer changes the DOI or ISBN. Exercise if a writer starts a lookup for DOI A and changes the form to DOI B while it runs, the reply still counts as exact.

Change — Do not prefill credits after the writer changes the DOI or ISBN. Keep the reply as a candidate if the writer has changed or cleared the queried identifier.

### A · CR249-062 · Minor · Preserve catalogue author names when the writer leaves them unchanged

src/catalogue/review.rs:1214 — format_csl_name

Failure case — Crossref can return a family name without a given name. The form flattens it to plain text , then saves it as a literal name. Keep the original structured author value with the suggestion. Parse the display text only when the writer edits it.

First regression — src/catalogue/review.rs · rc36_cr249_062 — Preserve catalogue author names when the writer leaves them unchanged. Exercise crossref can return a family name without a given name.

Change — Preserve catalogue author names when the writer leaves them unchanged. Keep the original structured author value with the suggestion.

### A · CR249-059 · Minor · Reject non-audio files before showing audio review

src/catalogue/review.rs:161 — stage_local_media

Failure case — A nonempty text file renamed to notes.mp3 reaches review as FileStatus::Audio. The staging code validates the PDF header but has no equivalent audio check. The writer can save those bytes as an audio attachment, although the design requires rejecting the wrong file type. Check the actual audio format in shared staging so local and Drive files receive the same validation.

First regression — src/catalogue/review.rs · rc36_cr249_059 — Reject non-audio files before showing audio review. Exercise a nonempty text file renamed to notes.mp3 reaches review as FileStatus::Audio.

Change — Reject non-audio files before showing audio review. Check the actual audio format in shared staging so local and Drive files receive the same validation.

### A · CR249-042 · Minor · Do not label a PDF as damaged when its helper times out or stops

src/catalogue/review.rs:243 — inspect_staged_pdf

Failure case — If the helper times out during OPEN, review labels the PDF damaged and requires the writer to press Keep file. The same timeout during metadata retrieval is shown as “PDF ready”. Neither transport error establishes damage. Report the inspection failure separately, as for an unavailable helper. Keep the confirmation for PDFs the helper actually identifies as blocked or invalid.

First regression — src/catalogue/review.rs · rc36_cr249_042 — Do not label a PDF as damaged when its helper times out or stops. Exercise if the helper times out during OPEN, review labels the PDF damaged and requires the writer to press Keep file.

Change — Do not label a PDF as damaged when its helper times out or stops. Report the inspection failure separately, as for an unavailable helper.

## Boundaries and checks

Test conflicting identifiers, manual values and late fixture replies. Preserve provenance through swaps. Use local fake media helpers only.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Read an EPUB (40), Read a PDF (42) and Library entry points in Every key (24). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

