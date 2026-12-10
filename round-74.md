# WrOS, Neon round 74: the sway desk, slice 1 (the layout tree)

New branch `neon/desk-layout` from `neon/base-r74` (fetch it first; it is `development` plus PR
#238's pair tests and modal focus fix). Product code, tests and help.

## Why

The owner approved [the rc36 sway desk design](https://github.com/j5cfk7qm49-web/WrOS/blob/rc36/sway-exploration/docs/superpowers/specs/2026-12-10-rc36-sway-desk-design.md)
(branch `rc36/sway-exploration`, PR #240; read it first, all of it). Your round 73 report is
beside it. This round builds **slice 1**: a layout tree of up to 4 views that replaces today's
two-view pair, so writers can keep more of what they need in view. Every later slice (the shared
bar, Help and the tutorial as views, monitors, tabs and desks, floating boxes) builds on it, so
get the model and the sway reconciliation right and leave the rest out.

## What to build

1. **`src/app/layout.rs`, replacing `src/app/pair.rs`.** The tree, commands and saved record as
   the design's "Layout model" section says:
   - A node is a leaf (`DeskView`) or a container: left-right or top-bottom, 2 to 4 children,
     shares in permille, display mode `split` only in this slice (keep the field so slice 5 can
     add tabs and stack without a format change; reject other values when loading).
   - At most 4 leaves, at most one container inside another, each view at most once.
   - Commands: open a view beside, below or in place of the focused one; close the focused view
     (the last view can't close); focus left/right/up/down; swap with the neighbour; equalise;
     move the divider of the focused split; the two-view commands of today as these commands on
     a pair.
   - Saved per project at `data_dir/desk-layouts/<project-key>.json`, version 1, at most 16 KiB,
     keyed by screen setup (sorted output names and sizes; one setup is all slice 1 needs, but
     store the key), written atomically the way `pair.rs` writes today (no symlink following,
     size cap, `Pair::valid`-style validation). A file that can't be read or validated gives a
     single Write view and is left in place.
   - Read a `desk-pairs/<key>.json` from earlier rc36 builds once, as a two-view layout.
   - Pure model, no sway or display code in it: the Windows app will reuse it.
2. **`src/display/sway.rs` and `src/display/desk.rs`: one window per leaf.**
   - App ids `wros.grimoire` for the first leaf, `wros.grimoire.view-1` to `view-3` for the
     others (`wros.grimoire.companion` becomes `view-1`; update `nixos/modules/sway.nix` rules
     that name it).
   - Build the sway commands from the tree (`splith`, `splitv`, `resize set` in ppt), then
     confirm with `GET_TREE`, keeping today's bounded IPC (one-second deadlines, 2 MB replies).
     A mismatch retries once, then falls back to the last confirmed layout and says so in the
     message bar.
   - Keep `pair_modal()` behaviour for every window: a confirmation in one view blocks keys and
     clicks in all of them.
   - A view narrower than WrOS's minimum draws "Too narrow: widen this view or press Ctrl-D"
     instead of a broken layout.
3. **Keys** (from the design's table; this slice only): Ctrl-Alt-Arrows move focus,
   Ctrl-Alt-Shift-Arrows move the divider, Ctrl-Alt-S swap, Ctrl-Alt-Tab next view, Ctrl-Alt-E
   equalise. Menu rows under the existing view menu for opening a view beside or below, closing
   it, and equalise. Foot and the console leave these out, as they do for pairs now.
4. **Help and docs, same change** (CLAUDE.md's rule): rename topic 41 to "The graphical desk"
   (`41-the-graphical-desk.md`, fix every link), `24-every-key.md`, `27-the-menu.md`,
   `help_context`, the tutorial if it mentions pairs, `docs/keyboard-reference.html`, CHANGELOG
   (rc36 section: what changed and that rc35 ignores the new file), `docs/GRAPHICAL_TRIAL.md`
   and `docs/HARDWARE_CHECKLIST.md`.
5. **Tests.**
   - Unit tests in `layout.rs`: limits (5th view refused, second nesting refused, duplicate view
     refused), every command on 1, 2, 3 and 4 views, directional focus in nested trees, save and
     load round trip, bad files (oversized, symlink, wrong version, invalid tree) give one Write
     view, the old `desk-pairs` record loads once.
   - `nixos/tests/pair-session.nix` becomes `desk-session.nix` (rename in `flake.nix` too): keep
     every current subtest, and add three views (Write | read over Outline), focus by direction,
     close back to one, and restore after sign-out and restart. Keep the idle CPU check, now
     with three views against twice the single-view figure.

## Off limits

Sign-in, the lock, the installer, recovery, the updater, anything run as root, `Cargo.lock`
(no new crates in this slice), and the bar code (slice 2 is someone else's, in
`crates/wros-wayland` and `src/app/overlays/bar/`; don't touch those).

## Checks

`bash ../neon-prompts/neon-check.sh . rust` if disk allows, else the closest cargo subset (the
`grimoire-tui` bin tests for `layout`, `pair`, `desk`, `sway`, and `src/ui_tests.rs`), clippy
`-D warnings`, then `gates`. The VM test can't run in your sandbox: make sure it evaluates
(`python3 -I tools/check-wros.py` and the test's lint in `gates`), and I'll run it on GitHub.

## Return

`git format-patch` from `neon/base-r74`, and `WrOS-Neon-result-r74.zip` with the patches,
`NEON_REPORT.md` (what you built, anything in the design you found wrong or had to decide,
each check's result) and the check logs. Offer it as a download here and paste `NEON_REPORT.md`
in the chat. If the work is too big for one turn, commit what's done in order (model first,
then sway, then keys, help and tests), return that, and say where you stopped.
