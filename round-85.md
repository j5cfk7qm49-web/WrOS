# WrOS, Neon round 85: bring your rounds 77 and 78 onto the merged desk

New branch `neon/desk-views-foot` from `neon/base-r85` (fetch first). It is `development` at
`902a36e9`, where the graphical desk (#242) has just been merged, including CodeRabbit rounds 5 to 9.

Your round 77 (View submenus, `42ca399f`) and round 78 (drop Foot, `3b7cbcfe`) were made on
`a26d67b3`. Their patches are in `round-85/` on this `neon/prompts` branch. Apply both, round 77 then
round 78, as two commits keeping your authorship. Round 77 conflicts in `CHANGELOG.md` and three
places in `src/app/layout.rs`: keep everything development added (it is reviewed and VM-tested) and
re-apply your change on top of it. Do not change desk behaviour beyond what your patches did.

Also, in `assets/help/41-the-graphical-desk.md`, say that dragging the divider with the mouse works
only when exactly two views are open (issue #246, first item), and fold the round-83 Q2 wording from
your round 83 report in if it still applies.

WrOS is in a development sprint: get it working and tested; skip polish.

Off limits: the lock and sign-in (`console_lock.rs`, `lock.rs`, `crates/wros-wayland`,
`nixos/scripts/wros-session-lock`), the installer, the updater, anything run as root, `Cargo.lock`,
`flake.lock`, CI workflows, new crates.

## Checks

`cargo fmt`, clippy `-D warnings` on the workspace with tests, the full `grimoire` test suite
(including `ui_tests` and `bar_ui_tests` help-rule tests), and `bash tools/nix-gates.sh` if you can.
Put logs in the zip.

## Deliver

A zip named `WrOS-Neon-result-r85` with `patches/` (two `git format-patch` files on `902a36e9`),
`logs/` and `NEON_REPORT.md` (conflicts and how you resolved each, test counts). No credentials,
nothing pushed.
