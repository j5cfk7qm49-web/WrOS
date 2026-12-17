# WrOS, Neon round 161: reader state, the PDF view and boot tests

These batches were written by Astra (a separate reviewer) after a full scan of WrOS. They say "Codex
Astra" in places: the owner has given them to Neon, and Astra reviews your fixes afterwards. Ignore
any line about who runs GitHub VMs, which scripts to run on Windows, or who pushes: the coordinator
does all of that.

**Start from the current `origin/neon/sweep-r161`**:
`git fetch origin neon/sweep-r161 && git checkout -B neon/sweep-r161 origin/neon/sweep-r161`.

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

**VM tests:** these batches name GitHub VM tests (epub-reader, desk-session, start-frames, boot-unlock-login). You can't run them; the coordinator runs them before merging. Keep your changes inside what each batch asks so those tests stay meaningful.

**Saved formats:** do not add, remove or rename fields in anything WrOS saves. If a fix needs that,
stop on that finding and say so in the report instead.

**This is a queue.** Read `queue.md` on neon/prompts first
(https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/queue.md). Work down the
batches in order and take as many findings as you can; package when done or near your limit. Some
findings may already be fixed: if so name the commit and test and change nothing.

**Building, and the shared disk:** every Neon session shares one sandbox disk of about 4 GB.
Use `CARGO_TARGET_DIR=/tmp/target-r161`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`,
`CARGO_PROFILE_TEST_DEBUG=0`, `-j2`, and check `df -h /` first (under 1.5 GB free: don't build).
- App code (`src/`) is in `grimoire-tui`: you can't link its tests, but **do compile them**:
  `cargo check -j2 -p grimoire-tui --tests` (needs about 2 GB free; skip and say so if less). Say what
  each new test should print on the old code; the coordinator runs it.
- Don't run workspace-wide clippy or link the `grimoire-tui` test binary. Delete `/tmp/target-r161`
  before you package. Never touch another session's `/tmp` folders.

Other Neon sessions work at the same time on PDF capture and the PDF helper, the EPUB reader, and Brain. Stay in the files each batch lists.

Deliver `WrOS-Neon-result-r161.zip` (Python's `zipfile`) with `NEON_REPORT.md` (a table: finding id,
verdict, fix in a line, test, failure before the fix (as run, or as expected if you couldn't run it),
checks run) and `git format-patch origin/neon/sweep-r161..HEAD`. No credentials, and never ask for any.

# A09-reader-state · section A

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — epub-reader desk-session.

Files — src/app/overlays/shelf.rs, src/app/read.rs, src/app/read/pdf/library.rs, src/app/read/pdf/state.rs, src/app/read/reader/state.rs

Also present upstream — src/app/overlays/shelf.rs. Minimal fixes only in shared files.

Review together — Separate missing from unreadable state. Flush both readers before moving project state, abort on error and retain dirty records. Reopen after a successful retry. For filing remove only the shadowed worker and its poll call, keep duplicate dialogs, metadata review and cancellation.

Existing guards — rc28_read_catalog_preview_waits_for_the_current_input, preview_offers_readable_filing_for_legacy_pdf_attachment, catalogue_picks_join_their_work_and_reuse_editions

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### A · CR249-002 · Minor · Do not hide EPUB import review behind an open PDF

src/app/read.rs:1095 — draw

Failure case — With a PDF open, File › Add an EPUB still opens the picker. After the copy succeeds, the picker closes and installs an EPUB review. The PDF still draws first and receives Enter first , so the writer cannot see or confirm the import until they close the PDF. Require the writer to return to Library before starting Add an EPUB, as Review drops does, or suspend the PDF successfully before opening the picker. Keep Add an EPUB available from the Library list.

First regression — src/app/read.rs · rc36_cr249_002 — With a PDF open, File › Add an EPUB still opens the picker. After the copy succeeds, the picker closes and installs an EPUB review. Verify the following outcome. Check for an open PDF before offering EPUB import and direct the writer to Library, preserving the current PDF and any pending edits.

Change — Check for an open PDF before offering EPUB import and direct the writer to Library, preserving the current PDF and any pending edits.

### A · CR214-061 · Minor · Keep pending bookmarks when switching projects

src/app/read.rs:197 — close_readers / suspend_epub

Failure case — If a reader-record save fails, opening another project still discards the pending bookmark. The new reset call at src/app/overlays/shelf.rs:487 reaches this assignment. The project-save guards do not check the reader. Reader::drop retries once, but ignores another failure. Check suspend_epub() before permitting the project switch. If it fails, keep the current reader and show the notice. Otherwise, reopening after storage recovers loads the old bookmarks.

First regression — src/app/read.rs · rc36_cr214_061 — Keep pending bookmarks when switching projects. Exercise if a reader-record save fails, opening another project still discards the pending bookmark.

Change — Keep pending bookmarks when switching projects. Check suspend_epub() before permitting the project switch.

### A · CR214-032 · Minor · Do not overwrite bookmarks after a failed read

src/app/read/reader/state.rs:35 — load

Failure case — If an existing record is unreadable but its directory allows replacement, Record::load returns the same empty record as it does for a new book. Opening a chapter schedules a last-place save. That save can replace the existing file with an empty bookmark list without the writer editing any bookmarks. Start with an empty writable record only when the file does not exist. Report other read failures and preserve the existing file.

First regression — src/app/read/reader/state.rs · rc36_cr214_032 — If an existing record is unreadable but its directory allows replacement, Record::load returns the same empty record as it does for a new book. Opening a chapter schedules a last-place save. Verify the following outcome. Treat only NotFound as a new record. Mark other failed reads as write-inhibited in memory and fail automatic persistence until a successful reload. Preserve pending bookmarks and bytes.

Change — Treat only NotFound as a new record. Mark other failed reads as write-inhibited in memory and fail automatic persistence until a successful reload. Preserve pending bookmarks and bytes.

### A · CR249-011 · Minor · Do not overwrite PDF bookmarks after a read error

src/app/read/pdf/state.rs:34 — load

Failure case — If an existing sidecar cannot be read but its directory is writable, WrOS treats the sidecar as empty. The first loaded page then saves that empty record over the existing file. The atomic writer can replace the file without opening the old copy. This erases saved bookmarks and the view preference. Treat NotFound as a new record. For other read errors, report the problem and disable automatic replacement until the record can be read or the writer explicitly resets it.

First regression — src/app/read/pdf/state.rs · rc36_cr249_011 — If an existing sidecar cannot be read but its directory is writable, WrOS treats the sidecar as empty. The first loaded page then saves that empty record over the existing file. Verify the following outcome. Distinguish NotFound from an invalid or unreadable PDF sidecar. Block replacement until reload succeeds and retain unsaved changes.

Change — Distinguish NotFound from an invalid or unreadable PDF sidecar. Block replacement until reload succeeds and retain unsaved changes.

### C · CR249-031 · Minor · Save the PDF reading place before switching projects

src/app/overlays/shelf.rs:455 — load_book

Failure case — If a writer moves to a cached PDF page and switches projects before the next save, reopening the PDF returns to the previous saved page. The cache-hit path only sets dirty. The project switch drops the reader without flushing it. Flush before moving Commonplace to the new project. If the save fails, leave the current project and reader open and report the error, as ordinary PDF close does.

First regression — src/app/overlays/shelf.rs · rc36_cr249_031 — Save the PDF reading place before switching projects. Exercise if a writer moves to a cached PDF page and switches projects before the next save, reopening the PDF returns to the previous saved page.

Change — Save the PDF reading place before switching projects. Flush before moving Commonplace to the new project.

### A · CR249-034 · Trivial · Remove the shadowed attachment pipeline

src/app/read/pdf/library.rs:226 — on_read_filing_key

Failure case — on_read_pdf_key handles Enter for every absolute PDF or audio path accepted here before on_read_filing_key runs. The second path at src/app/read/pdf/library.rs:240-286 has its own worker and files directly without metadata review. Remove that path and its staging state and poller. Keep the duplicate dialog used by the live review path. This leaves one route to maintain when supported formats or keep-file rules change.

First regression — src/app/read/pdf/library.rs · rc36_cr249_034 — Remove the shadowed attachment pipeline. Exercise on_read_pdf_key handles Enter for every absolute PDF or audio path accepted here before on_read_filing_key runs.

Change — Remove the shadowed attachment pipeline. Remove that path and its staging state and poller.

## Boundaries and checks

Separate missing from unreadable state. Flush both readers before moving project state, abort on error and retain dirty records. Reopen after a successful retry. For filing remove only the shadowed worker and its poll call, keep duplicate dialogs, metadata review and cancellation.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Read an EPUB (40), Read a PDF (42) and Library entry points in Every key (24). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

# A12-pdf-view · section A

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — desk-session.

Files — assets/help/42-read-a-pdf.md, src/app/read/pdf.rs, src/app/read/pdf/worker.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Require loaded page facts before consuming reattach. Key label and search replies by request. Test failed page, stale reply, Esc and retry. Invalidate mark geometry after edits and reserve current selection first.

Existing guards — two_column_original_overlays_exclude_right_column_for_selection_search_and_marks, reattach_refuses_a_selection_that_cannot_be_saved_but_allows_page_only, page_turns_filling_worker_queue_stay_open_and_land_on_latest_page

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### A · CR249-006 · Minor · Do not restore a source selection after the writer leaves its page

src/app/read/pdf.rs:975 — poll

Failure case — If a writer opens a saved highlight and turns to the next page before the original page reply arrives, navigation clears the selection. The late reply installs it again before checking the current target. The new page can draw a highlight at the old glyph offsets, while Copy uses the old page. Tie the restore to the current navigation request. Discard it when the writer moves away, but still restore the highlight if they stay on the source page.

First regression — src/app/read/pdf.rs · rc36_cr249_006 — Do not restore a source selection after the writer leaves its page. Exercise if a writer opens a saved highlight and turns to the next page before the original page reply arrives, navigation clears the selection.

Change — Do not restore a source selection after the writer leaves its page. Discard it when the writer moves away, but still restore the highlight if they stay on the source page.

### A · CR249-007 · Trivial · Cache resolved Brain marks between frames

src/app/read/pdf.rs:1603 — draw

Failure case — Every redraw resolves every mark again, even when only the viewport moved. With 100 marks and 5,000 fitted units, the fitted-span lookup alone visits 500,000 units per frame. Anchor resolution also rebuilds the page-character vector for each mark. Compute the fitted ranges when page data or marks change. Keep only geometry and clipping work in the draw path.

First regression — src/app/read/pdf.rs · rc36_cr249_007 — Cache resolved Brain marks between frames. Exercise every redraw resolves every mark again, even when only the viewport moved.

Change — Cache resolved Brain marks between frames. Compute the fitted ranges when page data or marks change.

### A · CR249-008 · Minor · Pan to the selected search result in Original page view

src/app/read/pdf.rs:1603 — draw

Failure case — If a match is below the visible area at high zoom, Enter closes the search panel but leaves the match offscreen. The jump records a position , but only Fitted text uses it to scroll. In Original page, use the match's glyph bounds to bring it into view when the page is ready. Keep the existing fitted-text jump.

First regression — src/app/read/pdf.rs · rc36_cr249_008 — Pan to the selected search result in Original page view. Exercise if a match is below the visible area at high zoom, Enter closes the search panel but leaves the match offscreen.

Change — Scroll Original to the fitted hit bounds after geometry arrives and clamp both axes.

### A · CR249-072 · Minor · Keep the active selection visible when saved marks fill the overlay limit

src/app/read/pdf.rs:1918 — original_page_overlays

Failure case — If saved marks contribute 4,096 glyph rectangles, they use the entire allowance before the helper reaches the active selection. In Original view, the writer then sees no selection highlight even though Copy can still copy it. The previous frame call drew the selection separately from the mark and search limit. Reserve capacity for the active selection before spending the remaining allowance on saved marks. Keep drawing the selection above those marks.

First regression — src/app/read/pdf.rs · rc36_cr249_072 — Keep the active selection visible when saved marks fill the overlay limit. Exercise if saved marks contribute 4,096 glyph rectangles, they use the entire allowance before the helper reaches the active selection.

Change — Keep the active selection visible when saved marks fill the overlay limit. Reserve capacity for the active selection before spending the remaining allowance on saved marks.

### A · CR249-073 · Trivial · Test deferred dispatch without a stale page reply

src/app/read/pdf.rs:854 — flush_pending_jobs

Failure case — Poll once after draining the job queue, before injecting Event::Page(0). Assert that the latest target is sent on that poll. The injected stale reply currently sends the target through the separate retry at src/app/read/pdf.rs:1115-1119, so the new test would pass even if flush_pending_jobs stopped dispatching staged work.

First regression — src/app/read/pdf.rs · rc36_cr249_073 — Test deferred dispatch without a stale page reply. Exercise poll once after draining the job queue, before injecting Event::Page(0).

Change — Test deferred dispatch without a stale page reply. Assert that the latest target is sent on that poll.

### A · CR249-004 · Minor · Keep reattach pending until the destination page loads

src/app/read/pdf.rs:419 — on_read_pdf_key

Failure case — If a writer presses Enter while the replacement PDF is loading, WrOS silently cancels reattach. The key guard accepts Enter , then take() removes the pending action before the cache lookup. When the page arrives, another Enter cannot confirm it. Check that the destination page is ready before taking the pending action. If it is still loading, show a wait message and keep the action.

First regression — src/app/read/pdf.rs · rc36_cr249_004 — Keep reattach pending until the destination page loads. Exercise if a writer presses Enter while the replacement PDF is loading, WrOS silently cancels reattach.

Change — Keep reattach pending until the destination page loads. Check that the destination page is ready before taking the pending action.

### A · CR249-005 · Minor · Do not replace a source reference with a page the reader could not open

src/app/read/pdf.rs:419 — on_read_pdf_key

Failure case — If the replacement PDF returns a page-facts error, the reader caches an error entry with no page facts. That entry passes the reattach check. Enter then saves the new hash and page, removes the old anchor, and reports success. Reject error entries without changing the saved note. A scanned page with valid page facts should remain eligible for page-only reattach.

First regression — src/app/read/pdf.rs · rc36_cr249_005 — Do not replace a source reference with a page the reader could not open. Exercise if the replacement PDF returns a page-facts error, the reader caches an error entry with no page facts.

Change — Do not replace a source reference with a page the reader could not open. Reject error entries without changing the saved note.

### A · CR249-070 · Minor · Release the label lookup state when Esc cancels an unsent request

src/app/read/pdf.rs:854 — flush_pending_jobs

Failure case — If a slow search keeps the worker busy, repeated search submissions can fill the queue without setting the reader's busy flag. A label lookup then enters pending_label and sets busy and scan. If the writer presses Esc before dispatch, the flush drops the lookup. The worker cannot send the Event::Labels that normally clears both fields. The next label lookup can report “Wait for the PDF request to finish” even after the search ends. Clear the state owned by the discarded lookup. Preserve any page loading state, and keep completion handling for lookups that were sent.

First regression — src/app/read/pdf.rs · rc36_cr249_070 — Release the label lookup state when Esc cancels an unsent request. Exercise if a slow search keeps the worker busy, repeated search submissions can fill the queue without setting the reader's busy flag.

Change — Release the label lookup state when Esc cancels an unsent request. Clear the state owned by the discarded lookup.

### A · CR249-071 · Minor · Tell the writer when a selection exceeds the highlight limit

src/app/read/pdf.rs:896 — snapshot

Failure case — On a two-column page with 65 short left-column lines interleaved with right-column lines in native order, the writer can select and copy the left column. But snapshot forwards 65 runs, and capture returns None because its limit is 64. Pressing h asks the writer to select words again. The quote path also treats the selection as absent. Distinguish an unsupported selection from no selection. Keep quoting available when only the saved-anchor limit is exceeded, and give the writer a way to shorten a highlight. If the limit remains writer-visible, explain it in the relevant help topics.

First regression — src/app/read/pdf.rs · rc36_cr249_071 — Tell the writer when a selection exceeds the highlight limit. Exercise on a two-column page with 65 short left-column lines interleaved with right-column lines in native order, the writer can select and copy the left column.

Change — Tell the writer when a selection exceeds the highlight limit. Distinguish an unsupported selection from no selection.

### A · CR249-039 · Minor · Keep a cancelled label lookup from completing the next lookup

src/app/read/pdf/worker.rs:141 — run_loop

Failure case — Start label lookup A, press Esc, then turn to an uncached page before A runs. The worker can serve that page first. Its reply clears busy, so the writer can submit lookup B while A’s cancellation reply is still outstanding. A returns an empty result, and the UI can accept it as B’s result and report “No such PDF page label.” B’s real answer then has no lookup panel to complete. Carry the lookup ID or its cancellation token in Event::Labels. Reject a stale reply before clearing the current lookup’s state.

First regression — src/app/read/pdf/worker.rs · rc36_cr249_039 — Keep a cancelled label lookup from completing the next lookup. Exercise start label lookup A, press Esc, then turn to an uncached page before A runs.

Change — Keep a cancelled label lookup from completing the next lookup. Carry the lookup ID or its cancellation token in Event::Labels.

### A · CR249-040 · Minor · Apply the remaining scan budget to the next page

src/app/read/pdf/worker.rs:141 — run_loop

Failure case — A search at 29.9 seconds of active scan time can start another page. That page can use separate five-second windows for facts and text, and the worker can publish its hits before checking the scan limit again. This exceeds the stated 30-second active-scan limit even without foreground interruptions. Carry the remaining budget through both requests and result publication. Keep results accepted before the deadline.

First regression — src/app/read/pdf/worker.rs · rc36_cr249_040 — Apply the remaining scan budget to the next page. Exercise a search at 29.9 seconds of active scan time can start another page.

Change — Apply the remaining scan budget to the next page. Carry the remaining budget through both requests and result publication.

### A · CR249-041 · Minor · Stop adding matches after the writer cancels search

src/app/read/pdf/worker.rs:141 — run_loop

Failure case — If the writer presses Esc while a page is being processed, the UI records Cancelled without changing the search ID. The worker can still send that page’s hits , and the receiver adds them because the ID still matches. The cancelled search can gain new matches after the writer closes it. Reject hit events when their search is no longer running. Keep the hits accepted before cancellation and leave the open PDF usable.

First regression — src/app/read/pdf/worker.rs · rc36_cr249_041 — Stop adding matches after the writer cancels search. Exercise if the writer presses Esc while a page is being processed, the UI records Cancelled without changing the search ID.

Change — Stop adding matches after the writer cancels search. Reject hit events when their search is no longer running.

## Boundaries and checks

Require loaded page facts before consuming reattach. Key label and search replies by request. Test failed page, stale reply, Esc and retry. Invalidate mark geometry after edits and reserve current selection first.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Read an EPUB (40), Read a PDF (42) and Library entry points in Every key (24). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. Assigned help — assets/help/42-read-a-pdf.md. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

# C06-boot-tests · section C

**Codex Astra medium for supervised sensitive paths.** Sensitive. GitHub VMs — start-frames boot-unlock-login.

Files — src/session_ui_tests.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Observe requests with a recording backend including a dark positive control. Test only, no theme, startup or power handler changes.

Existing guards — accepted_themes_reach_the_start_screen_after_another_system_request_finishes, daylight_slate_paints_canvas_and_surface_and_never_syncs_to_boot_theme, an_existing_theme_is_carried_to_the_start_screen_once_after_an_update

Sensitive review boundaries

- CR248-001 — Record boot requests through the enabled test backend for menu selection and startup sync. Assert zero requests for Daylight Slate and one for an eligible dark change.
- I246-7 — Use the same recording backend for both assertions and show that removing either light-theme guard fails the test.

Test observations only. No runtime change.

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### C · CR248-001 · Minor · Check boot requests instead of busy

src/session_ui_tests.rs:246 — daylight_slate_paints_canvas_and_surface_and_never_syncs_to_boot_theme

Failure case — These assertions cannot detect an unwanted boot rebuild request. Desk::open sets background: false. This disables system operations. When tick_deck consumes a queued theme, Deck::request returns without setting busy. Both assertions therefore pass even if both light-theme guards are removed. Use a recording backend, as in this file's accepted_themes_reach_the_start_screen_after_another_system_request_finishes test. Assert that neither path sends Request::BootTheme. Keep a dark-theme control to confirm that the backend can receive requests.

First regression — src/session_ui_tests.rs · rc36_cr248_001 — These assertions cannot detect an unwanted boot rebuild request. Desk::open sets background: false. Verify the following outcome. Record boot requests through the enabled test backend for menu selection and startup sync. Assert zero requests for Daylight Slate and one for an eligible dark change.

Change — Record boot requests through the enabled test backend for menu selection and startup sync. Assert zero requests for Daylight Slate and one for an eligible dark change.

### C · I246-7 · Minor · Record fake backend requests

src/session_ui_tests.rs:246 — daylight_slate_paints_canvas_and_surface_and_never_syncs_to_boot_theme

Failure case — Busy can be false after a boot request completes.

First regression — src/session_ui_tests.rs · rc36_i246_7 — Busy can be false after a boot request completes. Verify the following outcome. Use the same recording backend for both assertions and show that removing either light-theme guard fails the test.

Change — Use the same recording backend for both assertions and show that removing either light-theme guard fails the test.

## Boundaries and checks

Observe requests with a recording backend including a dark positive control. Test only, no theme, startup or power handler changes.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — test or comment changes only. No writer-facing change expected. Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

