# WrOS rc34 Plymouth and Wayland Implementation Plan

> Approved decisions plan for rc34, revised for sway everywhere and themed swaylock (updated 2026-11-29).
> Work through the tasks in order. Every task stays behind a build flag or test
> configuration until Task 13 flips all defaults together and removes Cage. Each task
> names failing tests to write before implementing it.

**Goal:** Move every WrOS graphical screen (greeter, writing session, lock screen, live
session and live installer) to Wayland under stock nixpkgs **sway** using one shared
`wl_shm` Unifont presenter, replace tty8 locking in Wayland sessions with
`ext-session-lock-v1`, move installed boot progress and disk unlock to Plymouth, drop
Cage in Task 13, keep the permanent kernel-console TUI fallback at every stage, and land
#173, #177, #178, #184 (mock-ups) and #185.

**Architecture:** Installed boot uses Plymouth in systemd stage 1 with a supplemental
per-generation archive (`wros-firmware` + `wros-plymouth/palette.v1`). One workspace
crate (`crates/wros-wayland/`) renders `wros_graphics::Pixels` (Ratatui + Unifont) to
`wl_shm` and translates Wayland keyboard/pointer events for Grimoire, `wros-greeter` and
`wros-installer`, while themed `swaylock` from nixpkgs handles `ext-session-lock-v1`. Stock nixpkgs `sway`
runs as a locked-down kiosk on tty1 (greeter, then writer/live) and as an isolated
`_wros-installer` instance on tty7. Nothing switches on for writers until Task 13.

**Tech stack:** NixOS, systemd, GRUB, Plymouth, nixpkgs `sway` (`programs.sway` with
`extraPackages = [ pkgs.swaylock pkgs.swayidle ]`), Rust (Ratatui, `soft_ratatui`, Unifont, locked `wayland-client` /
`wayland-protocols 0.32.13` / `wayland-cursor` / `xkbcommon` / `calloop`), Python stdlib
for machine helpers and archive tooling, QEMU VM tests.

**Spec:** [rc34 design](../specs/2026-11-28-rc34-plymouth-wayland-design.md).
Decision numbers below refer to its *Decisions* section.

## Global Constraints

- **Nothing switches on for writers until Task 13.** Build Plymouth, greeter sway,
  kiosk writing sway, `ext-session-lock-v1` locking, and live/installer sway behind
  explicit Nix options or session flags (`wros.boot.plymouth.enable`,
  `wros.wayland.enable`, `WROS_SESSION=wayland`), exercised by dedicated VM tests in
  Tasks 1 through 12, then flip every default together and remove Cage in Task 13.
- **Permanent console fallback outranks everything.** `wros.unlock=text`,
  `wros.session=console`, the greeter's Console switcher, and automatic fallback on any
  sway failure must always reach a usable console TUI with unsaved work intact.
- **Preserve security invariants.** Keep `ext-session-lock-v1` fail-closed locking via
  `swaylock` (no credentials reaching Grimoire, PAM `swaylock` matching `vlock.pam` via
  `unix_chkpwd`, `swaylock -f` confirmed before suspend, tty8 `wros-lock` kept intact for
  console fallback), strict kiosk lock-down in
  sway, live installer contracts (fresh-target guards, locked `_wros-installer` UID,
  target-only cleanup, nonce-bound proof), and rc33 per-generation firmware + Go back.
- **Minimal diff in shared files.** Put new code in WrOS-owned crates, modules and
  scripts. Shared upstream Grimoire files receive small hooks only. Reuse the Wayland
  and XKB crates already locked in `Cargo.lock`; ask before adding new dependencies.
- **No machine-specific data in the signed Nix closure.** Every update-site file stays
  under 95 MB. Keep `boot.initrd.secrets == {}`.
- **Commands:** in this plan, `check.sh <mode>` and `vm.sh <name>` mean, from Git Bash,
  `MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc33-work/<script> <argument>`.
  Run serially with this checkout's pin.

## Review Focus

1. Verify the pinned nixpkgs (`0dc498bfe49b`) sway version, build options, and live
   protocol globals (`ext-session-lock-v1`, `wlr-gamma-control`, `wlr-screencopy`,
   `ext-idle-notify-v1`) before building on them.
2. Test both parts of the supplemental initrd archive independently and inside the kernel.
   A bad theme must keep usable firmware; failed firmware must never publish a theme-only
   file.
3. Verify kiosk lock-down in sway (zero default bindings, no bar, no `swaynag`, no
   XWayland, all Grimoire shortcuts passed through) and `ext-session-lock-v1` isolation
   with real rendered frames and input checks in VMs.
