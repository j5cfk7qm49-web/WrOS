# WrOS, Neon round 75: the sway desk, slice 2 (one shared bar)

New branch `neon/desk-bar` from `neon/base-r75` (fetch it first). It is your round 74 slice 1
(PR #242, with the coordinator's lock and isolation fixes) merged with the layer-shell groundwork
in `crates/wros-wayland` (PR #241). Product code, tests and help.

## Why

The owner chose **option A** from your round 73 mock-ups: one shared WrOS bar across each
screen. Today every tiled view draws its own top bar and two bottom bars, so with 2 to 4 views
the bars repeat and narrow views clip the menus. Read the design's "Shared bar" section
(`docs/superpowers/specs/2026-12-10-rc36-sway-desk-design.md` on `origin/rc36/sway-exploration`)
and your option A pages in `docs/mockups/rc36-bars/` there.

## What's already there

`crates/wros-wayland` now has (read `src/layer.rs`, the `Presenter` methods in `src/client.rs`,
`examples/layer_bar.rs` and the crate docs in `src/lib.rs`):
- `layer_shell_support()` (`Absent` or `Available { version }`), `outputs()`,
  `take_output_changes()`;
- `open_bar(output, BarEdge::Top | Bottom, height)` with an exclusive zone, so sway tiles the
  views between the bars;
- `open_overlay(output, rect)` with `on_demand` keyboard, for dropdowns and panels;
- bars are ordinary `WindowId`s: draw with `window_mut(id).raster`, `present(id)`; events arrive
  as `WindowEvent`s; a bar on an unplugged output comes back as `CloseRequested`.

## What to build

1. **Draw the bars once per screen on the graphical desk** (`src/display/desk.rs`,
   `src/display/backend.rs`, `src/ui.rs`, `src/app/overlays/bar/`):
   - On sway with layer-shell, open a 16 px top bar and a 32 px bottom bar (the info bar and
     the progress bar) on each output. Views then draw no bars of their own (extend the
     existing `compact` path; the view's main area gets the full window).
   - The top bar's W r O S tiles show every view on that screen and mark the focused one. The
     bottom bars show the focused view's details, progress and messages. They follow focus.
   - Menus, the Wi-Fi, sound, battery and clock panels open from the shared bar as an overlay
     surface below it, on the focused screen. Esc, F10, a click outside, or choosing a row
     closes it, and keys return to the view that had focus. A confirmation (`pair_modal()`)
     still blocks every window, bars included.
   - Ctrl-D: the focused view goes fullscreen. Check in the VM whether sway 1.12 then covers
     the top layer; if it doesn't, hide that output's bars while focus mode is on.
   - Fallback: without layer-shell, or if opening a bar fails, each view draws its own bars
     exactly as today. The console and Foot always draw their own.
2. **Help and docs, same change:** `28-wros.md` ("The top and bottom bars"),
   `41-the-graphical-desk.md`, any topic that says each view has its own bars, the tutorial if
   it describes the bars, `docs/keyboard-reference.html` if keys change, CHANGELOG (rc36),
   `docs/GRAPHICAL_TRIAL.md`, `docs/HARDWARE_CHECKLIST.md`.
3. **Tests:**
   - Unit tests for the bar's state: which views the tiles show, focus marking, which view the
     bottom bars follow, the fallback decision, an output removed while a menu is open.
   - `nixos/tests/desk-session.nix`: with two views, OCR finds the menu row text once (not
     twice), the bars sit at the screen's top and bottom (not inside each window: check window
     rects from `GET_TREE` against the output's rect minus 16 and 32 px), a menu opens over
     the narrow view without clipping, Esc returns keys to the view, Ctrl-D, and the lock and
     sign-out still work with bars open.

## Off limits

Sign-in, the lock (`nixos/scripts/wros-session-lock`, `crates/wros-wayland/src/lock*`), the
installer, recovery, the updater, anything run as root, and `Cargo.lock` (no new crates).
Change `crates/wros-wayland` only to fix a real bug you find in the layer code, and say so in the
report with a test.

## Checks

`bash ../neon-prompts/neon-check.sh . rust` if disk allows, else the closest cargo subset
(`wros-wayland` tests, the `grimoire-tui` bin tests for `bar`, `desk`, `layout`, `ui`, and
`src/ui_tests.rs`), clippy `-D warnings`, then `gates`. Tests that need WordNet or the pinned
Python can't run in your sandbox: say which, don't count them as failures. The VM test can't run
there either: keep it linting cleanly; I'll run it on GitHub.

## Return

`git format-patch` from `neon/base-r75`, and `WrOS-Neon-result-r75.zip` with the patches,
`NEON_REPORT.md` (what you built, what you decided, what you found wrong in the design or the
layer API, each check's result) and the check logs. Offer it as a download here and paste
`NEON_REPORT.md` in the chat. If it's too big for one turn, commit in order (bars drawn once,
then menus and panels, then Ctrl-D and fallback, then help and tests), return that, and say
where you stopped.
