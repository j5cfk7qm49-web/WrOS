# WrOS, Neon round 159: Outline cards and page copies

These batches were written by Astra (a separate reviewer) after a full scan of WrOS. They say "Codex
Astra" in places: the owner has given them to Neon, and Astra reviews your fixes afterwards. Ignore
any line about who runs GitHub VMs, which scripts to run on Windows, or who pushes: the coordinator
does all of that.

**Start from the current `origin/neon/sweep-r159`**:
`git fetch origin neon/sweep-r159 && git checkout -B neon/sweep-r159 origin/neon/sweep-r159`.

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
Use `CARGO_TARGET_DIR=/tmp/target-r159`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`,
`CARGO_PROFILE_TEST_DEBUG=0`, `-j2`, and check `df -h /` first (under 1.5 GB free: don't build).
- App code (`src/`) is in `grimoire-tui`: you can't link its tests, but **do compile them**:
  `cargo check -j2 -p grimoire-tui --tests` (needs about 2 GB free; skip and say so if less). Say what
  each new test should print on the old code; the coordinator runs it.
- Brain code: `cargo test -j2 -p grimoire-brain --features runtime --lib <test name>` (or `--test <file>`
  for its tests folder). Show each new test failing before its fix.
- Don't run workspace-wide clippy or link the `grimoire-tui` test binary. Delete `/tmp/target-r159`
  before you package. Never touch another session's `/tmp` folders.

Other Neon sessions work on Brain's graph code (edges, fields, Markdown, queries, Study) and PDF code at the same time. Stay in the files each batch lists.

Deliver `WrOS-Neon-result-r159.zip` (Python's `zipfile`) with `NEON_REPORT.md` (a table: finding id,
verdict, fix in a line, test, failure before the fix (as run, or as expected if you couldn't run it),
checks run) and `git format-patch origin/neon/sweep-r159..HEAD`. No credentials, and never ask for any.

# B18-cards · section B

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — none.

Files — src/app/outline/cards.rs, src/app/outline/placements.rs, src/palette.rs

Also present upstream — src/palette.rs. Minimal fixes only in shared files.

Review together — Test paste of CRLF, tabs and literal card delimiters. Avoid creating extra cards. For vanished placements leave selection unchanged. Inject reload failure after commit and Undo. Use one eligibility check for palette and dispatcher while placing.

Existing guards — card_draft_stays_open_across_day_change_and_paired_view, card_draft_saved_on_ctrl_q_quit, empty_card_draft_discarded_cleanly_on_quit

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### B · CR252-004 · Minor · Keep card syntax inside a captured quote literal

src/app/outline/cards.rs:200 — prefill_for_note

Failure case — If the quote contains :: , the saved card uses only the text before that separator as its prompt. The supplied capture test uses Estuary :: tidal {{mouth}}. After the writer adds Where river meets tide, this prefill produces prompt Estuary and answer tidal {{mouth}} :: Where river meets tide. The parser selects the first separator, not the separator appended here. Preserve the complete quote as the prompt when constructing the card. Apply the same correction to PDF and Markdown/EPUB prefill.

First regression — src/app/outline/cards.rs · rc36_cr252_004 — Keep card syntax inside a captured quote literal. Exercise if the quote contains :: , the saved card uses only the text before that separator as its prompt.

Change — Keep card syntax inside a captured quote literal. Preserve the complete quote as the prompt when constructing the card.

### B · CR253-005 · Minor · Keep quote delimiters from changing the card fields

src/app/outline/cards.rs:200 — prefill_for_note

Failure case — If a captured quote contains A :: B, the prefill becomes A :: B ::. After the writer types Answer, the saved card has prompt A and answer B :: Answer. The parser uses the first separator. Handle literal quote content before constructing the card syntax. Apply the correction to both PDF and blockquote prefills. The full quote must remain the prompt, as documented in assets/help/43-outline-notes.md:65-68.

First regression — src/app/outline/cards.rs · rc36_cr253_005 — Keep quote delimiters from changing the card fields. Exercise if a captured quote contains A :: B, the prefill becomes A :: B ::.

Change — Keep quote delimiters from changing the card fields. Handle literal quote content before constructing the card syntax.

### B · CR252-003 · Minor · Preserve word boundaries when pasting into a card draft

src/app/outline/cards.rs:79 — paste

Failure case — Pasting front :: followed by a newline and back produces front ::back. The parser no longer recognizes that separator, so saving creates a note with no study card. Pasting front :: back works. Replace line breaks and tabs with spaces before filtering other control characters. Ordinary Outline paste already uses this behavior at src/app/outline.rs:464-473.

First regression — src/app/outline/cards.rs · rc36_cr252_003 — Preserve word boundaries when pasting into a card draft. Exercise pasting front :: followed by a newline and back produces front ::back.

Change — Preserve word boundaries when pasting into a card draft. Replace line breaks and tabs with spaces before filtering other control characters.

### B · CR253-004 · Minor · Preserve whitespace when pasting card text

src/app/outline/cards.rs:79 — paste

Failure case — Pasting Question :: followed by a tab and Answer produces Question ::Answer. The card parser rejects that separator, so saving creates a linked note with no Study card. Pass the original text to Editor::insert_str. Its existing paste normalization converts tabs to spaces and preserves newlines.

First regression — src/app/outline/cards.rs · rc36_cr253_004 — Preserve whitespace when pasting card text. Exercise pasting Question :: followed by a tab and Answer produces Question ::Answer.

Change — Use the same whitespace normalization as ordinary card entry and preserve delimiter spacing.

### B · CR252-005 · Minor · Close or reject the current panel before opening the card draft

src/app/outline/placements.rs:969 — run_outline_action

Failure case — If a writer runs Make card… through Ctrl-K while Connections is open, the card draft opens behind Connections. Connections still receives the keys, so the action appears not to work. The guard permits panel, pdf_edit and epub_edit, but their handlers and drawing run before card_draft. Apply one consistent rule to all three states. Reject the action until the current panel closes, or explicitly complete the transition without discarding another edit.

First regression — src/app/outline/placements.rs · rc36_cr252_005 — Close or reject the current panel before opening the card draft. Exercise if a writer runs Make card… through Ctrl-K while Connections is open, the card draft opens behind Connections.

Change — Close or reject the current panel before opening the card draft. Apply one consistent rule to all three states.

### B · CR253-008 · Minor · Do not open a card draft behind another editor

src/app/outline/placements.rs:969 — run_outline_action

Failure case — With Connections or a PDF/EPUB editor open, Ctrl-K still offers Make card…. This branch installs card_draft but leaves the existing panel or editor open. That owner continues to receive rendering and ordinary keys before the card draft. Reject the action with the existing busy message while panel, pdf_edit, or epub_edit owns input. Preserve any unsaved text in that owner.

First regression — src/app/outline/placements.rs · rc36_cr253_008 — Do not open a card draft behind another editor. Exercise with Connections or a PDF/EPUB editor open, Ctrl-K still offers Make card….

Change — Do not open a card draft behind another editor. Reject the action with the existing busy message while panel, pdf_edit, or epub_edit owns input.

### B · CR250-080 · Minor · Reject a numbered location if its placement is gone

src/app/outline/placements.rs:292 — find_row

Failure case — Place Alpha under Beta, return to Today, and open Alpha's locations. Ctrl-Z removes the Beta placement, but revalidation restores the old details panel. Pressing Beta's number now opens Beta with an unrelated first row selected, or an empty list. A missing find_row result should stop the jump. Refresh the locations and tell the writer that the selected place is gone.

First regression — src/app/outline/placements.rs · rc36_cr250_080 — Reject a numbered location if its placement is gone. Exercise place Alpha under Beta, return to Today, and open Alpha's locations.

Change — On find_row miss stop navigation, refresh locations and explain the missing placement.

### B · CR250-081 · Minor · Record Undo before reloading the list after a successful placement

src/app/outline/placements.rs:706 — place_here

Failure case — The placement is saved before self.load, but the Undo entry is written after it. If the view reload fails, Ctrl-Z can undo an earlier change instead of the placement that just saved. Record the command as soon as publication succeeds, as remove_selected does. An isolated SQLite 3.40.0 probe confirmed that a WAL reader could read the stamp while another connection held BEGIN IMMEDIATE, but neither derived write could start. Both writes started without that lock. In WrOS, the failed advance leaves the stamp stale and the reload attempts a rebuild before recording Undo. The WrOS UI sequence was traced, not run.

First regression — src/app/outline/placements.rs · rc36_cr250_081 — Record Undo before reloading the list after a successful placement. Exercise the placement is saved before self.load, but the Undo entry is written after it.

Change — Record Undo before reloading the list after a successful placement. Record the command as soon as publication succeeds, as remove_selected does.

### C · CR250-082 · Minor · Gate incompatible actions in both palette and dispatcher

src/palette.rs:334 — entries

Failure case — entries offers ALL with only outline_actions_available. While placing Alpha, Locations hits run_outline_action then browse redirects to placing_key.

First regression — src/palette.rs · rc36_cr250_082 — Gate incompatible actions in both palette and dispatcher. Exercise entries offers ALL with only outline_actions_available.

Change — Gate incompatible actions in both palette and dispatcher. Test Locations and both delete choices during placement and again after Esc.

## Boundaries and checks

Test paste of CRLF, tabs and literal card delimiters. Avoid creating extra cards. For vanished placements leave selection unchanged. Inject reload failure after commit and Undo. Use one eligibility check for palette and dispatcher while placing.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Outline notes (43) and Outline connections (44). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

# B20-page-copies · section B

**Codex Astra medium for filesystem safety and worker restart behavior.** Ordinary, no root code. GitHub VMs — none.

Files — crates/grimoire-brain/src/readable.rs, crates/grimoire-brain/tests/runtime_store.rs

WrOS only. Work from development in the assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Write each regression first with offline temp fixtures.

Existing guards — restart_refreshes_stale_markdown_and_moves_linked_anchors and deleting_the_projection_rebuilds_it_from_the_checked_store.

Review together — Check cancellation before acknowledging work, stale stamps after concurrent edits, symlink swaps and failed directory sync. Keep existing anchors and links. Avoid leaking capture metadata into prose when retaining multiline text. Exclude manual graph export, schema changes, UI and unrelated cleanup.

### B · MAJ-B-008 · Major

readable.rs render uses title.lines().next() as the entire root body. PagedBrain::create_note_with_text at Place::default() with two paragraphs leaves only the first line in readable/*.md even when export advances .version. The journal still holds both paragraphs. Moving a multiline child to root triggers the same omission.

First regression — crates/grimoire-brain/tests/runtime_store.rs · readable_keeps_root_paragraphs — create a two-paragraph root, move a multiline child to root, wait for worker completion and check all prose once in order. Reopen with a current stamp and an old first-line-only copy and verify repair.

Change — Write the remaining root lines once before details and children. Preserve blank lines, the day heading and any actual day text. Refresh pre-existing truncated copies even with a matching stamp, using a disposable rendering revision or targeted requeue. Preserve the existing stamp protocol for rollback.

### B · MAJ-B-009 · Major

readable.rs export follows Brain/readable when it is a directory symlink. On fresh projection rebuild, readable_reset scans the target and remove_copy unlinks an unrelated d-2026-12-01.md if that day is absent. Publishing a matching live page also replaces an outside copy.

First regression — crates/grimoire-brain/tests/runtime_store.rs · readable_rejects_redirected_directory — on Linux point readable at a temp folder with a stale day filename and a matching live page. Force rebuild, require worker error and unchanged sentinel bytes and version. Repair directory and retry. Exercise replacement after opening with a deterministic hook if needed.

Change — Open or create readable relative to the library without following the final link. Keep all enumeration, recovery, temporary writes, renames, version reads and deletion anchored to that directory handle on Linux. Refuse unsafe destinations via readable_error and leave pending jobs intact. No changes to the authoritative store.

After Neon, coordinate exclusive help ownership with Claude for the automatic Markdown copy topic and CHANGELOG in the same change. Review tutorial, README, printable and hardware/update docs. No key or menu changes. No new dependencies. Run python tools/check-wros.py for docs. From Git Bash run sequentially with WHAT set to all, py, gates. Stop a check on a missing offline path.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors3.sh WHAT

Commit locally after green checks and report to Claude. No push.

