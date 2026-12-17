# WrOS, Neon round 147a: help and keyboard reference

This is the second wave of the rc36 minor-bug sweep. The batch below was written by Astra (a separate
reviewer) after a full scan of WrOS. It says "Codex Astra" in places: the owner has since given
these to Neon, and Astra reviews your fixes afterwards. Ignore any line about who runs GitHub VMs or
pushes: the coordinator does that.

**Start from the current `origin/neon/sweep-r147`**:
`git fetch origin neon/sweep-r147 && git checkout -B neon/sweep-r147 origin/neon/sweep-r147`.
Other Neon sessions work on the same branch at the same time, on other files, so stay inside the
batch's file list (plus the help topic a fix needs).

The findings are information: check each against the code.
- Fix the real ones, one commit each, with the regression test the batch names (it must fail without
  the fix). Subject: `Fix <finding id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working. No new dependencies, no change to anything saved on disk.
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes, menu paths with `›`).
- **Do not touch `apps/mobile`.**

**Building:** the sandbox disk is shared with other Neon sessions, so do not link the `grimoire-tui` test binary. Type-check instead: `cargo clippy -j2 --workspace --all-targets -- -D warnings` with `CARGO_TARGET_DIR=/tmp/target-r147a`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`, then `cargo fmt --all --check` and `python3 -I tools/check-wros.py`. Delete your target dir before you package. The coordinator runs your tests before and after each fix on a bigger machine, so say in the report what each test should print when it fails on the old code.

Deliver `WrOS-Neon-result-r147a.zip` with `NEON_REPORT.md` (a table: finding id, verdict, fix in a
line, test, failure before the fix (as run, or as expected if you couldn't link), checks run) and
`git format-patch origin/neon/sweep-r147..HEAD`. No credentials, and never ask for any.

## Batch A18-help


**Neon for mechanical documentation and reference checks on a public branch, no credentials.** Ordinary. GitHub VMs — none.

Files — assets/help/04-focus-mode.md, assets/help/24-every-key.md, docs/KEYBOARD_SHORTCUTS.md, docs/keyboard-reference.html

Also present upstream — assets/help/04-focus-mode.md, assets/help/24-every-key.md. Minimal fixes only in shared files.

Review together — Check key precedence in solo, tiled and overflowing views and after a failed review. Verify printable output against the source and actual handlers. No runtime changes.

Existing guards — each_place_opens_the_help_on_its_own_topic, every_menu_row_is_in_the_menu_help, every_key_in_every_key_does_something

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### A · RB242-002 · Minor · Document typewriter scrolling for larger layouts

assets/help/04-focus-mode.md — document or test block

Failure case — A writer with three or four views may think typewriter scrolling only works when expanding Write from a pair. It works for those larger layouts too. Update this sentence to describe a multi-view layout.

First regression — Manual check rc36_rb242_002 in assets/help/04-focus-mode.md against the live action — Document typewriter scrolling for larger layouts.

Change — Document typewriter scrolling for larger layouts. Update this sentence to describe a multi-view layout.

### A · RB242-005 · Minor · Include larger layouts in the typewriter guidance

assets/help/04-focus-mode.md — document or test block

Failure case — A writer who expands Write from three or four views also gets typewriter scrolling. This line mentions only a pair. Update it to say that Write can be expanded from a multi-view layout.

First regression — Manual check rc36_rb242_005 in assets/help/04-focus-mode.md against the live action — Include larger layouts in the typewriter guidance.

Change — Include larger layouts in the typewriter guidance. Update it to say that Write can be expanded from a multi-view layout.

### A · RB242-004 · Minor · Describe typewriter scrolling for larger layouts

assets/help/04-focus-mode.md — document or test block

Failure case — Writers can expand Write from a three- or four-view layout, but this topic says typewriter scrolling applies when expanding from a pair. Update the description to cover all multi-view layouts.

First regression — Manual check rc36_rb242_004 in assets/help/04-focus-mode.md against the live action — Describe typewriter scrolling for larger layouts.

Change — Describe typewriter scrolling for larger layouts. Update the description to cover all multi-view layouts.

### A · RB242-006 · Minor · Describe typewriter scrolling for larger layouts

assets/help/04-focus-mode.md — document or test block

Failure case — A writer expanding Write from three or four views can use typewriter scrolling. This topic says it applies when expanding from a pair. Update the paragraph to cover any multi-view layout.

First regression — Manual check rc36_rb242_006 in assets/help/04-focus-mode.md against the live action — Describe typewriter scrolling for larger layouts.

Change — Describe typewriter scrolling for larger layouts. Update the paragraph to cover any multi-view layout.

### A · CR249-001 · Minor · Describe the overflow-dependent navigation keys

assets/help/24-every-key.md — document or test block

Failure case — With no selection, a zoomed PDF that still fits the pane width turns pages when the writer presses Left or Right, rather than panning as stated here. Those keys pan only when horizontal overflow exists. Page Up and Page Down similarly turn pages when vertical overflow is absent. State these conditions here and in the unconditional navigation descriptions at Line 114 and docs/KEYBOARD_SHORTCUTS.md:32-36. Keep [ and ] documented as unconditional page-turn keys.

First regression — Manual check rc36_cr249_001 in assets/help/24-every-key.md against the live action — Describe the overflow-dependent navigation keys.

Change — Describe the overflow-dependent navigation keys. Keep [ and ] documented as unconditional page-turn keys.

### A · RB214-001 · ? · Qualify the global shortcuts that change inside an EPUB

assets/help/24-every-key.md — document or test block

Failure case — The “Everywhere” table tells readers that Tab switches panes and Ctrl-F searches the manuscript. Inside an EPUB, Tab and Shift-Tab select links, and Ctrl-F opens Find in book. Add the Read exception to the global rows so they agree with the new Read section.

First regression — Manual check rc36_rb214_001 in assets/help/24-every-key.md against the live action — Qualify the global shortcuts that change inside an EPUB.

Change — Qualify the global shortcuts that change inside an EPUB. Add the Read exception to the global rows so they agree with the new Read section.

### A · CR253-001 · Minor · Document the conflict keys in this reference

assets/help/24-every-key.md — document or test block

Failure case — A writer cannot find how to select, edit or save a conflict version here. The table below also describes Enter only as reveal and Esc only as filter/menu. During conflict editing, Enter saves and Esc returns to version selection. Add the number, E, Enter/Ctrl-S and Esc controls with their conditions. Update the printable reference too.

First regression — Manual check rc36_cr253_001 in assets/help/24-every-key.md against the live action — Document the conflict keys in this reference.

Change — Document the conflict keys in this reference. Add the number, E, Enter/Ctrl-S and Esc controls with their conditions.

### A · CR249-025 · Minor · Limit the s instruction to PDF and audio review

docs/keyboard-reference.html — document or test block

Failure case — A writer reviewing an EPUB from Library Drop can press s as instructed and nothing happens. The inbox routes EPUBs to a separate review , where Enter confirms the import and s does not. Distinguish the two review workflows in the help source and regenerate this page.

First regression — Manual check rc36_cr249_025 in docs/keyboard-reference.html against the live action — Limit the s instruction to PDF and audio review.

Change — Limit the s instruction to PDF and audio review. Distinguish the two review workflows in the help source and regenerate this page.

## Boundaries and checks

Check key precedence in solo, tiled and overflowing views and after a failed review. Verify printable output against the source and actual handlers. No runtime changes.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Read an EPUB (40), Read a PDF (42) and Library entry points in Every key (24). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. Assigned help — assets/help/04-focus-mode.md, assets/help/24-every-key.md. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

