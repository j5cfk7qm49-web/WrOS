# WrOS, Neon round 13: finish Task 9 (the tty7 installer under its own sway)

## 0. Your tools

Your sandbox should still have Rust (rustfmt, clippy), ruff, Python 3, the dev libraries and
headless sway 1.7. Check they still work and reinstall only what's gone. Remember
`export TMPDIR=$HOME/tmp; mkdir -p $TMPDIR` (`/tmp` is `noexec`). Say in your report what you
had to reinstall. Use headless sway again wherever it can check something for real.

## What WrOS is

WrOS is a writing appliance for one old laptop (an HP Stream 11, Intel Gemini Lake, 4 GB RAM,
eMMC). It is NixOS with one full-screen app: **Grimoire**, a Rust writing app that WrOS forks.
This release (rc34) moves every screen onto Wayland under a minimal, locked-down **sway**, behind
the flag `wros.wayland.enable`. The plan is
`docs/superpowers/plans/2026-11-28-rc34-plymouth-wayland.md`. Its design is
`docs/superpowers/specs/2026-11-28-rc34-plymouth-wayland-design.md`.

**Get the source with git:**

```sh
git clone --branch neon/base-r13 --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros
cd wros && git log -1 --format=%H   # must print 041e627bd595572f9112ed2075c952379d3ab099
```

That commit is your round-12 work (all four patches applied) plus my fixes (section 2) and a new
GitHub workflow that runs the VM tests. Make your patches with `git diff` against it and return
them as files, as below. The developer applies them and runs every check, including the VM tests.
**You can't run the VM tests (no Nix, no KVM), so write them carefully; but do run everything
else yourself** (section 4).

## 1. Rules for every change

- **Scope.** Only Task 9's remaining part (section 3). No refactors, renames or formatting sweeps.
  Never edit `flake.lock`, anything under `crates/crossterm-upstream/`, or
  `nixos/pkgs/rust-packages.nix` (someone else is working on build reproducibility there).
- **One dependency exception, this round only.** You may add the in-repo crate as a path
  dependency: `wros-wayland = { path = "../wros-wayland" }` in `crates/wros-installer/Cargo.toml`.
  `Cargo.lock` may change **only** by adding `wros-wayland` (and only crates already in the lock)
  to `wros-installer`'s dependency list. No new outside crates, no version changes. Put
  `git diff Cargo.lock` in your report in full. If adding it would pull in any crate or version
  not already in `Cargo.lock`, stop and say so instead.
- **Code that runs as root** (`nixos/scripts/`, `os/scripts/`, `os/helpers/`, `crates/wros-sys/`,
  `nixos/modules/`): change only what the task needs. Check every path read or written for
  symlink and check-then-use races. No `shell=True`, no command strings built from data. A failure
  must leave the machine bootable and say plainly what went wrong.
- **The signed system is the same on every laptop.** Nothing machine-specific in the closure.
- **Everything new stays behind `wros.wayland.enable`.** The flag-off live ISO and installer,
  `wros-live-rescue` and the console installer must stay as they are.
- **Tests first.** Write the failing test, then the fix. Python tests are `unittest` under
  `os/tests/`; Rust tests sit beside the code; VM tests are `nixos/tests/*.nix`, listed in
  `flake.nix` under `checks.${system}`.
- **Help and wording** (`CLAUDE.md`): a change a writer can see updates `assets/help/` in the same
  patch. Casual, warm, plain, short sentences, **no em dashes**. WrOS says *project*, not *book*.
- **Never claim a check passed that you didn't run.**

## 2. Results of round 12, and what I fixed

All four patches applied. After my fixes below, everything passes: gates, every suite, and the
VM tests `wayland-greeter`, `wayland-lock`, `wayland-session` (crash recovery works end to end),
`wayland-seams`, `wayland-live`, `install-encrypted`, `live-graphical`, `live-session`,
`live-rescue`, `console-lock`, `boot-seams`, `recovery-menu`, `boot-unlock-login`,
`initrd-stable`, `start-frames`, `helpers-no-fhs`. What I changed, and the platform facts behind
it (remember these):

1. **`live.nix` must import `./sway.nix`.** Only the installed system imported it, so
   `config.wros.wayland` didn't exist on the live system and every check that builds the live ISO
   failed to evaluate. Fixed. Any module that reads `config.wros.wayland` must be in a system that
   imports `sway.nix`.
2. **sway 1.12 remembers `output * power off` as a setting.** After it, a named
   `output <name> power on` alone left the screen dark. `wros-outputs-on` now runs
   `output * power on` first, then each output by name, and logs every run to the journal.
3. **`swayidle -w` waits for every command, not just `before-sleep`** (its man page says so). The
   idle lock's supervisor runs until unlock, so swayidle could never run `resume` while locked:
   the writer would type their password on a black screen. The idle lock now goes through
   `swaymsg exec`, which returns at once and still runs the supervisor in the writer's session.
   Never give swayidle a command that runs for long.
4. **A modifier key pressed alone is not idle activity in sway 1.12.** Tests wake the screen with
   Esc, not Shift.
