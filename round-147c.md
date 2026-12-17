# WrOS, Neon round 147c: the sources entry box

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

**Building:** the sandbox disk is shared with other Neon sessions, so do not link the `grimoire-tui` test binary. Type-check instead: `cargo clippy -j2 --workspace --all-targets -- -D warnings` with `CARGO_TARGET_DIR=/tmp/target-r147c`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`, then `cargo fmt --all --check` and `python3 -I tools/check-wros.py`. Delete your target dir before you package. The coordinator runs your tests before and after each fix on a bigger machine, so say in the report what each test should print when it fails on the old code.

Deliver `WrOS-Neon-result-r147c.zip` with `NEON_REPORT.md` (a table: finding id, verdict, fix in a
line, test, failure before the fix (as run, or as expected if you couldn't link), checks run) and
`git format-patch origin/neon/sweep-r147..HEAD`. No credentials, and never ask for any.

## Batch C03-source-entry


**Codex Astra low for local logic and repository fixtures.** Ordinary. GitHub VMs — none.

Files — src/app/overlays/sources/draw.rs, src/app/overlays/sources/input.rs, src/app/shell/draw.rs, src/ui.rs

Also present upstream — src/ui.rs. Minimal fixes only in shared files.

Review together — Test long and multiline paste, narrow screens, hidden tree and both themes. Keep manual codes out of logs and fixtures synthetic.

Existing guards — a_wide_switcher_names_all_three_views, inside_the_clearing_the_switcher_shows_the_view_and_a_dot_for_each, a_very_narrow_switcher_keeps_its_arrows

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### C · CR214-043 · Minor · Show the full locator before the writer confirms

src/app/overlays/sources/draw.rs:151 — render

Failure case — In a 60-column tile, the quote box has at most 58 inner columns. A valid 64-character ASCII page label does not fit. The renderer called at src/app/overlays/sources/draw.rs:528-535 truncates both Value and Citation, but Enter inserts the full label. Wrap the locator or let the writer scroll through it. Keep the full value inspectable without reducing the allowed length.

First regression — src/app/overlays/sources/draw.rs · rc36_cr214_043 — Show the full locator before the writer confirms. Exercise in a 60-column tile, the quote box has at most 58 inner columns.

Change — Show the full locator before the writer confirms. Wrap the locator or let the writer scroll through it.

### C · CR214-044 · Minor · Do not join separate page numbers on paste

src/app/overlays/sources/input.rs:582 — paste

Failure case — If a writer pastes 42 and 43 on separate lines into an empty Printed page value, src/app/overlays/sources/input.rs:596-603 deletes the newline and stores 4243. The citation formatter accepts it as one page. Reject embedded line breaks and tabs with a notice instead of deleting them. A single-line value such as 42 or 42-43 should still paste normally.

First regression — src/app/overlays/sources/input.rs · rc36_cr214_044 — Do not join separate page numbers on paste. Exercise if a writer pastes 42 and 43 on separate lines into an empty Printed page value, src/app/overlays/sources/input.rs:596-603 deletes the newline and stores 4243.

Change — Do not join separate page numbers on paste. Reject embedded line breaks and tabs with a notice instead of deleting them.

### C · RB248-001 · Minor · Keep the manual Google Drive linking code readable in Daylight Slate

src/app/shell/draw.rs:256 — draw_link_offer

Failure case — The manual code becomes nearly invisible when a writer links Google Drive with Daylight Slate active. The new canvas fill at src/ui.rs:251-262 puts #f2f5f3 behind this explicit White foreground. The contrast is approximately 1.10:1.

First regression — src/app/shell/draw.rs · rc36_rb248_001 — Keep the manual Google Drive linking code readable in Daylight Slate. Exercise the manual code becomes nearly invisible when a writer links Google Drive with Daylight Slate active.

Change — Use contrasting theme tokens on the code and its actual background in both themes.

### C · CR214-056 · Minor · Point writers to a visible way to open a scene

src/ui.rs:128 — draw_surface

Failure case — If the open scene is removed while other scenes remain, a project refresh can leave Write with no scene open. The compact Write tile hides the tree at src/ui.rs:222-231, but the empty editor still says “Select a scene on the left and press Enter”. Use that hint only when the tree is visible. In compact Write, tell the writer how to return to a view with the scene tree.

First regression — src/ui.rs · rc36_cr214_056 — Point writers to a visible way to open a scene. Exercise if the open scene is removed while other scenes remain, a project refresh can leave Write with no scene open.

Change — Point writers to a visible way to open a scene. Use that hint only when the tree is visible.

## Boundaries and checks

Test long and multiline paste, narrow screens, hidden tree and both themes. Keep manual codes out of logs and fixtures synthetic.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Your projects (26) and Writing (03). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

