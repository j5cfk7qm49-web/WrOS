# WrOS, Neon round 162: Outline and its exports

These batches were written by Astra (a separate reviewer) after a full scan of WrOS. They say "Codex
Astra" in places: the owner has given them to Neon, and Astra reviews your fixes afterwards. Ignore
any line about who runs GitHub VMs, which scripts to run on Windows, or who pushes: the coordinator
does all of that.

**Start from the current `origin/neon/sweep-r162`**:
`git fetch origin neon/sweep-r162 && git checkout -B neon/sweep-r162 origin/neon/sweep-r162`.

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

**VM tests:** these batches name GitHub VM tests (desk-session). You can't run them; the coordinator runs them before merging. Keep your changes inside what each batch asks so those tests stay meaningful.

**Saved formats:** do not add, remove or rename fields in anything WrOS saves. If a fix needs that,
stop on that finding and say so in the report instead.

**This is a queue.** Read `queue.md` on neon/prompts first
(https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/queue.md). Work down the
batches in order and take as many findings as you can; package when done or near your limit. Some
findings may already be fixed: if so name the commit and test and change nothing.

**Building, and the shared disk:** every Neon session shares one sandbox disk of about 4 GB.
Use `CARGO_TARGET_DIR=/tmp/target-r162`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`,
`CARGO_PROFILE_TEST_DEBUG=0`, `-j2`, and check `df -h /` first (under 1.5 GB free: don't build).
- App code (`src/`) is in `grimoire-tui`: you can't link its tests, but **do compile them**:
  `cargo check -j2 -p grimoire-tui --tests` (needs about 2 GB free; skip and say so if less). Say what
  each new test should print on the old code; the coordinator runs it.
- Don't run workspace-wide clippy or link the `grimoire-tui` test binary. Delete `/tmp/target-r162`
  before you package. Never touch another session's `/tmp` folders.

Other Neon sessions work at the same time on Outline cards (`outline/cards.rs`, `placements.rs`), PDF and EPUB code, and Brain's crate. Stay in the files each batch lists.

Deliver `WrOS-Neon-result-r162.zip` (Python's `zipfile`) with `NEON_REPORT.md` (a table: finding id,
verdict, fix in a line, test, failure before the fix (as run, or as expected if you couldn't run it),
checks run) and `git format-patch origin/neon/sweep-r162..HEAD`. No credentials, and never ask for any.

# B17-outline · section B

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — desk-session.

Files — src/app/outline.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Coalesce duplicate prompt rows. Exercise pending versus confirmed views, date rollover, retry, and two placements of one item. Verify input reaches only the visible editor and the previous draft survives.

Existing guards — desk_view_labels_follow_the_logo, old_brain_folder_moves_to_commonplace_once

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### B · CR242-012 · Minor · Keep a newer Ctrl+Alt+Tab focus choice when an open is queued

src/app/outline.rs:1241 — pair_command

Failure case — With Write beside Read, choose Open Outline below from Write, then press Ctrl+Alt+Tab before screen discovery returns. The cycle command activates Read, but it does not cancel the queued open captured at src/app/outline.rs:962-964. When discovery confirms the same setup, replay activates Write again at src/app/outline.rs:1008-1010 and leaves focus there. Apply the existing queued-open cancellation rule when a layout command changes the active view, too. Keep queued closes and keep replaying opens when focus did not change.

First regression — src/app/outline.rs · rc36_cr242_012 — Keep a newer Ctrl+Alt+Tab focus choice when an open is queued. Exercise with Write beside Read, choose Open Outline below from Write, then press Ctrl+Alt+Tab before screen discovery returns.

Change — Keep a newer Ctrl+Alt+Tab focus choice when an open is queued. Apply the existing queued-open cancellation rule when a layout command changes the active view, too.

### B · RB253-011 · ? · Keep the export prompt visible when switching Solo views

src/app/outline.rs:1146 — switch_desk_view

Failure case — In Solo mode, a writer can open the export destination box and press Super+4. Study appears, but the hidden export box still receives Enter before Study can reveal a card.

First regression — src/app/outline.rs · rc36_rb253_011 — Keep the export prompt visible when switching Solo views. Exercise in Solo mode, a writer can open the export destination box and press Super+4.

Change — Apply the modal guard before Solo switching as well as paired activation.

### B · RB253-006 · ? · Keep export prompts visible during Solo view switches

src/app/outline.rs:1146 — switch_desk_view

Failure case — In Solo mode, open Export Markdown…, then press Super+4. Study becomes visible, but typing and Enter still go to the hidden export prompt because export handling precedes Study handling.

First regression — src/app/outline.rs · rc36_rb253_006 — Keep export prompts visible during Solo view switches. Exercise in Solo mode, open Export Markdown…, then press Super+4.

Change — Guard Solo navigation while a destination or replacement decision is open.

### B · CR249-027 · Minor · Route clipboard input to the PDF source form

src/app/outline.rs:477 — paste

Failure case — After Shift-E, Ctrl-V inserts nothing. Lines 1248–1250 handle it before this dispatch. paste_desk then reaches CommonplaceDesk::paste, which accepts only prompt or draft. Bracketed paste follows the same path. Route paste to pdf_edit through CaptureForm::paste. Include the form in active-editor detection so the Paste action also works.

First regression — src/app/outline.rs · rc36_cr249_027 — Route clipboard input to the PDF source form. Exercise after Shift-E, Ctrl-V inserts nothing.

Change — Route clipboard input to the PDF source form. Route paste to pdf_edit through CaptureForm::paste.

### B · CR249-028 · Minor · Resolve the existing review before opening a source

src/app/outline.rs:1894 — open_selected_pdf_source

Failure case — If a writer leaves PDF metadata review, switches to Outline in solo mode, and presses Shift-O, Read shows the old review instead of the source page. open_at_source sets pdf.book but leaves pdf.review intact. That review takes precedence in rendering, input, and polling. Handle the existing review before this call. Preserve its edits or request confirmation rather than silently discarding them.

First regression — src/app/outline.rs · rc36_cr249_028 — Resolve the existing review before opening a source. Exercise if a writer leaves PDF metadata review, switches to Outline in solo mode, and presses Shift-O, Read shows the old review instead of the source page.

Change — Resolve the existing review before opening a source. Handle the existing review before this call.

### B · RB249-003 · Minor · Preserve unsaved PDF source edits across date changes

src/app/outline.rs:447 — open_today

Failure case — If a writer opens Shift-E before midnight, types changes, switches to Write, and returns to Outline after midnight, this guard permits replacing the outline. The replacement sets pdf_edit to None, so the changes disappear without saving or cancellation. An ordinary draft survives the same sequence.

First regression — src/app/outline.rs · rc36_rb249_003 — Preserve unsaved PDF source edits across date changes. Exercise if a writer opens Shift-E before midnight, types changes, switches to Write, and returns to Outline after midnight, this guard permits replacing the outline.

Change — Treat pdf_edit as a live draft in open_today and slot preparation.

### B · RB251-002 · ? · Keep unfinished EPUB edits across the date change

src/app/outline.rs:447 — open_today

Failure case — If a writer leaves an EPUB Shift-E form open, switches away, and returns after midnight, this condition permits Outline replacement. The replacement initializes epub_edit to None, so the unfinished text disappears without save or cancellation.

First regression — src/app/outline.rs · rc36_rb251_002 — Keep unfinished EPUB edits across the date change. Exercise if a writer leaves an EPUB Shift-E form open, switches away, and returns after midnight, this condition permits Outline replacement.

Change — Include epub_edit in date and slot replacement guards.

### B · RB251-001 · ? · Route Undo and Redo to the EPUB edit form

src/app/outline.rs:509 — edit_history

Failure case — In Outline's Shift-E form, Ctrl-Z and Ctrl-Y do nothing. on_desk_key handles these keys before the new form dispatch, but this editor lookup only checks prompt and draft.

First regression — src/app/outline.rs · rc36_rb251_001 — Route Undo and Redo to the EPUB edit form. Exercise in Outline's Shift-E form, Ctrl-Z and Ctrl-Y do nothing.

Change — Route both history actions to the active EPUB field before underlying editors.

### B · CR250-078 · Minor · Keep the edited placement selected after saving

src/app/outline.rs:563 — save

Failure case — If the same note appears twice under one parent, editing the second row and saving jumps to the first row. Reload preserves the index, but this lookup then picks the first matching item ID. Pressing Delete next removes the first placement rather than the one the writer just edited. Use the draft's saved placement ID for reselection when present. Keep item-ID lookup for search results and new notes.

First regression — src/app/outline.rs · rc36_cr250_078 — Keep the edited placement selected after saving. Exercise if the same note appears twice under one parent, editing the second row and saving jumps to the first row.

Change — Keep the edited placement selected after saving. Use the draft's saved placement ID for reselection when present.

### B · RB251-003 · ? · Recognize the EPUB form as an active desk editor

src/app/outline.rs:1058 — has_active_desk_editor

Failure case — While Edit Brain note is open, menu or palette Paste, Undo and Redo report “Open a note or text field first.” This predicate ignores epub_edit, so unavailable_action rejects those actions before dispatch. Direct Ctrl-V still works.

First regression — src/app/outline.rs · rc36_rb251_003 — Recognize the EPUB form as an active desk editor. Exercise while Edit Brain note is open, menu or palette Paste, Undo and Redo report “Open a note or text field first.” This predicate ignores epub_edit, so unavailable_action rejects those actions before dispatch.

Change — Include EPUB edit state in has_active_desk_editor.

### B · CR242-011 · Minor · Prepare Study before switching to it after a failed restore

src/app/outline.rs:1146 — switch_desk_view

Failure case — If a project has Study saved as its only view and Commonplace cannot open, src/display/desk.rs:1339-1344 leaves the writer in Write. State::failed() retains the persisted Study layout. Pressing Super+4 then matches the saved leaf and activates Study without retrying preparation. The writer reaches Study without a working store, even though a direct switch to an unsaved Study view would report the error and stay in Write. Track whether the saved views were prepared, or retry preparation before activating a view from a failed restore. Keep the fast path for an already prepared desk.

First regression — src/app/outline.rs · rc36_cr242_011 — Prepare Study before switching to it after a failed restore. Exercise if a project has Study saved as its only view and Commonplace cannot open, src/display/desk.rs:1339-1344 leaves the writer in Write.

Change — Prepare Study before switching to it after a failed restore. Track whether the saved views were prepared, or retry preparation before activating a view from a failed restore.

### B · CR214-038 · Minor · Prepare project notes again when the Outline slot changes

src/app/outline.rs:1208 — prepare_paired_view

Failure case — Pair with Outline, close the pair, then open solo Outline the next day. open_today replaces the main slot with the new Today list, but closing the pair did not clear outline_ready. When the writer pairs with Outline again, src/app/outline.rs:917-927 skips preparation and shows Today instead of the project notes. Invalidate readiness when the slot is replaced, or tie readiness to the slot contents. Preserve an unsaved note draft.

First regression — src/app/outline.rs · rc36_cr214_038 — Prepare project notes again when the Outline slot changes. Exercise pair with Outline, close the pair, then open solo Outline the next day.

Change — Prepare project notes again when the Outline slot changes. Invalidate readiness when the slot is replaced, or tie readiness to the slot contents.

### B · CR214-010 · Minor · Keep Outline beside Write usable after closing a pair

src/app/outline.rs:1208 — prepare_paired_view

Failure case — If Outline beside Write is open when you pair Write with Outline, prepare_paired_view moves the project notes out of the side slot but leaves side_visible set. When you close the pair from Write, the editor still gives space to the side pane, but the pane draws nothing. The notes are still in the main Outline slot. Keep the side pane state separate, or hide it during the transfer and restore it explicitly when the pair closes.

First regression — src/app/outline.rs · rc36_cr214_010 — Keep Outline beside Write usable after closing a pair. Exercise if Outline beside Write is open when you pair Write with Outline, prepare_paired_view moves the project notes out of the side slot but leaves side_visible set.

Change — Keep Outline beside Write usable after closing a pair. Keep the side pane state separate, or hide it during the transfer and restore it explicitly when the pair closes.

### B · CR214-039 · Minor · Keep the open Outline prompt when pairing views

src/app/outline.rs:1299 — apply_pair_command

Failure case — If a writer has typed into an Outline search or naming prompt, clicking Pair with Study can discard the text. The menu dispatch does not check pair_modal(). The preparation call at src/app/outline.rs:960-961 protects a note draft, but not a prompt, before replacing the active Outline at Lines 917–927. Block the command while a view-local prompt is open. Pairing from the Outline list should still work.

First regression — src/app/outline.rs · rc36_cr214_039 — Keep the open Outline prompt when pairing views. Exercise if a writer has typed into an Outline search or naming prompt, clicking Pair with Study can discard the text.

Change — Keep the open Outline prompt when pairing views. Block the command while a view-local prompt is open.

### B · CR214-040 · Minor · Cancel a queued quote when closing the Read companion

src/app/outline.rs:1299 — apply_pair_command

Failure case — If a writer presses q during a selection reload, switches to Write, and closes the pair before the quote opens, the quote preview can appear the next time they open Read. The close path at src/app/outline.rs:972-977 changes the pair state, but the display retires only reader pictures. tick_read then consumes the old quote request on return. Cancel the deferred request when Read leaves the visible layout, not when it merely loses focus in a visible pair.

First regression — src/app/outline.rs · rc36_cr214_040 — Cancel a queued quote when closing the Read companion. Exercise if a writer presses q during a selection reload, switches to Write, and closes the pair before the quote opens, the quote preview can appear the next time they open Read.

Change — Cancel a queued quote when closing the Read companion. Cancel the deferred request when Read leaves the visible layout, not when it merely loses focus in a visible pair.

## Boundaries and checks

Coalesce duplicate prompt rows. Exercise pending versus confirmed views, date rollover, retry, and two placements of one item. Verify input reaches only the visible editor and the previous draft survives.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Outline notes (43) and Outline connections (44). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

# B19-export-ui · section B

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — desk-session.

Files — assets/help/43-outline-notes.md, src/app/outline/commands.rs, src/app/outline/export_markdown.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Exercise modal precedence, refused switches, background completion, paste, Esc and F1. A recoverable source must not be described as missing.

Existing guards — r135_c_no_confirm_export_through_ui_asks_again_when_newcomer_arrives, r129_f1_ui_stops_claiming_esc_cancels_once_commit_starts

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### B · CR249-029 · Minor · Do not report a recoverable PDF as unresolved

src/app/outline/commands.rs:229 — describe

Failure case — If files/<hash> is missing but the readable filed copy remains, this check reports “Stored PDF file missing” and removes the source-action hints. However, Shift-O restores the backup from that copy and opens the PDF. Make the status check at src/app/outline/commands.rs:255-258 account for the readable copy. Keep the unresolved status when neither copy is available.

First regression — src/app/outline/commands.rs · rc36_cr249_029 — Do not report a recoverable PDF as unresolved. Exercise if files/<hash> is missing but the readable filed copy remains, this check reports “Stored PDF file missing” and removes the source-action hints.

Change — Do not report a recoverable PDF as unresolved. Make the status check at src/app/outline/commands.rs:255-258 account for the readable copy.

### B · CR253-006 · Minor · Do not open an invisible export prompt after a refused view switch

src/app/outline/export_markdown.rs:136 — open_brain_markdown_export

Failure case — In paired Study, open the filter input, then choose Export Markdown from Ctrl-K. switch_desk_view returns because the Study input is modal, but this function still creates the export prompt. Study remains visible while typing goes to the hidden destination box. Create the prompt only after Outline becomes active. If switching is blocked, keep the current input and explain that it must be closed first.

First regression — src/app/outline/export_markdown.rs · rc36_cr253_006 — Do not open an invisible export prompt after a refused view switch. Exercise in paired Study, open the filter input, then choose Export Markdown from Ctrl-K.

Change — Do not open an invisible export prompt after a refused view switch. Create the prompt only after Outline becomes active.

### B · CR253-020 · Minor · Keep cancellation reachable after switching to Write

src/app/outline/export_markdown.rs:227 — on_brain_markdown_export_key

Failure case — If a writer starts an export, switches to Write, and presses Esc, WrOS opens the menu instead of cancelling. With the Outline side inactive, desk_accepts_input() is false, so the key never reaches this handler. Route running-export cancellation before desk-specific dispatch, or provide an explicit cancel command outside Outline. Returning to Outline works, but the current message does not explain that restriction.

First regression — src/app/outline/export_markdown.rs · rc36_cr253_020 — Keep cancellation reachable after switching to Write. Exercise if a writer starts an export, switches to Write, and presses Esc, WrOS opens the menu instead of cancelling.

Change — Keep cancellation reachable after switching to Write. Route running-export cancellation before desk-specific dispatch, or provide an explicit cancel command outside Outline.

### B · CR253-019 · Minor · Consume paste while replacement confirmation is open

src/app/outline/export_markdown.rs:70 — MarkdownExportState::paste

Failure case — If a writer opens export over a note draft and reaches Replace existing folder?, Ctrl-V changes the hidden note. This branch returns false, so paste_desk falls through to CommonplaceDesk::paste. Bracketed paste follows the same path. Return true without editing for ConfirmReplace. Keep returning false for Running, so writers can paste into their active work during an export.

First regression — src/app/outline/export_markdown.rs · rc36_cr253_019 — If a writer opens export over a note draft and reaches Replace existing folder?, Ctrl-V changes the hidden note. This branch returns false, so paste_desk falls through to CommonplaceDesk::paste. Verify the following outcome. Consume paste in ConfirmReplace without changing any editor. Test Ctrl-V and bracketed paste above a nonempty note, plus normal editing in Prompt.

Change — Consume paste in ConfirmReplace without changing any editor. Test Ctrl-V and bracketed paste above a nonempty note, plus normal editing in Prompt.

## Boundaries and checks

Exercise modal precedence, refused switches, background completion, paste, Esc and F1. A recoverable source must not be described as missing.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Outline notes (43) and Outline connections (44). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. Assigned help — assets/help/43-outline-notes.md. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

