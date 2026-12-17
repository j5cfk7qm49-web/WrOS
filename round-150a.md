# WrOS, Neon round 150a: PDF tests, study screen and PDF page

This is the second wave of the rc36 minor-bug sweep. The batch below was written by Astra (a separate
reviewer) after a full scan of WrOS. It says "Codex Astra" in places: the owner has since given
these to Neon, and Astra reviews your fixes afterwards. Ignore any line about who runs GitHub VMs or
pushes: the coordinator does that.

**Start from the current `origin/neon/sweep-r150`**:
`git fetch origin neon/sweep-r150 && git checkout -B neon/sweep-r150 origin/neon/sweep-r150`.
Stay inside the batches' file lists (plus the help topic a fix needs).

The findings are information: check each against the code.
- Fix the real ones, one commit each, with the regression test the batch names (it must fail without
  the fix). Subject: `Fix <finding id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working. No new dependencies, no change to anything saved on disk.
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes, menu paths with `›`).
- **Do not touch `apps/mobile`.**

**Building:** the sandbox disk is shared with other Neon sessions. `grimoire-core` is small, so do run its tests: `cargo test -j2 -p grimoire-core` with `CARGO_TARGET_DIR=/tmp/target-r150a`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`. Show each new test failing before its fix. Then type-check the rest with `cargo clippy -j2 --workspace --all-targets -- -D warnings` (no test binary link), `cargo fmt --all --check` and `python3 -I tools/check-wros.py`. Delete your target dir before you package.

