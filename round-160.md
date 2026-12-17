# WrOS, Neon round 160: the EPUB reader: locations, navigation, dialog and pictures

These batches were written by Astra (a separate reviewer) after a full scan of WrOS. They say "Codex
Astra" in places: the owner has given them to Neon, and Astra reviews your fixes afterwards. Ignore
any line about who runs GitHub VMs, which scripts to run on Windows, or who pushes: the coordinator
does all of that.

**Start from the current `origin/neon/sweep-r160`**:
`git fetch origin neon/sweep-r160 && git checkout -B neon/sweep-r160 origin/neon/sweep-r160`.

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

**VM tests:** these batches name GitHub VM tests (epub-reader, desk-session, wayland-lock). You can't run them; the coordinator runs them before merging. Keep your changes inside what each batch asks so those tests stay meaningful.

**Saved formats:** do not add, remove or rename fields in anything WrOS saves. If a fix needs that,
stop on that finding and say so in the report instead.

**This is a queue.** Read `queue.md` on neon/prompts first
(https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/queue.md). Work down the
batches in order and take as many findings as you can; package when done or near your limit. Some
findings may already be fixed: if so name the commit and test and change nothing.

**Building, and the shared disk:** every Neon session shares one sandbox disk of about 4 GB.
Use `CARGO_TARGET_DIR=/tmp/target-r160`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`,
`CARGO_PROFILE_TEST_DEBUG=0`, `-j2`, and check `df -h /` first (under 1.5 GB free: don't build).
- `grimoire-core` code (`crates/grimoire-core`): `cargo test -j2 -p grimoire-core <test name>`. Show each
  new test failing before its fix.
- App code (`src/`) is in `grimoire-tui`: you can't link its tests, but **do compile them**:
  `cargo check -j2 -p grimoire-tui --tests` (needs about 2 GB free; skip and say so if less). Say what
  each new test should print on the old code; the coordinator runs it.
- Don't run workspace-wide clippy or link the `grimoire-tui` test binary. Delete `/tmp/target-r160`
  before you package. Never touch another session's `/tmp` folders.

Other Neon sessions work at the same time on PDF code, Brain's crate and Outline cards. `src/app/read/reader/capture.rs` also changed on PR 260: keep your edits there small. Stay in the files each batch lists.

Deliver `WrOS-Neon-result-r160.zip` (Python's `zipfile`) with `NEON_REPORT.md` (a table: finding id,
verdict, fix in a line, test, failure before the fix (as run, or as expected if you couldn't run it),
checks run) and `git format-patch origin/neon/sweep-r160..HEAD`. No credentials, and never ask for any.

# A03-epub-locations · section A

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — epub-reader.

Files — crates/grimoire-core/src/epub/layout.rs, crates/grimoire-core/src/epub/locator.rs, crates/grimoire-core/src/epub/mod.rs, crates/grimoire-core/src/epub/reading.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Round trip source offsets through resize, Find and save. Include combining marks and duplicate chapter labels. Count matcher advances instead of timing CI.

Existing guards — reads_wros_exported_epub_with_footnotes_and_dpub_aria_notes, place_inside_a_figure_anchors_on_the_figure_element_not_text, caption_offsets_skip_wrapped_alt_text

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### A · CR214-021 · Minor · Keep keyboard selection on the caption instead of the image description

crates/grimoire-core/src/epub/layout.rs:295 — line_for_position / cell_for_position

Failure case — For a figure with a one-line [Image: Map] description and a one-line Coast caption, both lines can have a cell at byte offset zero. cell_for_position uses only the block and offset, so it resolves the first caption cell to the description row. Pressing Down from that caption cell can then select the caption again instead of moving to the following paragraph. line_for_position has the same ambiguity when it scrolls the selection into view. Use the cell’s anchor as well as its offset for positions captured from the viewport. Keep the source-offset lookup for search positions.

First regression — crates/grimoire-core/src/epub/layout.rs · rc36_cr214_021 — Keep keyboard selection on the caption instead of the image description. Exercise for a figure with a one-line [Image: Map] description and a one-line Coast caption, both lines can have a cell at byte offset zero.

Change — Keep keyboard selection on the caption instead of the image description. Use the cell’s anchor as well as its offset for positions captured from the viewport.

### A · CR214-022 · Minor · Use explicitly numbered chapters nested under parts in Contents

crates/grimoire-core/src/epub/locator.rs:151 — suggest_chapter_number

Failure case — If Contents lists “Chapter IV” under “Part One” and the chapter itself has no numbered heading, Quote into draft leaves the locator blank. crates/grimoire-core/src/epub/locator.rs:159-174 ignores every entry below depth zero, even when the entry explicitly names a chapter and links to the selected item. Recognize explicit chapter entries inside parts. Keep subordinate section headings from replacing the chapter number.

First regression — crates/grimoire-core/src/epub/locator.rs · rc36_cr214_022 — Use explicitly numbered chapters nested under parts in Contents. Exercise if Contents lists “Chapter IV” under “Part One” and the chapter itself has no numbered heading, Quote into draft leaves the locator blank.

Change — Select explicit chapter numbering beneath parts while excluding lower-level subsections.

### A · CR214-059 · Minor · Keep the enclosing chapter level through numbered subsections

crates/grimoire-core/src/epub/locator.rs:151 — suggest_chapter_number

Failure case — A writer can lose the chapter suggestion when quoting a later subsection. With <h2>Chapter 3</h2>, <h3>3.1 Intro</h3>, then <h3>Background</h3>, the numbered subsection raises chapter_heading_level to 3. The next heading inserts a None marker, so text under Background now suggests No locator instead of Chapter 3. Keep deeper subsection headings from raising the enclosing chapter boundary level. Preserve resets at actual peer chapter headings. The writer can enter the locator manually, but this contradicts the inheritance documented in assets/help/40-read-an-epub.md:59.

First regression — crates/grimoire-core/src/epub/locator.rs · rc36_cr214_059 — Keep the enclosing chapter level through numbered subsections. Exercise a writer can lose the chapter suggestion when quoting a later subsection.

Change — Keep the enclosing chapter level through numbered subsections. Keep deeper subsection headings from raising the enclosing chapter boundary level.

### A · CR214-023 · Trivial · Give the EPUB export test a scoped temporary directory

crates/grimoire-core/src/epub/mod.rs:2013 — reads_wros_exported_epub_with_footnotes_and_dpub_aria_notes

Failure case — If export or an assertion fails before cleanup, the test leaves its project in a process-ID-based directory. Use tempfile::tempdir() and keep it alive through the reader assertions. This gives each run its own directory and cleans it up on failure without changing the round-trip test.

First regression — crates/grimoire-core/src/epub/mod.rs · rc36_cr214_023 — Give the EPUB export test a scoped temporary directory. Exercise if export or an assertion fails before cleanup, the test leaves its project in a process-ID-based directory.

Change — Give the EPUB export test a scoped temporary directory. Use tempfile::tempdir() and keep it alive through the reader assertions.

### A · CR233-002 · Minor · Reuse matcher state when rejecting partial-grapheme matches

crates/grimoire-core/src/epub/reading.rs:317 — scan

Failure case — A valid search can add more than a second of uninterrupted substring work before a chapter request can proceed. Use a paragraph of 524,288 İ characters and the query ("i\u{307}").repeat(127) + "i". Both inputs fit the limits. Every candidate ends inside a folded grapheme. The retry at crates/grimoire-core/src/epub/reading.rs:360-363 therefore calls this fresh find about 524,000 times. An isolated Rust 1.100.0 -O probe measured 1.159 seconds for those retries, versus 1.188 milliseconds for the previous retained match_indices iterator. These are substring-loop timings, not whole-app timings. Use an overlap-aware matcher that retains preprocessing. Preserve retries after rejected candidates and the whole-grapheme boundary check.

First regression — crates/grimoire-core/src/epub/reading.rs · rc36_cr233_002 — Reuse matcher state when rejecting partial-grapheme matches. Exercise a valid search can add more than a second of uninterrupted substring work before a chapter request can proceed.

Change — Reuse matcher state and advance once to the next viable grapheme start.

### A · CR214-025 · Minor · Trim search text at grapheme boundaries

crates/grimoire-core/src/epub/reading.rs:317 — scan

Failure case — Find can report a hit that has no matching reader cell. In a <pre> block that starts with U+00A0, U+0301, then A, the first two characters form one grapheme. Trimming removes U+00A0 before the fold, so a search for U+0301 alone produces bytes 2..4, inside the original 0..4 grapheme. The reader then receives an offset for which layout emits no cell. Segment the original source first, then skip only complete edge graphemes that consist of whitespace. Use the same boundaries for matching and mapping.

First regression — crates/grimoire-core/src/epub/reading.rs · rc36_cr214_025 — Trim search text at grapheme boundaries. Exercise find can report a hit that has no matching reader cell.

Change — Trim search text at grapheme boundaries. Use the same boundaries for matching and mapping.

### A · CR214-060 · Minor · Keep Find responsive when rejecting matches inside one grapheme

crates/grimoire-core/src/epub/reading.rs:317 — scan

Failure case — A search can delay next-section loading for several seconds. Use one x followed by 900,000 U+0301 marks as the passage, and 500 U+0301 marks as the query. Both fit the existing limits. Each rejected match restarts find one scalar later. This visits 899,501 overlapping candidates inside one source grapheme. An isolated optimized Rust 1.100.0 probe took 5.0–6.9 seconds, versus about 1 ms for the previous match_indices path. This measured the rejection loop, not the full reader. Cancellation is checked only before each block. The shared worker cannot process a chapter request during this loop. Advance between folded source-grapheme boundaries and poll cancellation during long rejection work. Keep accepting valid overlapping whole-grapheme matches.

First regression — crates/grimoire-core/src/epub/reading.rs · rc36_cr214_060 — Keep Find responsive when rejecting matches inside one grapheme. Exercise a search can delay next-section loading for several seconds.

Change — Skip rejected starts inside the current grapheme without restarting the substring scan for each scalar.

### A · CR214-009 · Minor · Save a place in a figure description without using caption offsets

crates/grimoire-core/src/epub/reading.rs:33 — capture

Failure case — If the viewport starts on a wrapped image description and the figure has a short caption, WrOS can save a place it cannot reopen. Capture treats the description’s display offset as a caption offset and clamps it to the caption end. Resolve finds no grapheme at that offset and no excerpt to recover. The reader shows “Could not find that place” and opens at section start. Store a figure-description position separately, or save the figure start for description rows. Keep real caption offsets for positions captured from the caption.

First regression — crates/grimoire-core/src/epub/reading.rs · rc36_cr214_009 — Save a place in a figure description without using caption offsets. Exercise if the viewport starts on a wrapped image description and the figure has a short caption, WrOS can save a place it cannot reopen.

Change — Use the description text and its own grapheme coordinates for description anchors.

## Boundaries and checks

Round trip source offsets through resize, Find and save. Include combining marks and duplicate chapter labels. Count matcher advances instead of timing CI.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Read an EPUB (40), Read a PDF (42) and Library entry points in Every key (24). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

# A10-epub-navigation · section A

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — epub-reader.

Files — src/app/read/reader.rs, src/app/read/reader/capture.rs, src/app/read/reader/marks.rs, src/app/read/reader/worker.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Bind replies to the active request and source. Test cancellation during resize, an exact limit and one over, reversed selections and duplicate hrefs.

Existing guards — a_section_step_that_cannot_start_keeps_the_way_back_from_a_note, a_new_target_refuses_a_selection_it_cannot_save_and_keeps_the_old_one, closing_during_reflow_keeps_the_last_visible_place

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### A · CR214-011 · Minor · Resolve repeated spine paths consistently

src/app/read/reader.rs:357 — find_href

Failure case — A writer can open a repeated chapter from Contents but cannot follow a link to it or reopen a bookmark there. The parser accepts repeated itemrefs. Contents keeps the last occurrence, but find_href rejects both. This also makes reopening fall back to the book's start instead of restoring the passage. Use a consistent occurrence rule for path-only targets and preserve the spine occurrence for newly saved positions.

First regression — src/app/read/reader.rs · rc36_cr214_011 — Resolve repeated spine paths consistently. Exercise a writer can open a repeated chapter from Contents but cannot follow a link to it or reopen a bookmark there.

Change — Resolve repeated spine paths consistently. Use a consistent occurrence rule for path-only targets and preserve the spine occurrence for newly saved positions.

### A · CR251-008 · Minor · Ignore source-specific replies after retargeting is cancelled

src/app/read/reader.rs:445 — tick

Failure case — If a writer presses Esc while the Shift-R source load is pending, the late reply still changes the reader UI. An exact highlight reply selects the old passage again. An unresolved reply opens a blank recovery panel.

First regression — src/app/read/reader.rs · rc36_cr251_008 — Ignore source-specific replies after retargeting is cancelled. Exercise if a writer presses Esc while the Shift-R source load is pending, the late reply still changes the reader UI.

Change — Invalidate source-specific delivery on Esc while retaining ordinary page progress.

### A · CR233-003 · Minor · Keep the navigation notice when a save also fails

src/app/read/reader.rs:445 — tick

Failure case — If a writer follows a link to a missing fragment while the reading-place save fails, the worker returns the section start with “That link target is missing or ambiguous.” If that result arrives before the next tick, src/app/read/reader.rs:478 discards the navigation notice and returns only the save failure. Later ticks cannot recover the discarded notice. Combine the notices or retain one for the next tick. Keep the save failure visible without hiding why the link opened the section start.

First regression — src/app/read/reader.rs · rc36_cr233_003 — Keep the navigation notice when a save also fails. Exercise if a writer follows a link to a missing fragment while the reading-place save fails, the worker returns the section start with “That link target is missing or ambiguous.” If that result arrives before the next tick, src/app/read/reader.rs:478 discards the navigation notice and returns only the save failure.

Change — Keep the navigation notice when a save also fails. Keep the save failure visible without hiding why the link opened the section start.

### A · CR214-030 · Minor · Keep an End press made during resize reflow

src/app/read/reader.rs:389 — request / move_window

Failure case — If the writer presses End after a width reflow starts, request() has already removed the current chapter. move_window() returns false, and the End handler drops the key instead of queuing it. The reader stays near the old passage. Queue End while a same-section window is pending. Apply it when the new window arrives, using the current pane size.

First regression — src/app/read/reader.rs · rc36_cr214_030 — Keep an End press made during resize reflow. Exercise if the writer presses End after a width reflow starts, request() has already removed the current chapter.

Change — Keep an End press made during resize reflow. Apply it when the new window arrives, using the current pane size.

### A · CR251-009 · Minor · Do not treat a busy reader as an unresolved source

src/app/read/reader/capture.rs:637 — begin_source

Failure case — If a writer starts a window load, presses m, then presses Enter on a mark before completion, the passage does not open. The marks panel permits this sequence and calls begin_source. request returns false while another load is pending. This branch then opens recovery with Recovery::Open, although resolution never ran. Completing the earlier load does not retry the passage. Keep the marks list open while busy, or defer the source request until the pending load completes. Reserve recovery for an actual source-resolution failure.

First regression — src/app/read/reader/capture.rs · rc36_cr251_009 — Do not treat a busy reader as an unresolved source. Exercise if a writer starts a window load, presses m, then presses Enter on a mark before completion, the passage does not open.

Change — Do not treat a busy reader as an unresolved source. Keep the marks list open while busy, or defer the source request until the pending load completes.

### A · CR251-011 · Minor · Open the note when the selection covers the whole mark

src/app/read/reader/marks.rs:93 — mark_at_caret

Failure case — If the writer selects from before a marked phrase to after it, o does nothing. The EPUB help says o opens a note when the selection is on a mark. The hit test checks only the two endpoints, which are both outside the mark in this case. Test the normalized selection range for overlap. Keep the caret-only behavior and define which note opens if the selection overlaps several marks.

First regression — src/app/read/reader/marks.rs · rc36_cr251_011 — Open the note when the selection covers the whole mark. Exercise if the writer selects from before a marked phrase to after it, o does nothing.

Change — Open the note when the selection covers the whole mark. Test the normalized selection range for overlap.

### A · CR251-010 · Minor · Do not draw a mark that Open source cannot locate

src/app/read/reader/marks.rs:49 — place_marks

Failure case — If two spine entries reference the same XHTML file, WrOS can save and draw a highlight there, but Enter on the mark reports that the chapter is missing. The reader preserves both spine paths. Placement checks only the current chapter , while Open source requires the path to identify exactly one spine entry. Use the same spine identity check before placing the mark. If the saved path is ambiguous, keep the quote in the list, explain the ambiguity, and leave the passage unmarked. A unique spine path should still reach the existing quote resolver.

First regression — src/app/read/reader/marks.rs · rc36_cr251_010 — Do not draw a mark that Open source cannot locate. Exercise if two spine entries reference the same XHTML file, WrOS can save and draw a highlight there, but Enter on the mark reports that the chapter is missing.

Change — Do not draw a mark that Open source cannot locate. Use the same spine identity check before placing the mark.

### A · CR214-033 · Minor · Resume the current section at the exact scan-byte limit

src/app/read/reader/worker.rs:473 — step

Failure case — If the last section brings the scan to exactly 64 MiB and a chapter turn interrupts text scanning, the worker retains that section’s verified bytes and leaves its index unchanged. On retry, the >= check ends the search before it can reuse those bytes. The same section is searchable without the interruption. Allow the current checkpoint to resume at the exact limit. The archive can return its verified bytes without increasing the count and still rejects inflation beyond the cap.

First regression — src/app/read/reader/worker.rs · rc36_cr214_033 — Resume the current section at the exact scan-byte limit. Exercise if the last section brings the scan to exactly 64 MiB and a chapter turn interrupts text scanning, the worker retains that section’s verified bytes and leaves its index unchanged.

Change — Resume the current section at the exact scan-byte limit. Allow the current checkpoint to resume at the exact limit.

## Boundaries and checks

Bind replies to the active request and source. Test cancellation during resize, an exact limit and one over, reversed selections and duplicate hrefs.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Read an EPUB (40), Read a PDF (42) and Library entry points in Every key (24). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

# A05-epub-dialog · section A

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — epub-reader desk-session.

Files — assets/help/40-read-an-epub.md, src/app/read/epub.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Keep ownership of staging until commit. Exercise paste, undo, Esc, screen restore and failed refresh followed by Enter with stale results.

Existing guards — desk_round8_setup_restore_waits_for_epub_files_and_repair, a_visible_epub_dialog_keeps_paste_and_history_out_of_a_hidden_prompt, the_review_box_copes_with_a_book_that_has_no_creator_date_or_publisher

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### A · CR242-014 · Minor · Keep Quote into draft open across screen changes

src/app/read/epub.rs:427 — paired_epub_blocks_setup_restore

Failure case — If a screen changes while Quote into draft is open, the writer can lose the selected passage before pressing Insert. This guard checks EPUB dialogs and reader panels, but the quote confirmation uses Overlay::ProjectSources. The changed-screen path proceeds through src/display/desk.rs:945-958. Restoration clears the reader at src/app/read/epub.rs:393. Insert then reports “The selection changed. Open Quote into draft again.”. Validation prevents an incorrect write, but the writer must select the passage again. Defer setup restoration while the quote confirmation is open. Resume restoration after insertion or cancellation.

First regression — src/app/read/epub.rs · rc36_cr242_014 — Keep Quote into draft open across screen changes. Exercise if a screen changes while Quote into draft is open, the writer can lose the selected passage before pressing Insert.

Change — Include pending ProjectSources quotes in the setup restore blocker.

### A · CR249-003 · Minor · Mark an EPUB drop as already in Library when the writer opens its existing edition

src/app/read/epub.rs:716 — epub_dialog_key

Failure case — If a writer reviews a newly dropped copy of an already-filed EPUB, picks New edition, then chooses the existing edition in the duplicate dialog, the drop still shows as Ready on refresh. The changed flow retains the drop entry , but the existing-edition branch returns without recording a receipt. The inbox needs that receipt to show Already in Library. After successfully selecting the existing edition, record the receipt with the verified staged hash, as the PDF/audio path does. Do not record it on Esc or selection failure.

First regression — src/app/read/epub.rs · rc36_cr249_003 — Mark an EPUB drop as already in Library when the writer opens its existing edition. Exercise if a writer reviews a newly dropped copy of an already-filed EPUB, picks New edition, then chooses the existing edition in the duplicate dialog, the drop still shows as Ready on refresh.

Change — Mark an EPUB drop as already in Library when the writer opens its existing edition. Do not record it on Esc or selection failure.

### A · CR214-029 · Minor · Keep the staged EPUB if a typed filter lookup fails

src/app/read/epub.rs:716 — epub_dialog_key

Failure case — If find_editions returns an error while the writer types a filter, the ? exits after the code has taken the destination dialog. The writer loses the staged EPUB and must start the import again. Preserve the dialog and entered filter on lookup failure so the writer can retry without copying the file again.

First regression — src/app/read/epub.rs · rc36_cr214_029 — Keep the staged EPUB if a typed filter lookup fails. Exercise if find_editions returns an error while the writer types a filter, the ? exits after the code has taken the destination dialog.

Change — Keep the staged EPUB if a typed filter lookup fails. Preserve the dialog and entered filter on lookup failure so the writer can retry without copying the file again.

### A · CR214-028 · Minor · Do not accept an edition from a stale filter result

src/app/read/epub.rs:105 — refresh_destination

Failure case — Select edition A, then paste a filter for edition B. If find_editions fails once, refresh_destination has already cleared the refresh flag. After the store recovers, Enter still selects A from the old rows. The review does not show the edition name, and its next Enter can file the EPUB against A. Keep the filter pending until the lookup succeeds. Block confirmation while it is pending, then reset the selection when the new rows arrive.

First regression — src/app/read/epub.rs · rc36_cr214_028 — Do not accept an edition from a stale filter result. Exercise select edition A, then paste a filter for edition B.

Change — Disable acceptance until a successful refresh for the current filter replaces stale results.

### C · CR214-041 · Minor · Keep the current reader until import commits

src/app/read/epub.rs:462 — add_an_epub

Failure case — add_an_epub drops the open book before pick_epub. Esc leaves the writer at Library.

First regression — src/app/read/epub.rs · rc36_cr214_041 — Keep the current reader until import commits. Exercise add_an_epub drops the open book before pick_epub.

Change — Keep the current reader until import commits. Exercise both palette and menu cancellation and assert identical page, selection and bookmarks.

## Boundaries and checks

Keep ownership of staging until commit. Exercise paste, undo, Esc, screen restore and failed refresh followed by Enter with stale results.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Read an EPUB (40), Read a PDF (42) and Library entry points in Every key (24). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. Assigned help — assets/help/40-read-an-epub.md. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

# A06-pictures · section A

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — epub-reader.

Files — src/app/read/reader/pictures.rs, src/epub_image.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Separate timeout from permanent failure. Bound retries per viewport, retire stale jobs and release bitmap reservations exactly once. Use a child-ready handshake.

Existing guards — timed_out_and_cancelled_jobs_are_killed_and_next_job_still_works, a_retired_picture_reply_cannot_populate_the_new_frame, a_picture_of_unknown_size_is_probed_without_a_size_estimate

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### A · CR214-053 · Minor · Retry pictures after a transient timeout

src/epub_image.rs:117 — decode_with_worker

Failure case — If a valid picture times out before the decoder reports its dimensions, src/epub_image.rs:139-149,184-188,224-226 returns the same result as a permanent rejection. Pictures::complete records that result as failed_at. With no known source size, the request filter then skips the picture at every window size while that entry stays cached. Keep timeout and interruption distinct from a format rejection. Retry transient failures with a delay or bounded retry count. Keep deterministic rejections cached so scrolling past an unsupported picture does not repeatedly start a decoder.

First regression — src/epub_image.rs · rc36_cr214_053 — Retry pictures after a transient timeout. Exercise if a valid picture times out before the decoder reports its dimensions, src/epub_image.rs:139-149,184-188,224-226 returns the same result as a permanent rejection.

Change — Retry pictures after a transient timeout. Keep timeout and interruption distinct from a format rejection.

### A · CR214-054 · Minor · Prove the child reached a ready barrier before timeout, assert it was reaped and require the next task to succeed

src/epub_image.rs:419 — timed_out_and_cancelled_jobs_are_killed_and_next_job_still_works

Failure case — The test resolves sleep before environment clearing, but a worker exiting immediately still meets both elapsed-time and empty-image assertions.

First regression — src/epub_image.rs · rc36_cr214_054 — The test resolves sleep before environment clearing, but a worker exiting immediately still meets both elapsed-time and empty-image assertions. Verify the following outcome. Synchronize on a live child before cancellation or timeout. Require confirmed exit and success of the next job.

Change — Synchronize on a live child before cancellation or timeout. Require confirmed exit and success of the next job.

### A · CR214-047 · Minor · Remove the blank image rows when decoding fails

src/app/read/reader/pictures.rs:121 — frame / complete

Failure case — The decoder can report valid dimensions and then fail before returning pixels. The completion handler retains those dimensions and suppresses another attempt at the same bounds. The layout still reserves the full image height, so the writer sees blank rows before the text alternative. Reflow the figure to zero bitmap rows after a terminal failure at the current bounds. Keep the dimensions for a retry at different bounds.

First regression — src/app/read/reader/pictures.rs · rc36_cr214_047 — Remove the blank image rows when decoding fails. Exercise the decoder can report valid dimensions and then fail before returning pixels.

Change — Remove the blank image rows when decoding fails. Keep the dimensions for a retry at different bounds.

### A · CR214-031 · Minor · Try the next visible picture when the first one cannot fit

src/app/read/reader/pictures.rs:121 — frame

Failure case — In a tall pane, a partially visible 608×1900 bitmap can leave enough cache space for a 16×16 picture but not for another 608×1900 bitmap. If the larger missing picture comes first and its size is known, it becomes the only candidate. make_room cannot evict the visible bitmap, so every frame skips the small picture too. After collecting the visible placements, try the remaining candidates in order until one fits. Keep the existing allocation cap.

First regression — src/app/read/reader/pictures.rs · rc36_cr214_031 — Try the next visible picture when the first one cannot fit. Exercise in a tall pane, a partially visible 608×1900 bitmap can leave enough cache space for a 16×16 picture but not for another 608×1900 bitmap.

Change — Try the next visible picture when the first one cannot fit. Keep the existing allocation cap.

## Boundaries and checks

Separate timeout from permanent failure. Bound retries per viewport, retire stale jobs and release bitmap reservations exactly once. Use a child-ready handshake.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Read an EPUB (40), Read a PDF (42) and Library entry points in Every key (24). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

# A04-reader-tests · section A

**Codex Astra medium for supervised sensitive paths.** Sensitive. GitHub VMs — epub-reader wayland-lock.

Files — crates/grimoire-core/tests/epub_budget.rs, nixos/tests/epub-reader.nix, src/ui_tests/epub_capture.rs, tests/epub_pictures.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Use positive controls, readiness and process-start evidence. No real credentials. Test observation only, no locker or worker changes.

Existing guards — epub_capture_opens_its_source_and_every_unsure_case_asks_the_writer, guard_realistic_novel_full_book_search_fits_budget, print_picture_budget_table

Sensitive review boundaries

- CR214-027 — Keep the inflated chapter live during the search budget test. Use the resumable read in the guard and clear its checkpoint after matching each section.
- CR214-036 — Check the draft for locked input after unlock and save. Keep the locker PID and pair-focus checks for their separate guarantees.
- CR214-037 — Check whether the console launched a picture worker, not whether one is still running. Record worker launches from before console startup through the chapter checks, then assert that no worker launched.
- CR251-012 — Assert that Shift-O selects the saved words. Assert the selected text and its location in the bank paragraph. epub_has_selection() can check that a selection exists, but it cannot distinguish the two occurrences.
- CR214-057 — Report unavailable memory samples as unavailable. Keep the peak optional and print n/a when no sample was collected.

Test observations only. No runtime change.

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### A · CR214-027 · Trivial · Keep the inflated chapter live during the search budget test

crates/grimoire-core/tests/epub_budget.rs:430 — run_full_book_search

Failure case — The guard can miss memory used while the reader matches text. crates/grimoire-core/tests/epub_budget.rs:459-477 uses read_spine_item_checked, which drops its local read state before matching. The worker uses resume_spine_item and keeps the checkpoint until after matching. The checkpoint contains the inflated chapter bytes as well as the returned model being live. Use the resumable read in the guard and clear its checkpoint after matching each section. Keep the existing assertions for hits, time and peak bytes.

First regression — crates/grimoire-core/tests/epub_budget.rs · rc36_cr214_027 — Keep the inflated chapter live during the search budget test. Exercise the guard can miss memory used while the reader matches text.

Change — Keep the inflated chapter live during the search budget test. Use the resumable read in the guard and clear its checkpoint after matching each section.

### A · CR214-036 · Minor · Check the draft for locked input after unlock and save

nixos/tests/epub-reader.nix symbol lock at 308–321 — document or test block

Failure case — The only negative check runs while the locker is still active. Grimoire does not return to its input loop until the lock handoff ends. If a regression lets queued keys reach Write after unlock, the test can pass even after those keys are autosaved. After unlock, type a fresh marker and wait for it to reach disk. Then assert that the locked-input marker is absent. Keep the locker PID and pair-focus checks for their separate guarantees.

First regression — VM subtest nixos/tests/epub-reader.nix · rc36_cr214_036 — Check the draft for locked input after unlock and save.

Change — Check the draft for locked input after unlock and save. Keep the locker PID and pair-focus checks for their separate guarantees.

### A · CR214-037 · Minor · Check whether the console launched a picture worker, not whether one is still running

nixos/tests/epub-reader.nix symbol lock at 308–321 — document or test block

Failure case — The negative pgrep checks run after the test waits for console text. A regression could launch a worker, let it finish decoding, and still pass each check. The worker processes one request and exits. Record worker launches from before console startup through the chapter checks, then assert that no worker launched. Keep the full-command-line match for checks that only need to know whether a worker is still running.

First regression — VM subtest nixos/tests/epub-reader.nix · rc36_cr214_037 — Check whether the console launched a picture worker, not whether one is still running.

Change — Check whether the console launched a picture worker, not whether one is still running. Record worker launches from before console startup through the chapter checks, then assert that no worker launched.

### A · CR251-012 · Trivial · Assert that Shift-O selects the saved words

src/ui_tests/epub_capture.rs:37 — epub_capture_opens_its_source_and_every_unsure_case_asks_the_writer

Failure case — This test would pass if Shift-O displayed the chapter and reported “Opened the saved highlight.” without selecting anything. The text wait also matches both paragraphs. Assert the selected text and its location in the bank paragraph. epub_has_selection() can check that a selection exists, but it cannot distinguish the two occurrences. Apply the same range check after quote-and-context recovery.

First regression — src/ui_tests/epub_capture.rs · rc36_cr251_012 — Assert that Shift-O selects the saved words. Exercise this test would pass if Shift-O displayed the chapter and reported “Opened the saved highlight.” without selecting anything.

Change — Assert that Shift-O selects the saved words. Assert the selected text and its location in the bank paragraph. epub_has_selection() can check that a selection exists, but it cannot distinguish the two occurrences.

### A · CR214-057 · Minor · Report unavailable memory samples as unavailable

tests/epub_pictures.rs:644 — print_picture_budget_table

Failure case — If the decoder exits before the monitor gets a /proc sample, tests/epub_pictures.rs:43-52,73-82 returns zero. The budget table prints 0.00 MiB as if it measured the worker, which can make a run with no data look safely below budget. Keep the peak optional and print n/a when no sample was collected.

First regression — tests/epub_pictures.rs · rc36_cr214_057 — Report unavailable memory samples as unavailable. Exercise if the decoder exits before the monitor gets a /proc sample, tests/epub_pictures.rs:43-52,73-82 returns zero.

Change — Report unavailable memory samples as unavailable. Keep the peak optional and print n/a when no sample was collected.

## Boundaries and checks

Use positive controls, readiness and process-start evidence. No real credentials. Test observation only, no locker or worker changes.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — test or comment changes only. No writer-facing change expected. Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

