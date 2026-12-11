# WrOS, Neon round 77: the View menu's submenus

New branch `neon/view-submenus` from `neon/base-r77` (fetch it first). It is
`rc36/desk-layout` (PR #242) after the close-view, flatten and Sleep fixes and the merge of #238.
Product code, tests and help.

## Why

With three or four views open, the View menu builds about 25 rows: "Outline beside Write", one
row per desk command from `State::choices()` (`src/app/layout.rs`, about line 870: Open … beside,
Open … below, Focus other view, four focus directions, Swap, Equalise, Close this view, two
splits, three split presets, four divider moves, Toggle focus mode), then Quote into draft and
the Write-only rows. `MAX_ROWS` is 12 (`src/app/overlays/bar/mod.rs`, line 35), and
`debug_assert!(rows.len() <= MAX_ROWS)` (line 413) panics in debug builds. The owner chose
**submenus** for this.

## What to build

1. **Two submenu rows in View** (`src/app/overlays/bar/mod.rs`, the `Title::View` arm around
   line 172), on the graphical desk only:
   - **Open a view ›**: the Open … beside and Open … below rows for views that aren't open (at
     most 6). Shown while fewer than four views are open.
   - **Arrange views ›**: Focus other view, Swap, Equalise views, Split left-right, Split
     top-bottom, Set split to 50:50, 60:40 and 70:30, Close this view. Shown with two or more
     views open. Leave out a row that doesn't apply (for example the split presets when the
     focused split can't take them), the way `choices()` already does.
   - The four focus directions and the four divider moves leave the menu. They stay on their
     keys (Ctrl-Alt-arrows, Ctrl-Alt-Shift-arrows) and in Ctrl-K.
   - Keep each row's existing label and `Action`. Don't rename commands: the help tests and the
     VM tests find them by name through Ctrl-K.
   - Reuse the Tools menu's side groups (`side_rows(Side)`: This project, Revision, Notes,
     Practice) for how a submenu opens and closes: Right or Enter opens it, Left or Esc goes
     back, the mouse works the same way. Don't build a second mechanism.
   - Every View menu must fit `MAX_ROWS` in every case: 1 to 4 views, each view focused, Write
     focused or not, Foot and the console (no desk rows there), a project with pins.
2. **Help and docs, same change:** `27-the-menu.md` (View group: the two submenus and what's in
   each; say the focus and divider moves are on keys and Ctrl-K), `41-the-graphical-desk.md`,
   `24-every-key.md` only if a key changes, CHANGELOG (rc36), `docs/GRAPHICAL_TRIAL.md` and
   `docs/HARDWARE_CHECKLIST.md` if they walk through View rows.
3. **Tests:**
   - A unit test that builds the View menu for every combination above and checks
     `rows.len() <= MAX_ROWS` (so the debug_assert can't fire), and that each desk command is
     still reachable from the menu or Ctrl-K.
   - Submenu tests: open with Right and Enter, back with Left and Esc, choose a row, and the
     menu closes and the command runs.
   - Apply `round-77-ctrl-k-read-test.patch` from this branch (`git apply`). It is the test
     `ctrl_k_in_the_read_view_opens_the_palette_and_opens_a_third_view`: today it panics on the
     View menu cap. It must pass unchanged. If `crate::app::pair` paths need adjusting to
     compile, adjust only the paths.
   - `every_menu_row_is_in_the_menu_help` and the other help tests in `src/ui_tests.rs` must
     pass with the new rows.
   - Check every VM test under `nixos/tests/` for F10 › View navigation by position or by row
     text that moves into a submenu, and update it.

## Off limits

Sign-in, the lock, the installer, recovery, the updater, anything run as root, `Cargo.lock`,
`crates/wros-wayland`, and `src/display/sway.rs` (just fixed and in VM testing).

## Checks

`bash ../neon-prompts/neon-check.sh . rust` if disk allows, else the closest cargo subset (the
`grimoire` bin tests for `bar`, `layout` and `ui_tests`), clippy `-D warnings`, then `gates`.
Your round 76 found `nix develop` doesn't fit your disk: use your preinstalled toolchain as in
rounds 74 and 75, and say which tests need WordNet or the pinned Python and didn't run.

## Return

`git format-patch` from `neon/base-r77`, and `WrOS-Neon-result-r77.zip` with the patches,
`NEON_REPORT.md` (what you built, the row counts per case, what you decided, each check's result)
and the check logs. Offer it as a download here and paste `NEON_REPORT.md` in the chat.
