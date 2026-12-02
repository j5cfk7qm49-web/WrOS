# WrOS, Neon round 14: make the tty7 installer VM test drive the screens reliably

## 0. Your tools

Same as last round: Rust (rustfmt, clippy), ruff, Python 3, the dev libraries and headless sway
1.7. Reinstall only what's gone; `export TMPDIR=$HOME/tmp; mkdir -p $TMPDIR`. Your sandbox has a
10-minute limit per command and little disk: run the Rust tests in parts as you did last round,
and say which parts you ran.

## The source

```sh
git clone --branch neon/base-r14 --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros
cd wros && git log -1 --format=%H   # must print c53b9fa1248d524b9d5a3ea88127fb14cc1b551c
```

That is your round-13 work (all four patches applied) plus three commits: a fix of mine in
`wros-install-session` (below), a reproducible-build fix for Grimoire in
`nixos/pkgs/rust-packages.nix` (don't touch that file), and a CI change. Return patches made with
`git diff` against it, as before.

## 1. Rules

The same rules as round 13 (section 1 of
https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/round-13.md), except that the
one-time dependency exception is used up: no `Cargo.toml` or `Cargo.lock` changes this round.
Root code (`nixos/scripts/`, `os/scripts/`, `nixos/modules/`) still gets the full symlink and
check-then-use review; tests first; nothing outside the flag; never claim a check you didn't run.

## 2. Results of round 13

All four patches applied. On GitHub CI everything passed: gates, every Rust and Python suite, the
system build, and the VM tests `install-encrypted`, `live-graphical`, `live-session`,
`live-rescue`, `helpers-no-fhs`, `wayland-greeter`, `wayland-session`, `wayland-lock` and
`wayland-seams`. `wayland-live`'s first subtest passed (live ISO boots into sway), and **the
installer came up under its own sway on tty7**: `_wros-installer`'s sway ran, `wros-installer`
connected over the socket, the ready file appeared, the folder and socket had the right owner and
mode, and OCR read *"WrOS - Install / Keyboard layout / Choose the keyboard layout for the
encrypted disk unlock prompt and writing session … Colemak … Enter continue"*.

Then it failed: the test typed every later screen's keys within about one second (four `ret`, the
two passwords, `down`, `ret`) without checking which screen was showing, and the install never
finished; `wait_until_fails("pgrep -u _wros-installer -x wros-installer", timeout=900)` timed out.
Nothing else in the repository drives the installer's screens: `install-encrypted` calls
`wros-install-core` directly. So this sequence was never checked.

What I changed in `wros-install-session`: `prepare_frontend_dir` gave the folder to
`_wros-installer` **before** root bound, chowned and chmodded the socket inside it by path, so a
process running as that user could have swapped the socket for a symlink in between and had root
chown the link's target. The folder now stays root's until the socket is set up, and
`hand_over_frontend_dir()` gives it to `_wros-installer` afterwards (test:
`test_frontend_dir_stays_root_owned_until_the_socket_is_set_up`). Keep that order.

Two more things the run showed:

- sway as `_wros-installer` logged `Failed to open DRM node '/dev/dri/card0': Permission denied`
  and `Unable to clone DRM fd for client fd`, then drew with the software renderer. It works, but
  it is slow on the laptop.
- After 10 idle minutes **the live session itself idle-locked** (`wros-session-lock … starting
  swaylock`). The `wros-live` account's password is `wros-live-session-only`, which no writer
  knows, so a live-ISO writer who steps away for 10 minutes would be locked out of their session.

## 3. What to do

1. **Make the installer test drive each screen deliberately.** Read the installer's screens and
   keys in `crates/wros-installer/` (screen titles, the order, which key moves on, how a password
   is confirmed, how the disk is chosen) and the console installer's UI tests. In
   `nixos/tests/wayland-live.nix`, before each step wait until the expected screen is showing
   (OCR of its title with `wait_until_succeeds`-style retries on `get_screen_text()`, or a state
   the installer already writes, if there is one; don't add a test-only hook to the product),
   then send that step's keys. Take a screenshot at each step with a clear name. If OCR can't read
   a title reliably, say which and use the next most reliable signal. Then check the finished
   install the way the current test does, and make sure the forced tty7 failure subtest after it
   still runs.
2. **The installer's sway and the GPU.** Find out why `_wros-installer`'s sway can't open
   `/dev/dri/card0` (seatd hands over the DRM fd, but the renderer opens the node by path), and
   fix it the narrowest way that keeps tty1 and `wros-live` unaffected and behind the flag (for
   example a group for `_wros-installer` only, or a renderer setting). Say what you chose and why,
   and what it would let `_wros-installer` reach that it couldn't before.
3. **The live session must not lock the writer out.** Find what rc33's live session did on idle
   (it ran the console session, not sway; check `os/scripts/wros-session`, `os/scripts/wros-lock`
   and the live module) and make the Wayland live session do the same: most likely no idle lock
   for `wros-live`, keeping the screen-off timeout. Installed systems keep their lock unchanged.
   Add a test that pins it (a unit test where possible, and a check in `wayland-live`).

If it doesn't all fit, do 1 first, then 3, then 2, and say where you stopped.

## 4. Checks before you return

Run `cargo fmt --all -- --check`, clippy with `-D warnings` and the Rust tests (in parts), and
`python3 -m unittest discover -s os/tests -t os/tests`. Don't pipe them. For each VM test you
touched: preamble plus `testScript` through `ruff check --select F --ignore F821`, no stray `''`,
`tr '\\0' '\\n'` (double backslash) for any environ read, and read it once more for undefined
names and wrong driver calls.

## What to return

`WrOS-Neon-result-r14.zip` with `patches/0001-….patch` … (same format as before),
`NEON_TESTS.txt` (`wayland-live`, `install-encrypted`, `live-graphical`, `live-session`,
`live-rescue`, `wayland-session`, `wayland-lock`, plus any new VM test) and `NEON_REPORT.md`
(files changed, tests added and what each proves, your DRM choice and what it grants, what rc33's
live session did on idle and what you changed, what you ran with each result, what you couldn't
verify, candid risks).
