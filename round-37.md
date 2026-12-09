# WrOS, Neon round 37: run WrOS's checks yourself, then research a sway bug

The owner wants you to be a main worker on WrOS, and that needs your work to arrive tested. This
round has two parts. Part A sets up WrOS's real checks in your remote environment. Part B is
research for the lock screen. Do both. If Part A gets stuck, write down exactly where and why, and
still do Part B.

Read `CLAUDE.md` and `AGENTS.md` in the repo first (the help rule, how work is shared). Claude
coordinates and reviews; the owner decides anything about the product.

## Part A: WrOS's checks in your environment

1. **Describe the environment.** Run and report: `uname -a`, `cat /etc/os-release`, `nproc`,
   `free -g`, `df -h ~ /tmp`, `id`, whether `sudo -n true` works, whether `/dev/kvm` exists, and
   whether `curl -sI https://cache.nixos.org` and `curl -sI https://github.com` reach the internet.
2. **Install Nix.** If you are root or have passwordless sudo, use the official multi-user installer
   (`sh <(curl -L https://nixos.org/nix/install) --daemon --yes`) and add your user to
   `trusted-users`. Otherwise use single-user (`sh <(curl -L https://nixos.org/nix/install) --no-daemon --yes`).
   Then load it in your shell (`. ~/.nix-profile/etc/profile.d/nix.sh` or a new login shell) and
   report `nix --version`.
3. **Clone development and run the checks.** The check script is on this same branch:
   ```sh
   git clone --branch neon/prompts --single-branch https://github.com/j5cfk7qm49-web/WrOS.git neon-prompts
   git clone --branch development --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros
   cd wros && git log --oneline -1    # "rc36: four-step start screen (#194) (#213)" or newer
   bash ../neon-prompts/neon-check.sh . all
   ```
   `neon-check.sh` sets up the flake's pinned toolchain and two public read-only caches
   (cache.nixos.org and wros.cachix.org; no credentials). It runs, one at a time: `gates`
   (formatting, docs, syntax), `python` (the OS script tests), `rust` (fmt, clippy with
   `-D warnings`, and the Rust tests), `driven` (tests that drive the real app binary) and `app`
   (the app's end-to-end suite). Logs go to `wros/neon-checks/`. Development passes all of these on
   GitHub, so a failure here is about your environment: say which check, the last lines, and what
   you think is missing (disk, memory, sandbox, network).
4. **Report** per check: pass or fail, and the time taken. Also the free disk and memory after.

From now on, every round that changes code ends by running `neon-check.sh` on your clone (after
`git add` of any new files, because Nix only sees files git knows about) and includes the logs'
last lines in your report. Code that hasn't passed them isn't finished.

## Part B: why does sway leave a second display off while the session is locked?

**What we see.** WrOS's lock screen is its own `ext-session-lock-v1` client
(`crates/wros-wayland`, binary `wros-wayland-locker`). A NixOS VM test,
`nixos/tests/wayland-lock.nix` (the `wayland-lock-outputs` check), boots sway with two QEMU
virtio-gpu scanouts (Virtual-1 and Virtual-2), locks, then runs:

```
swaymsg 'output Virtual-2 disable'      # before locking
... lock ...
swaymsg 'output Virtual-2 enable'       # while locked
```

After `enable`, Virtual-2 stays dark: QEMU's screendump of that scanout shows its own "Display
output is not active" placeholder 7 seconds later, and `swaymsg -t get_outputs` on the previous run
had no `scale` for Virtual-2 (the key sway omits for an inactive output). The journal shows no sway
error. On NixOS 26.05, earlier runs got past this point (the second display came on, at 1024x768).
It fails since the move to NixOS 26.11 (sway 1.12, wlroots 0.20.2); check which sway and wlroots
versions NixOS 26.05 shipped and compare. Sway itself stays locked, and nothing leaks onto the display; the
problem is that WrOS promises to cover a newly connected display while locked, and this one never
comes on.

**What to find.** Search sway's and wlroots' release notes, commits, issues and merge requests
between those versions and sway 1.12 / wlroots 0.20.2, for changes to:
- enabling or modesetting an output while a session lock is active, or while the lock client
  hasn't yet given that output a lock surface;
- `output … enable` / `output … disable` handling, output configuration being applied lazily or
  deferred, or "output test" (`wlr_output_test`/`wlr_output_state`) refusing a mode;
- virtio-gpu or multi-scanout (`virtio_gpu`, QEMU `-device virtio-vga,max_outputs=2`) mode
  selection, preferred modes, or the 5120x2160 maximum QEMU advertises;
- session-lock behaviour for new outputs (sway's `sway/lock.c`, `session_lock_*`).

For each lead give the link, the exact change (commit hash or MR number), what it does, and why it
could or couldn't explain "enable while locked leaves the output off". Then say which lead is most
likely, and what to try in the test or in WrOS to confirm it (for example `swaymsg 'output Virtual-2
enable mode 1024x768'`, enabling before locking, or `swaymsg -t get_outputs` fields to compare).
Don't change WrOS code in this part: it's research for Codex, who fixes the lock.

## Return

`WrOS-Neon-result-r37.zip` offered as a download here, containing `NEON_REPORT.md` (Part A's
environment, install, per-check results and timings; Part B's leads and your best explanation) and
the `neon-checks/*.log` files from Part A. Paste the report in the chat as well.