Deliver `WrOS-Neon-result-r150a.zip` with `NEON_REPORT.md` (a table: finding id, verdict, fix in a
line, test, failure before the fix (as run, or as expected if you couldn't link), checks run) and
`git format-patch origin/neon/sweep-r150..HEAD`. No credentials, and never ask for any.


**Many of these may already be fixed.** This branch already holds your round 145 (CodeRabbit's PR 258 follow-ups) and the earlier PDF and study rounds. Check each finding against the current code first. If it's already fixed, say which commit and test cover it, and change nothing.

**Building here:** these batches are in the app, not `grimoire-core`. Don't link the `grimoire-tui` test binary; type-check with clippy only, and say what each new test should print when it fails on the old code. The coordinator runs the tests.

## Batch C07-pdf-tests · section C

**Codex Astra low for local logic and repository fixtures.** Ordinary. GitHub VMs — none.

Files — src/ui_tests/pdf.rs, src/ui_tests/pdf_review.rs, tests/pdf_reader.rs, tests/test_isolation.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Force stale reply delivery with a barrier. Check state before closing. Execute real compiled PDF backend on local fixture and fail closed on incomplete source enumeration.

Existing guards — review_cancel_and_lookup_preview_opt_in_make_zero_requests_and_save_nothing, slow_open_library_resolution_cannot_overwrite_later_crossref_choice, pdf_original_page_renders_rotated_tile_selects_and_switches_views

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### C · CR249-046 · Trivial · Exercise selection restoration, not just adjacent-page eviction

src/ui_tests/pdf.rs:277 — pdf_search_selection_copy_and_eviction_in_the_terminal

Failure case — pdf_evict_non_current_pages retains the page that owns the selection. These assertions can pass if rehydration is broken. Add a case that actually rehydrates the selection. Use a fitted range on a page whose display order differs from source order, and assert that the selected text and source geometry do not expand.

First regression — src/ui_tests/pdf.rs · rc36_cr249_046 — Exercise selection restoration, not just adjacent-page eviction. Exercise pdf_evict_non_current_pages retains the page that owns the selection.

Change — Exercise selection restoration, not just adjacent-page eviction. Add a case that actually rehydrates the selection.

### C · CR249-047 · Trivial · Check tile retirement before leaving the PDF

src/ui_tests/pdf.rs:493 — pdf_original_page_renders_rotated_tile_selects_and_switches_views

Failure case — The test checks for a tile before retirement, then presses Esc and discards the frame. It passes even if the PDF branch of retire_paired_reader_pictures does nothing. Draw once in Original page immediately after retirement, before polling worker results, and assert that the old tile is absent. Keep the precondition that a tile was present.

First regression — src/ui_tests/pdf.rs · rc36_cr249_047 — Check tile retirement before leaving the PDF. Exercise the test checks for a tile before retirement, then presses Esc and discards the frame.

Change — Check tile retirement before leaving the PDF. Draw once in Original page immediately after retirement, before polling worker results, and assert that the old tile is absent.

### C · CR249-063 · Minor · Assert that Esc closes the preview and then the review

src/ui_tests/pdf_review.rs:202 — review_cancel_and_lookup_preview_opt_in_make_zero_requests_and_save_nothing

Failure case — This test passes if both Esc presses leave the preview open. It only checks the request count before dropping the desk, and the synthetic attachment cannot be saved. Assert that the first Esc returns to the review form and the second returns to Library before dropping the desk.

First regression — src/ui_tests/pdf_review.rs · rc36_cr249_063 — Assert that Esc closes the preview and then the review. Exercise this test passes if both Esc presses leave the preview open.

Change — Assert that Esc closes the preview and then the review. Assert that the first Esc returns to the review form and the second returns to Library before dropping the desk.

### C · CR249-078 · Minor · Make the race test exercise the stale reply before saving

src/ui_tests/pdf_review.rs:360 — slow_open_library_resolution_cannot_overwrite_later_crossref_choice

Failure case — The 300 ms sleep does not establish that the Open Library resolver has finished. If the worker is delayed, the test can save the Crossref result and pass even if the UI stops cancelling the earlier receiver. The unit test would also pass that regression because it calls apply_ready directly. Gate the stale reply until after the Crossref choice, then wait for a deterministic completion or cancellation signal before saving.

First regression — src/ui_tests/pdf_review.rs · rc36_cr249_078 — Make the race test exercise the stale reply before saving. Exercise the 300 ms sleep does not establish that the Open Library resolver has finished.

Change — Gate the older reply until after Crossref selection and wait for deterministic resolution before saving.

### C · CR249-019 · Minor · Run the real metadata test when PDFium is compiled in

tests/pdf_reader.rs:699 — real_helper_reads_info_xmp_contradictions_and_image_only_flag

Failure case — If a developer builds with WROS_PDFIUM_LIB and runs the test binary without that variable, the helper still has the library path. The real page fixture test runs, but this metadata test returns before checking Info fields, XMP, or the image-only flag. Use the same compile-time availability check for both tests, matching the helper's configuration.

First regression — tests/pdf_reader.rs · rc36_cr249_019 — Run the real metadata test when PDFium is compiled in. Exercise if a developer builds with WROS_PDFIUM_LIB and runs the test binary without that variable, the helper still has the library path.

Change — Run the real metadata test when PDFium is compiled in. Use the same compile-time availability check for both tests, matching the helper's configuration.

### C · CR214-058 · Minor · Fail the guard when source enumeration fails

tests/test_isolation.rs:75 — collect_rs_files

Failure case — If a new source subdirectory cannot be read, this guard can pass without checking its set_data_dir references. Lines 91–92 silently skip the directory. Line 94 also discards individual entry errors. If the existing registered sites remain readable, their counts and fingerprints still match, so the final assertion succeeds. Propagate both types of enumeration error and fail the test with the affected path. A fully readable checkout should retain its current result.

First regression — tests/test_isolation.rs · rc36_cr214_058 — Fail the guard when source enumeration fails. Exercise if a new source subdirectory cannot be read, this guard can pass without checking its set_data_dir references.

Change — Fail the guard when source enumeration fails. Propagate both types of enumeration error and fail the test with the affected path.

## Boundaries and checks

Force stale reply delivery with a barrier. Check state before closing. Execute real compiled PDF backend on local fixture and fail closed on incomplete source enumeration.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — test or comment changes only. No writer-facing change expected. Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

## Batch C04-study-ui · section C

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — none.

Files — assets/help/44-outline-connections.md, src/app/study.rs, src/study_ui_tests.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Exercise same ID with changed content, unchanged explicit card sets, blank versions, new remote edits, held keys and filtered deferrals. Reopen to verify exact due IDs.

Existing guards — make_card_from_capture_links_without_mutating_and_shows_due_in_study, conflict_picker_reloads_and_refuses_save_when_newer_version_arrives, conflict_picker_offers_unmatched_saved_card_set_including_empty_set

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### C · CR253-022 · Minor · Preserve the preloaded card set when the writer saves without edits

src/app/study.rs:77 — from_conflict

Failure case — In the empty-capture fixture at src/study_ui_tests.rs:431-448, pressing 1, then Enter keeps the empty set. Pressing E, then Enter instead saves the same quote as a new card. Both paths start with the same text and preferred cards, but only the numeric path sets picked_text. The other path reparses Estuary :: tidal {{mouth}}. Initialize the unchanged-text marker from the preloaded option when it has a saved set. Continue deriving cards when the writer actually changes the text.

First regression — src/app/study.rs · rc36_cr253_022 — Preserve the preloaded card set when the writer saves without edits. Exercise in the empty-capture fixture at src/study_ui_tests.rs:431-448, pressing 1, then Enter keeps the empty set.

Change — Preserve the preloaded card set when the writer saves without edits. Initialize the unchanged-text marker from the preloaded option when it has a saved set.

### C · CR253-029 · Minor · Hide a changed answer until the writer reveals it again

src/app/study.rs:250 — refresh

Failure case — If a writer reveals a card's child-supplied answer, edits the child in Outline, and returns to Study, the card keeps its CardKey. The refreshed answer replaces the old one, but Study keeps revealed true and accepts a grade without a new reveal. Compare the displayed prompt and answer as well as the key. Keep the answer visible on a refresh that changes none of them.

First regression — src/app/study.rs · rc36_cr253_029 — Hide a changed answer until the writer reveals it again. Exercise if a writer reveals a card's child-supplied answer, edits the child in Outline, and returns to Study, the card keeps its CardKey.

Change — Hide a changed answer until the writer reveals it again. Compare the displayed prompt and answer as well as the key.

### C · CR253-038 · Minor · Refresh conflict details without replacing the draft

src/app/study.rs:250 — refresh

Failure case — If a peer grades a card before seeing its conflict, importing that grade adds an attached review without changing the competing versions. Refresh keeps the old attached_reviews, so Study reports a different count than it would if the writer opened the same conflict now. The same guard can leave multi_token stale when an imported empty text part changes the token count but not the body. Update these display fields from first even when the versions match. Keep the writer's draft and selected option in that case.

First regression — src/app/study.rs · rc36_cr253_038 — Refresh conflict details without replacing the draft. Exercise if a peer grades a card before seeing its conflict, importing that grade adds an attached review without changing the competing versions.

Change — Refresh version metadata independently of local editor contents and selection.

### C · CR253-023 · Minor · Keep line breaks in pasted conflict text

src/app/study.rs:295 — paste

Failure case — Pasting Question :: first line followed by a newline and second line into a conflict draft joins the lines. Saving then persists the joined text. Keep the filter prompt single-line, but preserve line breaks in the conflict editor while removing other control characters.

First regression — src/app/study.rs · rc36_cr253_023 — Keep line breaks in pasted conflict text. Exercise pasting Question :: first line followed by a newline and second line into a conflict draft joins the lines.

Change — Normalize CRLF and tabs through Editor for conflict prose only.

### C · CR252-007 · Minor · Allow an empty existing version to resolve a conflict

src/app/study.rs:378 — save_conflict_resolution

Failure case — If one device clears a card and another device edits it, Study lists the empty version as a choice. Selecting that version and pressing Enter returns “Card text cannot be blank” and leaves the conflict unresolved. Empty EditText is valid, and the conflict resolver can save it with an empty card set. Remove this creation-style restriction from conflict resolution. Keep blank-card validation in the new-card workflow.

First regression — src/app/study.rs · rc36_cr252_007 — Allow an empty existing version to resolve a conflict. Exercise if one device clears a card and another device edits it, Study lists the empty version as a choice.

Change — Allow an empty existing version to resolve a conflict. Remove this creation-style restriction from conflict resolution.

### C · CR253-030 · Minor · Let writers keep a saved blank capture version

src/app/study.rs:378 — save_conflict_resolution

Failure case — A valid NoteCards version can contain blank text and an empty card set. If that version competes with a cloze set, Study can load the blank version, but both Enter and Ctrl-S stop at “Card text cannot be blank” before reaching the exact-pick path. Allow an unchanged pick of a saved blank version. Keep rejecting a newly blank free edit.

First regression — src/app/study.rs · rc36_cr253_030 — Let writers keep a saved blank capture version. Exercise a valid NoteCards version can contain blank text and an empty card set.

Change — Let writers keep a saved blank capture version. Allow an unchanged pick of a saved blank version.

### C · CR253-039 · Minor · Keep unsaved resolution text when newer versions arrive

src/app/study.rs:378 — save_conflict_resolution

Failure case — If a writer types a resolution and a peer adds another version before Enter, the store correctly refuses to save. This branch then clears self.conflict before it reloads, so the writer loses the typed text. The refresh path also drops the draft when it detects changed versions. Keep the draft available while showing the new versions. Require the writer to review those versions before applying the draft, and keep the stale-save check in the store.

First regression — src/app/study.rs · rc36_cr253_039 — Keep unsaved resolution text when newer versions arrive. Exercise if a writer types a resolution and a peer adds another version before Enter, the store correctly refuses to save.

Change — Keep unsaved resolution text when newer versions arrive. Keep the draft available while showing the new versions.

### C · CR253-040 · Minor · Holding S flips a set-aside conflict back and forth

src/app/study.rs:421 — key

Failure case — Study treats each S key event as a new press. A held key sends repeat events after its initial delay. With a conflict active, one repeat sets it aside. The next repeat restores it, and the cycle continues until release. The state at release depends on timing, and the help says each S press toggles the conflict once. Grading already ignores repeat events by requiring KeyEventKind::Press. The two S arms should use the same guard.

First regression — src/app/study.rs · rc36_cr253_040 — Holding S flips a set-aside conflict back and forth. Exercise study treats each S key event as a new press.

Change — Require KeyEventKind::Press in both set-aside and restore arms.

### C · CR253-041 · Minor · Do not restore conflicts outside the current filter without notice

src/app/study.rs:421 — key

Failure case — Set aside a conflict, then apply a filter that excludes it. Study hides the set-aside count and restore prompt, but pressing S still clears the session-wide map. When the writer returns to All cards, the conflict blocks the queue again. Use the same in-filter set for both the prompt and the restore action. Leave other conflicts set aside.

First regression — src/app/study.rs · rc36_cr253_041 — Do not restore conflicts outside the current filter without notice. Exercise set aside a conflict, then apply a filter that excludes it.

Change — Intersect restored conflicts with the current filter and report any still deferred.

### C · CR252-006 · Minor · Card conflicts on an empty note can save a different card set

src/app/study.rs:77 — from_conflict

Failure case — When two devices add card text to a note that has no text, the conflict view shows card sets but no text versions. The editor then lists every card as prompt :: answer. That format drops the reverse or cloze kind. Saving reparses the edited text, so a reverse card can be saved as a forward card. A cloze card can be saved as a forward card whose prompt still contains {{...}}. Saving a selected version should keep that version's cards and kinds. Keep the card kind in the conflict options, or save the selected card set directly instead of rebuilding it from text.

First regression — src/app/study.rs · rc36_cr252_006 — Card conflicts on an empty note can save a different card set. Exercise when two devices add card text to a note that has no text, the conflict view shows card sets but no text versions.

Change — Card conflicts on an empty note can save a different card set. Keep the card kind in the conflict options, or save the selected card set directly instead of rebuilding it from text.

### C · CR253-025 · Trivial · Assert that only the new card is due

src/study_ui_tests.rs:452 — make_card_from_capture_links_without_mutating_and_shows_due_in_study

Failure case — This assertion also passes if Make card creates an accidental card from the source quote, or if only the source card is due. Assert that the session has exactly one due card and that its key.node is card_node. Keep the existing body, placement, and backlink checks.

First regression — src/study_ui_tests.rs · rc36_cr253_025 — Assert that only the new card is due. Exercise this assertion also passes if Make card creates an accidental card from the source quote, or if only the source card is due.

Change — Assert that only the new card is due. Assert that the session has exactly one due card and that its key.node is card_node.

### A · RB252-002 · ? · Distinguish the Connections shortcut from Shift-C

assets/help/44-outline-connections.md — document or test block

Failure case — A writer who enters uppercase C opens Make card, not Connections. The new dispatch handles uppercase C at src/app/outline.rs:1599-1603; Connections uses lowercase c at src/app/outline.rs:701-707. Change this instruction and assets/help/27-the-menu.md:41 to say c.

First regression — Manual check rc36_rb252_002 in assets/help/44-outline-connections.md against the live action — Distinguish the Connections shortcut from Shift-C.

Change — Distinguish the Connections shortcut from Shift-C. Change this instruction and assets/help/27-the-menu.md:41 to say c.

## Boundaries and checks

Exercise same ID with changed content, unchanged explicit card sets, blank versions, new remote edits, held keys and filtered deferrals. Reopen to verify exact due IDs.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Outline notes (43) and Study in Every key (24). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. Assigned help — assets/help/44-outline-connections.md. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

## Batch A15-pdf-page · section A

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — desk-session.

Files — src/app/read/pdf/page.rs, src/app/read/pdf/text.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Test fractional fit at every rotation, clipped edge tiles, empty lines, end caret and adjacent wraps. Use per-test bitmap accounting.

Existing guards — high_zoom_allocation_eviction_and_budget_hold_across_pans, four_x_zoom_panned_edge_tiles_draw_every_visible_pixel_within_budget, rotated_and_cropped_coordinates_round_trip_and_hit_test_same_span_as_fitted_text

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### A · CR249-009 · Minor · Keep the whole page visible at Fit

src/app/read/pdf/page.rs:132 — compute

Failure case — In a 640×384 pixel pane, a 50,000-point square page needs a scale of 0.00768 to fit. The 0.01 minimum renders it at 500×500 pixels, so Fit still requires vertical panning. The protocol allows this page size. Remove the minimum scale and keep the lower bound on the final pixel dimensions. Apply any maximum scale to both axes before rounding so it does not distort the page.

First regression — src/app/read/pdf/page.rs · rc36_cr249_009 — Keep the whole page visible at Fit. Exercise in a 640×384 pixel pane, a 50,000-point square page needs a scale of 0.00768 to fit.

Change — Keep the whole page visible at Fit. Remove the minimum scale and keep the lower bound on the final pixel dimensions.

### A · CR249-076 · Minor · Keep rendered pixels visible during a small pan

src/app/read/pdf/page.rs:668 — frame

Failure case — One wheel step can blank the entire Original view until new tiles arrive. At 4× in a 640×384 pane, moving from vertical offset 432 to 480 changes all four clipped tile keys. The previous grid reuses all four keys for those same offsets. This was checked in a tile-key model, not in the renderer. frame places only exact key matches and schedules one missing tile at a time. Reuse the intersecting parts of cached tiles while requesting newly exposed pixels. Keep the clipped allocation plan so the 8 MiB limit still holds.

First regression — src/app/read/pdf/page.rs · rc36_cr249_076 — Keep rendered pixels visible during a small pan. Exercise one wheel step can blank the entire Original view until new tiles arrive.

Change — Keep rendered pixels visible during a small pan. Reuse the intersecting parts of cached tiles while requesting newly exposed pixels.

### A · CR249-010 · Minor · Isolate the bitmap budget assertions from other tests

src/app/read/pdf/page.rs:1017 — high_zoom_allocation_eviction_and_budget_hold_across_pans

Failure case — The PDF tests use a mutex local to this module, but the EPUB pictures test allocates from the same process-wide budget without taking that mutex. If the tests overlap, the PDF assertions at src/app/read/pdf/page.rs:1012 and src/app/read/pdf/page.rs:1018 can fail even when the PDF reader releases every byte it owns. Use an isolated budget for these tests or share a guard across all tests that allocate from the production budget.

First regression — src/app/read/pdf/page.rs · rc36_cr249_010 — Isolate the bitmap budget assertions from other tests. Exercise the PDF tests use a mutex local to this module, but the EPUB pictures test allocates from the same process-wide budget without taking that mutex.

Change — Isolate the bitmap budget assertions from other tests. Use an isolated budget for these tests or share a guard across all tests that allocate from the production budget.

### A · CR249-037 · Minor · Keep navigation on the row that shows the caret

src/app/read/pdf/text.rs:135 — row_for_unit

Failure case — At a soft wrap, the caret can appear at the start of the second row, but Home takes it to the start of the first. row_for_unit includes the first row’s exclusive end, while the renderer draws that index in the next row. The caller also uses the wrong row to keep the caret onscreen. Use the same boundary rule for navigation and rendering. Preserve a valid end position on the final row.

First regression — src/app/read/pdf/text.rs · rc36_cr249_037 — Keep navigation on the row that shows the caret. Exercise at a soft wrap, the caret can appear at the start of the second row, but Home takes it to the start of the first.

Change — Keep navigation on the row that shows the caret. Use the same boundary rule for navigation and rendering.

### A · CR249-038 · Minor · Show the caret after the last character

src/app/read/pdf/text.rs:549 — render_page_lines

Failure case — On a short final row, pressing End sets the caret to line.end. The render loop excludes that index, and this branch draws a caret cell only on an empty row. The caret disappears until the writer moves it again. Draw the end-of-row caret on the row that owns the position, including when that row contains text.

First regression — src/app/read/pdf/text.rs · rc36_cr249_038 — Show the caret after the last character. Exercise on a short final row, pressing End sets the caret to line.end.

Change — Show the caret after the last character. Draw the end-of-row caret on the row that owns the position, including when that row contains text.

## Boundaries and checks

Test fractional fit at every rotation, clipped edge tiles, empty lines, end caret and adjacent wraps. Use per-test bitmap accounting.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Read an EPUB (40), Read a PDF (42) and Library entry points in Every key (24). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