4. Audit every root-running helper (`wros-initrd-append`, `wros-lock`,
   `wros-install-session`, `wros-update-engine.py`, `wros-keyboard`) for symlink/TOCTOU
   safety, privilege separation (root never connects to a user's `$SWAYSOCK`), and
   fail-closed behavior.
5. Keep Plymouth shutdown/reboot units disabled in both stages and collect HP Stream 11
   hardware measurements (including sway RSS/PSS on 4 GB RAM) before publishing rc34.

---

### Task 1: Share the per-generation GRUB appender (firmware + palette)

**Files:** `nixos/modules/installed.nix`, `nixos/pkgs/helpers.nix`, new
`nixos/scripts/wros-initrd-append`, `os/scripts/wros-boot-settings`; extend
`os/tests/test_wros_firmware.py`, `os/tests/test_boot_settings.py`,
`nixos/tests/firmware-set.nix`, `thin-update.nix`, `update-goback.nix`. (Decision 6.)

**Interfaces:** `append-initrd-secrets <GRUB temp path>` calls
`wros-initrd-append build <toplevel> <GRUB temp path>`, which invokes
`wros-firmware initrd` into a sibling temp file, builds the 4-byte-aligned newc theme
tail (`wros-plymouth/` + `wros-plymouth/palette.v1`, <= 512 bytes, 6-digit RGB hex for
`accent`, `text`, `dim`, `border`, `warning`), appends it, and publishes atomically.
Root-only receipts on encrypted storage record per-generation firmware prefix length and
SHA-256. `wros-boot-settings` invokes `refresh-themes` to rewrite only the verified tail
of every retained, compatible generation under lock order: update transaction -> GRUB
writer (queue lock dropped first). Keep legacy `/boot/wros-boot/` copies and the 64 MiB
ESP reserve.

- [ ] Add failing Python tests `test_appender_packs_two_complete_disjoint_archives`,
  `test_invalid_theme_keeps_firmware`,
  `test_failed_firmware_reuses_only_a_verified_prefix`, and
  `test_refresh_replaces_only_the_palette_tail`. Assert member types/paths, byte-identical
  firmware, symlink/traversal rejection, low-ESP fallback to firmware-only, and re-run on
  concurrent save. Run `check.sh py` (expected red).
- [ ] Add failing VM coverage in `firmware-set` asserting GRUB's initrd load order,
  stage-1 firmware + palette presence, retained-generation refresh, and rc33 Go back
  compatibility. Run `vm.sh firmware-set` (expected red).
- [ ] Implement `wros-initrd-append`, wire `installed.nix` and `wros-boot-settings`, and
  verify lock ordering and receipt-guarded reuse.
- [ ] Run `check.sh py`, `vm.sh firmware-set`, `vm.sh thin-update`, `vm.sh update-goback`,
  `vm.sh helpers-no-fhs`. Expected green with unchanged main initrd hash after palette
  refresh.

---

### Task 2: Plymouth in the installed systemd initrd (behind flag)

**Files:** `nixos/modules/boot.nix`, new `nixos/modules/plymouth.nix` (option
`wros.boot.plymouth.enable`, default `false` until Task 13), new theme assets under
`nixos/plymouth/`; extend `os/tests/test_boot_unlock.py`,
`nixos/tests/boot-unlock-login.nix`, `unlock-waits.nix`, `start-frames.nix`. (Decision 2.)

**Interfaces:** Stage-1 setup mounts ESP read-only, validates
`/boot/wros-boot/{keyboard.json,boot-screen}` and `/wros-plymouth/palette.v1`,
materializes the runtime theme script from the shipped template with numeric colour
substitutions, and configures Plymouth's XKB/console layout from the 4-layout allowlist
before `systemd-cryptsetup` asks for the passphrase via Plymouth's ask-password agent.
`wros.unlock=text`, saved `boot-screen=text`, Esc, or any Plymouth/layout failure hands
tty1 to `systemd-ask-password-console`. Disable Plymouth shutdown/reboot units in both
stages. Keep the existing root infinite wait and LUKS options.

**Verify first:** inspect pinned nixpkgs `0dc498bfe49b`'s
`nixos/modules/system/boot/plymouth.nix` for stage-1 units, direct evdev vs console
keymap handling, and shutdown unit dependencies.

- [ ] Add failing Python tests `test_plymouth_plan_accepts_only_fixed_layouts_and_palette`
  and `test_text_choice_bypasses_plymouth_even_with_a_palette`. Add VM test variants (with
  `wros.boot.plymouth.enable = true`) entering layout-distinct characters for QWERTY,
  Colemak, Colemak-DH ANSI and Colemak-DH ISO, plus wrong-then-right retry, Esc to text,
  bad palette, and no credentials in logs. Run `check.sh py` and `vm.sh boot-unlock-login`
  (expected red).
- [ ] Implement `nixos/modules/plymouth.nix` and `nixos/plymouth/` assets; disable native
  `wros-boot unlock` and native splash units when `wros.boot.plymouth.enable = true`; mask
  Plymouth shutdown/reboot units; use bounded `plymouth-quit` before `greetd.service`.
- [ ] Run `check.sh py`, `vm.sh boot-unlock-login`, `vm.sh unlock-waits`,
  `vm.sh start-frames`, `vm.sh initrd-stable`. Expected green with Plymouth prompt frames
  visible and zero credential leaks.

---

### Task 3: Shared Wayland presenter crate (`wros-wayland`) and sway IPC keyboard layouts

**Files:** new `crates/wros-wayland/` (added to workspace `Cargo.toml` members, reusing
locked `wayland-client`, `wayland-protocols 0.32.13`, `wayland-cursor`, `xkbcommon`,
`calloop`, `wros-graphics`, `ratatui`), `os/scripts/wros-keyboard` (write
`/run/wros/sway-keyboard.conf` alongside `loadkeys`), `nixos/pkgs/rust-packages.nix`;
unit tests in `crates/wros-wayland/src/tests.rs` and `os/tests/test_keyboard.py`.
(Decisions 1, 5 and shared-presenter decision.)

**Interfaces:** `wros_wayland::Presenter` implements `ratatui::backend::Backend` over
`wros_graphics::Pixels`, manages a bounded 2-buffer `wl_shm` XRGB8888 pool per surface,
supports the `xdg_toplevel` surface role, handles `wl_output::scale`,
`wl_surface::frame` readiness hook, `wl_keyboard` (XKB + repeat + compose via
`WROS_PATH_X11_COMPOSE`), `wl_pointer` (scaled cell hit-testing + cursor shape), and
`drain_input()`. `wros-keyboard` writes `/run/wros/sway-keyboard.conf` (root-owned 0644)
on `boot`, `preview`, `confirm`, `cancel`, `rollback`, while keeping `loadkeys` for
console fallback; unprivileged clients apply live changes to their own `$SWAYSOCK` via
`swaymsg input type:keyboard ...` (root never connects to a user's sway socket).

**Verify first:** check the pinned nixpkgs `0dc498bfe49b` `pkgs.sway` version and confirm
headless sway exposes `ext_session_lock_manager_v1`, `zwlr_gamma_control_manager_v1`,
`zwlr_screencopy_manager_v1`, and `ext_idle_notifier_v1`, and confirm `programs.sway`
package options (e.g. `sway-unwrapped` without unwanted wrapper extras).

- [ ] Add failing Rust unit tests `wayland_shm_matches_unifont_pixels_and_cell_hits`,
  `wayland_buffers_wait_for_release`, `wayland_drops_input_on_focus_loss`,
  `wayland_compose_and_colemak_decode_events`,
  and Python tests
  in `test_keyboard.py` asserting `/run/wros/sway-keyboard.conf` updates on preview,
  confirm, cancel and rollback. Run `check.sh rust` and `check.sh py` (expected red).
- [ ] Implement `crates/wros-wayland/` and update `os/scripts/wros-keyboard`.
- [ ] Run `check.sh rust`, `check.sh py`, `check.sh gates`, `vm.sh keyboard-preview`.
  Expected green with zero clippy warnings and zero new external Cargo dependencies.

---

### Task 4: Greeter on `wros-wayland` under minimal sway, kiosk base config, and Plymouth hand-off (behind flag)

**Files:** `crates/wros-greeter/Cargo.toml`, `crates/wros-greeter/src/main.rs`,
`crates/wros-greeter/src/keyboard.rs`, new `nixos/scripts/wros-greeter-session`,
new `nixos/modules/sway.nix` (option `wros.wayland.enable`, default `false` until Task 13;
read-only `/etc/wros/sway-base.conf` and `/etc/wros/sway-greeter.conf`),
`nixos/modules/session.nix`, `nixos/modules/boot.nix`, `nixos/pkgs/helpers.nix`,
`nixos/pkgs/paths.nix`; extend `nixos/tests/boot-seams.nix`, `start-frames.nix`, and add
new `nixos/tests/wayland-greeter.nix` in `flake.nix`. (Decisions 1, 2, 3.)

**Interfaces:** `sway-base.conf` establishes WrOS's kiosk lock-down (no
`include /etc/sway/config`, zero default bindings, no bar, `swaynag_command false`,
`xwayland disable`, `default_border none`, `floating_modifier none`,
`focus_follows_mouse no`, `include /run/wros/sway-keyboard.conf`). Behind
`wros.wayland.enable`, `greetd` runs `wros-greeter-session` as `_greetd` on tty1, starting
`sway --config /etc/wros/sway-greeter.conf` (`exec "wros-greeter; swaymsg exit"`).
`wros-greeter` uses `wros_wayland::Presenter` when `WAYLAND_DISPLAY` is set (applying
live preview via `swaymsg` against `$SWAYSOCK`) and falls back to console crossterm when
not. Bounded `plymouth-quit` / `plymouth-quit-wait` runs `Before=greetd.service`.

- [ ] Add failing VM test `wayland-greeter` asserting Plymouth -> greeter sway hand-off,
  real rendered login frame, default sway bindings (`Mod4+Return`, `Mod4+d`,
  `Mod4+Shift+q`, `Mod4+Shift+c`) are gone (`swaymsg -t get_binding_modes` / real key
  presses), Colemak live preview + 15-second revert via sway IPC, Console session
  switcher, and power actions (no Plymouth shutdown). Extend `boot-seams` for Plymouth
  release bounds. Run `vm.sh wayland-greeter` and `vm.sh boot-seams` (expected red).
- [ ] Implement `nixos/modules/sway.nix`, `wros-greeter-session`, `wros-greeter`
  `wros-wayland` wiring, and bounded Plymouth release in `session.nix` / `boot.nix`.
- [ ] Run `check.sh rust`, `check.sh py`, `vm.sh wayland-greeter`, `vm.sh boot-seams`,
  `vm.sh start-frames`, `vm.sh boot-unlock-login`, `vm.sh helpers-no-fhs`. Expected green.

---

### Task 5: Kiosk writing session (Grimoire) under sway (behind flag)

**Files:** `Cargo.toml` (feature/dep for `wros-wayland`), `src/display.rs`,
`src/display/backend.rs`, `src/session.rs`, `nixos/modules/sway.nix`
(`/etc/wros/sway-writing.conf`), `os/scripts/wros-session`,
`nixos/pkgs/{rust-packages,paths,helpers}.nix`; extend
`os/tests/test_session_launcher.py`, `tests/driven.rs`, and add
`nixos/tests/wayland-session.nix` in `flake.nix`. (Decisions 1, 4, 5.)

**Interfaces:** `WROS_SESSION=wayland` selects `Backend::Wayland(Box<wros_wayland::Presenter>)`
in `src/display/backend.rs`. `wros-session` supports `"backend": "wayland"` (plus
developer diagnostics `"drm-native"`, `"foot"`, `"wgpu"`), runs
`wros-display prepare-compositor`, launches `sway --config /etc/wros/sway-writing.conf`
(which execs Grimoire fullscreen and exits sway cleanly when Grimoire exits), and arms
`WROS_READY_FILE` and update probation (`wros-update-healthy ready`) only after the first
`wl_surface::frame` callback. On Wayland disconnect mid-session, Grimoire flushes its
recovery file before exiting.

- [ ] Add failing launcher tests in `test_session_launcher.py` (`wayland` selection,
  diagnostic `drm-native`/`foot`/`wgpu` selection, `WROS_READY_FILE` check) and failing
  VM test `wayland-session` asserting real Unifont frame, default sway bindings absent,
  `Super`, `Super+1..4`, `Esc` and `F10` reaching Grimoire, Colemak + compose typing, live
  layout preview/revert via sway IPC, pointer click/scroll, resize/scale, and media keys
  without duplicates. Run `check.sh py`, `check.sh rust`, `vm.sh wayland-session`
  (expected red).
- [ ] Implement `Backend::Wayland`, `/etc/wros/sway-writing.conf`, `wros-session` sway
  launch + `drm-native`, and recovery flush on Wayland disconnect.
- [ ] Run `check.sh rust`, `check.sh py`, `vm.sh rust-driven-suite`,
  `vm.sh wayland-session`, `vm.sh media-keys`. Expected green.

---

### Task 6: Lock screen with themed `swaylock` (`ext-session-lock-v1`, behind flag)

**Files:** `crates/wros-shell/src/swaylock_theme.rs` (new config + per-theme PNG
generator), `nixos/modules/sway.nix` (`programs.sway.extraPackages = [ pkgs.swaylock pkgs.swayidle ]`),
`nixos/modules/guards.nix` (`environment.etc."pam.d/swaylock"` matching `os/config/vlock.pam`),
new `nixos/scripts/wros-session-lock`, `src/console_lock.rs`, `os/scripts/wros-lock`
(keep tty8 console locker intact), `nixos/pkgs/helpers.nix`, `nixos/pkgs/paths.nix`; add
unit tests in `crates/wros-shell/` and `nixos/tests/wayland-lock.nix` in `flake.nix`.
(Decision 1.)

**Interfaces:** `crates/wros-shell` generates `~/.local/state/wros/swaylock/config` and
`bg.png` from the active WrOS theme (Unifont, layout indicator, mapped ring/inside/line/
text/highlight/wrong/verifying/caps-lock colours, ready for future rc37 day themes and
future local swaylock patches). `wros-session-lock` supervises `swaylock --config ...`:
on crash or kill, sway holds every output locked and blank while the supervisor restarts
`swaylock` up to 3 times; after 3 consecutive failures it exits sway cleanly to `greetd`
(never unlocking). PAM `swaylock` verifies the writer's password through `unix_chkpwd`.

- [ ] Add failing Rust unit tests in `crates/wros-shell/` asserting the colour mapping,
  Unifont/layout options, and valid PNG generation for dark and light palettes, plus
  failing VM test `wayland-lock` asserting themed `swaylock` surface on all outputs,
  keyboard/pointer input cannot reach Grimoire while locked, wrong then right password,
  killed `swaylock` keeps session locked and restarts cleanly, 3 consecutive crashes exit
  sway cleanly without unlocking, and a second monitor is locked. Run `check.sh rust` and
  `vm.sh wayland-lock` (expected red).
- [ ] Implement the `swaylock` theme/PNG generator in `crates/wros-shell/`, add
  `/etc/pam.d/swaylock`, wire `programs.sway.extraPackages = [ pkgs.swaylock pkgs.swayidle ]`,
  implement `wros-session-lock`, and wire Grimoire's Wayland lock call in
  `src/console_lock.rs`.
- [ ] Run `check.sh rust`, `check.sh py`, `vm.sh wayland-lock`, `vm.sh console-lock`,
  `vm.sh console-lock-text`, `vm.sh console-lock-vlock`, `vm.sh helpers-no-fhs`. Expected
  green.

---

### Task 7: Sleep, idle (`swayidle`), resume, restart and shut down with sway

**Files:** `nixos/scripts/wros-session-lock`, `os/scripts/wros-lock` (`assert-suspend`
accepting confirmed `swaylock` inside active sway alongside tty8 console lock),
`nixos/modules/sway.nix` (`swayidle` wiring with `before-sleep 'swaylock -f ...'`),
`nixos/modules/guards.nix`; extend `nixos/tests/wayland-lock.nix`,
`nixos/tests/boot-seams.nix`. (Decision 1.)

**Interfaces:** Logind keeps `os/config/60-wros-power-guard.conf` (lid/power/idle ignored
by logind). Before sleep, Grimoire saves and invokes `wros-session-lock --suspend`, which
runs `swaylock -f --config ...` (returning only once `ext-session-lock-v1` is locked on
every output) before calling `systemctl suspend`. `wros-lock assert-suspend` accepts
either the console tty8 lock proof or a verified active `swaylock` in the packaged sway
session on tty1. `swayidle` runs inside the writing sway session for `before-sleep`, idle
dim / screen-off (`output * power off`/`on`), and idle lock without altering existing
sleep thresholds.

- [ ] Add failing tests in `wayland-lock` asserting `swaylock -f` confirms lock before
  suspend (`assert-suspend` passes, missing `swaylock` refuses suspend), session stays
  locked after wake, and `swayidle` screen-off/lock fires cleanly. Extend `boot-seams` for
  clean restart/shutdown without Plymouth. Run `vm.sh wayland-lock` and `vm.sh boot-seams`
  (expected red).
- [ ] Implement `swaylock -f` suspend flow in `wros-session-lock`, `assert-suspend`
  `swaylock` branch in `os/scripts/wros-lock`, and `swayidle` config.
- [ ] Run `check.sh py`, `vm.sh wayland-lock`, `vm.sh console-lock`, `vm.sh boot-seams`.
  Expected green.

---

### Task 8: Console-TUI fallback at every stage

**Files:** `os/scripts/wros-session`, `nixos/scripts/wros-greeter-session`,
`nixos/scripts/wros-session-lock`, `nixos/scripts/wros-install-session`, `src/display.rs`;
extend `os/tests/test_session_launcher.py`, `nixos/tests/wayland-greeter.nix`,
`nixos/tests/wayland-session.nix`, `nixos/tests/wayland-lock.nix`. (Decision 3 and
anti-goal.)

**Interfaces:** Every sway launcher detects startup failure before first frame and resets
VT state (`KD_TEXT`, `K_UNICODE`) before launching its console fallback: greeter sway ->
console `wros-greeter`; writing sway -> console Grimoire (`FAILED_ONCE` / `FAILED_TWICE`,
2-failure latch); mid-session writing sway crash -> flush recovery and return to `greetd`
(never launch a second editor); repeated lock-client failure -> clean sway exit to
`greetd` / console login; tty7 installer sway failure -> console `wros-installer`.

- [ ] Add failing tests for forced sway startup failure at every stage: greeter fallback
  in `wayland-greeter`, 1st + 2nd writer fallback and mid-session crash recovery flush in
  `wayland-session` and `test_session_launcher.py`, and repeated lock-client crash exiting
  to login in `wayland-lock`. Run `check.sh py`, `vm.sh wayland-greeter`,
  `vm.sh wayland-session`, `vm.sh wayland-lock` (expected red).
- [ ] Implement bounded startup timeouts, VT reset, and fallback paths across all
  launchers.
- [ ] Run `check.sh py`, `vm.sh wayland-greeter`, `vm.sh wayland-session`,
  `vm.sh wayland-lock`, `vm.sh recovery-menu`. Expected green with zero black screens or
  hung boots.

---

### Task 9: Live ISO session and tty7 installer under sway (behind flag)

**Files:** `nixos/modules/live.nix`, `nixos/modules/sway.nix`
(`/etc/wros/sway-installer.conf`), `nixos/scripts/wros-live-session`,
`nixos/scripts/wros-install-session`, `crates/wros-installer/Cargo.toml`,
`crates/wros-installer/src/main.rs`, `os/scripts/wros-session`, Grimoire installer caller;
extend `os/tests/test_nixos_installer.py`, `nixos/tests/live-graphical.nix`,
`nixos/tests/live-session.nix`, `nixos/tests/install-encrypted.nix`. (Decision 1.)

**Interfaces:** Remove the `self.live()` Wayland bypass in `wros-session` when
`wros.wayland.enable` is on so `wros-live` runs kiosk sway + Grimoire on tty1. Update
`wros-install-session` `session_allowed()` and `validate_caller()` to accept
`Type=wayland` with packaged `sway` ancestor in the active tty1 session. Launch
`wros-installer` inside its own minimal sway on tty7 as locked user `_wros-installer`
using `seatd` (restricted to a dedicated group, or transient tty7 seat), passing the
debconf protocol over a private `0700`/`0600` Unix socket owned by `_wros-installer` with
`SO_PEERCRED` verification (avoiding fragile raw fd inheritance across sway `exec`), with
automatic fallback to console `wros-installer` on `/dev/tty7` if tty7 sway fails. Preserve
`wros-live-rescue` text specialisation and all installer storage/proof guards.

**Verify first:** check Grimoire's exact Rust call site for `pkexec wros-install-session`
to confirm `/dev/tty1` is opened on fds 0..2 under Wayland (as `src/console_lock.rs:165`
does), and verify `seatd` vs logind seat acquisition for `_wros-installer` on tty7.

- [ ] Add failing Python tests in `test_nixos_installer.py` (`Type=wayland` accepted only
  with packaged `sway` ancestor; `SO_PEERCRED` socket rejects wrong UID) and extend
  `live-graphical` and `install-encrypted` to assert live session + installer render under
  sway and complete an encrypted install. Run `check.sh py`, `vm.sh live-graphical`,
  `vm.sh install-encrypted` (expected red).
- [ ] Implement `wros-installer` `wros-wayland` + `--frontend-socket` support,
  `wros-install-session` Wayland caller check + tty7 sway launch, and `wros-live-session`
  greeter wrapper.
- [ ] Run `check.sh rust`, `check.sh py`, `vm.sh live-graphical`, `vm.sh live-session`,
  `vm.sh live-rescue`, `vm.sh install-encrypted`, `vm.sh helpers-no-fhs`. Expected green.

---

### Task 10: Trial and integrate `sunsetr` (#173) and opt-in `wluma` (#177)

**Files:** `nixos/pkgs/{default,paths,helpers}.nix`, `os/scripts/wros-session`, new
unprivileged night-light helper + timezone-to-coordinates data,
`crates/wros-sys/src/display.rs`, `src/app/shell/display.rs`, display Settings page;
extend `os/tests/test_display_manager.py`, `test_session_launcher.py`,
`src/shell_ui_tests.rs`, `nixos/tests/wayland-session.nix`, `nixos/tests/wayland-lock.nix`.
(Decision 7.)

**Interfaces:** Run `sunsetr` unprivileged inside the writer's sway session via sway's
`wlr-gamma-control` (per output, so warmth carries onto the `ext-session-lock-v1` lock
screen too). Settings store on/off, *Day temperature* (neutral on fresh installs) and
*Night temperature*; equal warm values stay warm all day; upgraded rc33 warmth migrates to
constant warmth. Offline solar schedule uses `/etc/localtime` + packaged coordinates table
with fixed-hours fallback and visible notice. Preserve 15-second preview/Keep/revert (even
if Grimoire exits) and reapply on resume/hotplug. Trial `wluma 4.10.0` with sway's
`wlr-screencopy` and/or local ambient sensor; keep `wluma` off by default, pause/stop on
manual `brightnessctl` changes, and require separate opt-in consent before any webcam is
opened.

- [ ] Add failing tests `test_equal_temperatures_stay_warm_all_day`,
  `test_a_saved_warmth_setting_migrates_to_constant_warmth`,
  `test_timezone_schedule_handles_dst_and_missing_zone`,
  `test_preview_reverts_without_the_editor`,
  `test_resume_and_hotplug_reapply_without_a_second_gamma_owner`, and fake `wluma` tests
  asserting no default capture/webcam open and no manual-brightness conflict. Run
  `check.sh rust` and `check.sh py` (expected red).
- [ ] Trial pinned `sunsetr 0.12.2` and `wluma 4.10.0` under stock sway on the Stream 11;
  wire verified config/IPC and Settings controls.
- [ ] Run `check.sh rust`, `check.sh py`, `vm.sh wayland-session`, `vm.sh wayland-lock`.
  Expected green.

---

### Task 11: Read firmware sticks without kernel filesystem mounts (#185)

**Files:** `nixos/scripts/wros-update-engine.py` (`import_stick_firmware` at line 2203),
`nixos/pkgs/helpers.nix`; extend `os/tests/test_nixos_update.py`,
`nixos/tests/firmware-set.nix`, and add `nixos/tests/firmware-stick-mountless.nix` in
`flake.nix`.

**Interfaces:** Replace kernel `mount` of untrusted USB media in `import_stick_firmware`
with a bounded userspace reader (reading FAT32/ISO9660/squashfs from read-only block
devices via unprivileged/sandboxed userspace tooling, enforcing exact store-path match,
NAR SHA-256 and size against the running system's `wros-firmware.json`, refusing symlinks
and traversal).

**Verify first:** check which userspace archive/filesystem tools are already in the
installed closure vs their closure/delta size impact.

- [ ] Add failing Python tests in `test_nixos_update.py` proving `import_stick_firmware`
  never invokes `mount`, reads a valid firmware package from an unmounted stick image,
  and refuses mismatched hashes or symlinked entries. Add VM test
  `firmware-stick-mountless`. Run `check.sh py` and `vm.sh firmware-stick-mountless`
  (expected red).
- [ ] Implement the mountless userspace reader in `import_stick_firmware` and package its
  store-pinned tool in `helpers.nix`.
- [ ] Run `check.sh py`, `vm.sh firmware-stick-mountless`, `vm.sh firmware-set`,
  `vm.sh helpers-no-fhs`. Expected green.

---

### Task 12: #184 clickable bar mock-ups and #178 start-up continuity

**Files:** mock-up images under `docs/superpowers/mockups/184-bar-indicators/` (no app UI
code for #184 until owner approves), `nixos/plymouth/`, `crates/wros-greeter/src/form.rs`,
WrOS welcome surface; extend `nixos/tests/boot-seams.nix` and `start-frames.nix`.

**Interfaces:**
- **#184:** Produce static mock-up images (80x24 and 120x35, graphical Unifont and
  console) showing clickable visual cues for Wi-Fi, sound, battery and clock on `InfoBar`
  (`src/app/overlays/bar/info.rs`) for owner sign-off. Zero app code changes in this task.
- **#178:** Share one WrOS welcome mark and palette across Plymouth, `wros-greeter`, and
  the first page/welcome screen where space permits, using WrOS's own artwork and fixed
  milestone text (`Unlock the disk`, `Opening the disk`, `Starting WrOS`,
  `Opening sign-in`). Returning writers still open directly into their project.

- [ ] Generate #184 mock-up images and verify them visually at 80x24 and 120x35.
- [ ] Add failing frame assertions in `boot-seams` and `start-frames` for the fixed
  milestone copy and consistent WrOS mark across Plymouth and greeter. Run
  `vm.sh boot-seams` and `vm.sh start-frames` (expected red).
- [ ] Implement #178 artwork and milestone copy; re-run `vm.sh boot-seams`,
  `vm.sh start-frames`, `check.sh rust`. Expected green.

---

### Task 13: Switch every default together, remove Cage and graphical wros-lock-screen, update help/docs, and qualify rc34

**Files:** `nixos/modules/{installed,live,boot,plymouth,sway,session}.nix`,
`os/scripts/wros-session`, remove `os/vendor/cage/` and `nixos/pkgs/cage.nix` (and
`wros-cage` references in `flake.nix`, `nixos/pkgs/{default,helpers,paths,app-tests}.nix`
and `os/scripts/wros-lock`), `assets/help/{01-getting-started,23-settings,28-wros}.md`
(and every topic mentioning old boot/login/display/lock wording), `docs/NIXOS_UPDATES.md`,
`docs/HARDWARE_CHECKLIST.md`, `CHANGELOG.md`, `README.md`; extend
`os/tests/test_session_launcher.py`. (Decisions 1 through 7.)

**Interfaces:** Flip `wros.boot.plymouth.enable = true` and `wros.wayland.enable = true`
as the installed and live defaults. Map absent and legacy stock `"backend": "drm"` in
`~/.config/wros/session.json` to Wayland while keeping explicit `"console"` and developer
diagnostics `"drm-native"`, `"foot"`, `"wgpu"` intact. Remove Cage completely and retire `wros-lock-screen` + the graphical tty8 lock path
once nothing uses them (keeping the console-TUI fallback's tty8 lock intact).

- [ ] Add failing default-selection tests in `test_session_launcher.py` (fresh install ->
  Wayland, upgraded legacy `drm` -> Wayland, explicit `console` -> console, explicit
  `drm-native` / `foot` / `wgpu` -> respective diagnostic backend). Run `check.sh py`
  (expected red).
- [ ] Flip all defaults together and remove `os/vendor/cage/` and `nixos/pkgs/cage.nix`
  (plus any Cage-only tests in `os/tests/`). Search `assets/help/` for old native-DRM /
  boot-splash / display-warmth / lock wording and update every affected topic in the same
  change (following `CLAUDE.md` house style: casual, warm, plain, short sentences, no em
  dashes, `›` for menu paths). Update `CHANGELOG.md` and docs.
- [ ] Run full qualification: `check.sh gates`, `check.sh py`, `check.sh rust`,
  `vm.sh app-suite`, `vm.sh rust-driven-suite`, `vm.sh firmware-table`,
  `vm.sh firmware-lists-current`, `vm.sh firmware-sets`, `vm.sh helpers-no-fhs`,
  `vm.sh initrd-stable`, `vm.sh no-source-in-closure`, and every VM test listed in the
  design's *Qualification* section (`boot-unlock-login`, `unlock-waits`, `boot-seams`,
  `start-frames`, `keyboard-preview`, `console-lock`, `console-lock-text`,
  `console-lock-vlock`, `live-graphical`, `live-session`, `live-rescue`,
  `install-encrypted`, `media-keys`, `recovery-menu`, `firmware-set`, `thin-update`,
  `update-goback`, `update-apply-fails`, `wayland-session`, `wayland-greeter`,
  `wayland-lock`, `firmware-stick-mountless`). Expected all green.
- [ ] Run the hands-on HP Stream 11 checklist from the design doc and record measurements
  (boot seams, sway RSS/PSS on 4 GB RAM, key-to-panel latency, lid suspend/resume,
  hotplug, gamma on desktop and lock screen, fallback, update/Go back) before publishing
  rc34.

## Outside this plan

Publishing or signing the rc34 release, implementing #184 UI changes before owner
mock-up approval, removing native DRM / Foot / wgpu before the rc35 review, per-theme
day variants, GPU/PDF page rendering, and multi-window/layer-shell roadmap features.