5. **In a Nix `'' … ''` test script, write `tr '\\0' '\\n'`,** not `tr '\0' '\n'`: the single
   backslash reaches Python as a real NUL and newline, the environ never splits into lines, and a
   "no such line" check passes on garbage.
6. **greetd runs `initial_session` (the live autologin) once per boot** and records it in
   `/run/greetd.run`. A test that restarts greetd and expects the autologin again must
   `rm -f /run/greetd.run` first.
7. **OCR reads the title bar, not words typed into the editor.** Don't assert typed text by OCR;
   assert it from files or process state.

The VM tests now also run on GitHub (`.github/workflows/nix-vm.yml`), one runner per test. You
don't need to do anything for that.

## 3. What to build: the rest of Task 9

Round 12 stopped cleanly: the Wayland live session hands off to the **console** installer on
tty7 and comes back. This round puts the installer on tty7 under its **own** minimal sway. Read
the plan's Task 9 (about line 339), the spec's *The live ISO and installer under sway* and
Decision 1, and your round-12 report's seat design.

- **The installer's sway on tty7** runs as the locked system user `_wros-installer`, with
  `/etc/wros/sway-installer.conf` (same kiosk base as the greeter and writing configs: no default
  bindings, no bar, no Xwayland). Seat: `seatd` with its socket restricted to a dedicated group
  that only `_wros-installer` is in, as you recommended. Enable it only with
  `wros.wayland.enable`. tty1's logind session must stay untouched.
- **`wros-installer` draws with `wros_wayland::Presenter`** when `WAYLAND_DISPLAY` is set, using
  the new path dependency. The installer's screens, keys and wording stay the same as the console
  installer's.
- **The debconf channel moves to a private Unix socket:** a `0700` directory and `0600` socket
  owned by `_wros-installer`, its path passed with `--frontend-socket`, and the peer checked with
  `SO_PEERCRED` on `accept()`. Refuse a peer with the wrong UID. No raw fd inherited through
  sway's `exec`.
- **Fallback.** If the tty7 sway doesn't draw a first frame within the timeout (same ready-file
  and timeout pattern as the greeter launcher, `nixos/scripts/wros-greeter-session`), stop it and
  run the console installer on `/dev/tty7` exactly as now. Log what happened, plainly.
- **Keep every installer safety contract unchanged:** fresh-target guards, the locked
  `_wros-installer` UID, target-only cleanup, the nonce-bound completion proof, `chvt 1` refused
  if the live Grimoire caller died, and the return to tty1. Read the spec's list first and say in
  the report how each one still holds.
- **Tests.**
  - Unit tests: the socket refuses a wrong-UID peer and accepts the right one; the launcher
    falls back to the console installer when the sway never becomes ready; the seat and socket
    paths are created with the right owner and mode and refuse a pre-existing symlink.
  - VM test: extend `nixos/tests/wayland-live.nix` (it boots the live ISO with the flag on) to
    start the installer from the live session, check that a sway runs as `_wros-installer` on
    tty7 and that the installer draws (screenshot plus OCR of a heading), complete an encrypted
    install the way `nixos/tests/install-encrypted.nix` does, and check the result the same way.
    Add a subtest that forces the tty7 sway to fail (bind-mount an empty file over
    `/etc/wros/sway-installer.conf`, as the greeter tests do) and checks the console installer
    takes over on tty7. Keep `install-encrypted`, `live-graphical`, `live-session` and
    `live-rescue` passing unchanged.

**If it doesn't all fit,** stop at a clean boundary (for example: socket and launcher done and
unit-tested, the VM test next round), make sure what you return builds and passes on its own, and
say exactly where you stopped.

## 4. Before you return: run the checks yourself

From the repository root, and fix anything they report:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
python3 -m unittest discover -s os/tests -t os/tests
```

Don't pipe these into another command. Name any test you couldn't run and why (the 18 grimoire
tests that need WordNet or the prose runtime are fine; list them again). For every VM test you
touched: put the preamble text and the `testScript` in a scratch `.py` file, run
`ruff check --select F --ignore F821 <file>`, check the `.nix` for stray `''`, and read the
script once more for undefined names and wrong driver calls.

## What to return

One ZIP, `WrOS-Neon-result-r13.zip`, containing:

1. **`patches/0001-<slug>.patch` …**: small patches in order, each a unified diff with `a/` and
   `b/` paths from the repository root, made against the base commit plus the earlier patches,
   applying with `git apply --3way`. Begin each with one line `Subject: <what changed>` and a
   blank line. Text only, new files as full new-file diffs.
2. **`NEON_TESTS.txt`**: the VM tests to run, one per line: `wayland-live`, `install-encrypted`,
   `live-graphical`, `live-session`, `live-rescue`, `helpers-no-fhs`, `wayland-greeter`,
   `wayland-session`, plus any new VM test.
3. **`NEON_REPORT.md`**: the files changed and each test added (its name and what it proves); the
   full `git diff Cargo.lock`; how each installer safety contract still holds; exactly what you
   ran from section 4, with each result; what you couldn't verify; candid risks.

Don't return the whole tree, and nothing from outside the repository.
