# WrOS, Neon round 78: drop the Foot session (desk slice 7)

New branch `neon/drop-foot` from `neon/base-r77` (the same base as round 77; fetch first).
Product code, NixOS modules, tests and help. Effort: medium.

## Why

The owner approved the rc36 sway desk design (`docs/superpowers/specs/2026-12-10-rc36-sway-desk-design.md`
on branch `rc36/sway-exploration` (PR #240), section "Text console and Foot", and slice 7). Its rule, verbatim:

> **Foot is dropped.** The session choice, its launcher path, settings, help and tests go. A
> writer whose saved session is Foot gets the graphical desk on the next sign-in, and the
> changelog says so. rc36 writes only session values rc35 already knows, so going back to
> rc35 still starts.

The text console stays (one view at a time, the fallback when the graphical session can't start).

## What to do

1. **Find every place the Foot *session* lives.** `git grep -n -i foot` matches "footnote" and
   "footer" too; only the session counts. Start from `nixos/modules/sway.nix` (the
   `case "$WROS_SESSION"` launcher, about line 58), the session setting and its Settings row,
   `WROS_SESSION=foot` checks in `src/` (one is at the top of `State::choices()` in
   `src/app/layout.rs`), `os/config/foot.ini`, `nixos/pkgs/helpers.nix`, `nixos/pkgs/paths.nix`
   (`WROS_PATH_FOOT`), `nixos/PARITY.json`, the greeter or launcher that offers the choice, and
   the tests. List them all in your report before changing anything big.
2. **Remove the session choice.** The launcher no longer starts Grimoire in Foot. A saved value
   of `foot` (in whatever file keeps the session choice) is read as the graphical desk. Do
   **not** write any new session value: rc36 may only write values rc35 understands. Keep reading
   `foot` without an error, so an old settings file still starts the desk.
3. **Keep Foot the program where something else needs it.** The VM tests and the headless sway
   probes open `foot` windows as stand-ins, and a terminal may be used elsewhere (check what reads
   `WROS_PATH_FOOT`). Remove a package, path or config file only when nothing uses it any more;
   say in the report what stays and why.
4. **Help and docs, same change:** every help topic that offers or describes the Foot session
   (`23-settings.md`, `28-wros.md`, `41-the-graphical-desk.md`, others you find), CHANGELOG (rc36:
   say a Foot session now opens the graphical desk), `docs/GRAPHICAL_SESSION.md`,
   `docs/GRAPHICAL_TRIAL.md`, `docs/HARDWARE_CHECKLIST.md`, `docs/FEATURE_MATRIX.md` where they
   describe it. Leave `docs/archive/` and `docs/evidence/` alone.
5. **Tests:** a unit or Python test that a saved `foot` value starts the graphical desk; update or
   remove tests that exercised the Foot session; keep the help tests in `src/ui_tests.rs` passing.
   VM tests under `nixos/tests/` that set or check `WROS_SESSION=foot`: update them and name each
   one in the report (Claude runs VM tests; you can't).

## Off limits

The lock and sign-in (`console_lock.rs`, `lock.rs`, `nixos/scripts/wros-session-lock`,
`crates/wros-wayland`), the installer, the updater, anything run as root other than the session
launcher line you're removing, `Cargo.lock`, `flake.lock`, CI workflows, and the View menu files
from your round 77 (`src/app/overlays/bar/mod.rs`, `27-the-menu.md`) unless a Foot row is there.
`src/display/sway.rs` and `src/display/desk.rs` are being fixed by Codex right now: don't touch
them.

The session launcher is start-up code. Change only the Foot branch, and quote every changed line
of `nixos/modules/sway.nix` (and any other start-up script) in the report, before and after.

## Checks

As in round 77: your preinstalled toolchain for `cargo fmt`, clippy `-D warnings` and the
`grimoire` bin tests you can run; the Python tests for anything in `os/` or `nixos/scripts`
(`python3 -m pytest os/tests -q` for the ones that don't need Nix); the host-runnable gates. Say
which tests need our Nix checks and didn't run.

## Return

`git format-patch` from `neon/base-r77`, and `WrOS-Neon-result-r78.zip` with the patches,
`NEON_REPORT.md` (the list from step 1, what you removed and kept and why, the start-up lines
before and after, each check's result) and the check logs. Offer it as a download here and paste
`NEON_REPORT.md` in the chat.
