# WrOS, Neon round 73: the bar prototypes and the Sway window-management exploration

New branch `neon/sway-exploration` from `development` (fetch it first). Documents and mock-ups
only: no product code, no tests, no Nix changes.

## Why

The owner's roadmap for rc36 (read `docs/ROADMAP.md` on branch `rc36/vision`, PR #237, section
"RC36", and `docs/DESKTOP_APP_VISION.md` there) says rc36 is "an exploratory step toward letting
Sway manage the graphical desk's windows and layout, potentially replacing Grimoire's own
graphical pane management". rc36 shipped the two-view pair (#190, help topic
`assets/help/41-side-by-side-views.md`). Two things are still owed:

1. "Compare one shared WrOS bar and Swaybar with real-size prototypes; no bar choice is final."
2. "Investigate the broader use of Sway for splits, resizing, swapping, focus, tabs/stacking,
   more views and future multiple monitors."

Both go to the owner to choose from. Neither is a decision.

## How it works today (check it in the code)

- `nixos/modules/sway.nix`: a kiosk sway with no default bindings, `bar { mode invisible }`, no
  Xwayland, no borders.
- `src/display/sway.rs`: bounded i3-ipc transactions (`GET_TREE`, `COMMAND`) against the
  writer's sway. The primary view is app id `wros.grimoire`, the companion
  `wros.grimoire.companion`. `src/app/pair.rs` holds the pair model (orientation, ratio, focus,
  per-project memory). `src/display/desk.rs` draws a view.
- Each view draws WrOS's own bars: the top bar (menus, the W r O S tiles, Power) and the two
  bottom bars (view details; progress and messages). See `assets/help/28-wros.md`, "The top and
  bottom bars". Check in the code whether both views of a pair draw full bars today, and say so.
- The terminal (console, Foot) keeps Grimoire's own single-view layout.

## Deliverable A: bar prototypes

Real-size static HTML mock-ups in `docs/mockups/rc36-bars/` with an `index.html` that links them.
Use WrOS's look: Unifont, the default theme's colours (find them in the theme code), the tiles,
keycaps and Power as they are drawn now. Sizes: 1366x768 (the HP Stream) and 1920x1080.

Show a Write | read pair (left-right 60:40) and a Write over Outline pair (top-bottom 50:50) in
each of these:

- **A. One shared WrOS bar.** One top bar and one set of bottom bars across the whole screen;
  the tiles show both paired views and which one has focus; the bottom bars follow the focused
  view.
- **B. Per-view bars, as today** (or as the code shows they are).
- **C. Swaybar.** Sway's own bar shows WrOS's tiles, clock, Wi-Fi, sound and battery through a
  status command; the views draw no bars of their own.

For each, add a short panel beside the mock-up: how menus open (Esc, F10, mouse), where focus
shows, what Ctrl-D focus mode leaves on screen, what the lock and the text console see, what is
lost or duplicated, and what it would take to build (which files, rough size). Don't pick one;
end with the trade-offs in a table.

## Deliverable B: exploration report

`docs/superpowers/specs/2026-12-10-sway-window-management-exploration.md`. For each of: more
than two views, splits within a split, resizing, swapping, focus movement, tabs and stacking,
workspaces, and multiple monitors:

- what sway offers (cite sway(5) and sway-ipc(7) from the sway 1.12 sources or man pages);
- what WrOS would need: an app-level command, a menu row and key, how the terminal layout
  represents it, what's saved per project, and how lock, sign-in and the installer stay isolated;
- risks: memory and CPU per extra Grimoire window on the HP Stream (2 GB RAM; estimate from the
  code, say it's an estimate), focus and modal boxes across windows, sway restarts, and saves;
- whether Grimoire's own graphical pane management could be replaced by sway, and what would
  remain in Grimoire.

End with suggested slices for rc37 and later, each small enough for one PR, and a list of
decisions only the owner can make. Mark every claim as checked in code, checked in sway docs, or
an assumption.

## Checks

`python3 -I tools/check-wros.py` (local links must resolve). No Rust or Nix checks needed.

## Return

`git format-patch` from the `development` commit you branched from, and
`WrOS-Neon-result-r73.zip` with the patch and `NEON_REPORT.md` (what you found about the bars
today, a summary of each mock-up, and the report's decision list). Offer the zip as a download
here and paste `NEON_REPORT.md` in the chat.

## Addendum (owner, 2026-12-10): explore sway across as much of WrOS as possible

The owner wants the exploration to cover as much of WrOS as possible, not just the paired
views. In Deliverable B, add a section that goes through every part of WrOS and asks whether
sway could manage it, and what that would look like:

- every view: Write, read (EPUB now, the rc37 PDF page view next), Outline, Study, Brain,
  Library, Review, Settings, the tutorial and the music pane;
- boxes and overlays: Find anything (Ctrl-K), the menus, the Wi-Fi, sound, battery and clock
  panels, confirmations, the Quote into draft preview, catalogue search, the help (F1);
- the bars (tie this to Deliverable A), messages and notifications, focus mode (Ctrl-D);
- sign-in (the greeter), the lock screen, the installer, the live session and the recovery menu;
- multiple monitors, and what a second screen could show.

For each, say: what sway would do (a tiled window, a floating window, a scratchpad, a
workspace, an output), what Grimoire would still own, what the terminal session does instead,
and the risks (security of sign-in, lock and installer isolation; focus and saving across
windows; memory on the HP Stream). Then rank the parts by how much a writer gains against the
risk and work, and turn the top ones into the rc37-and-later slices. The terminal version must
stay complete on its own.
