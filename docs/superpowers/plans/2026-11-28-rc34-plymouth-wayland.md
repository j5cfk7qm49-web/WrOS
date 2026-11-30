# WrOS rc34 Plymouth and Wayland Implementation Plan

> Approved decisions plan for rc34 (updated 2026-11-29). Work through the tasks in order.
> Every task stays behind a build flag or test configuration until Task 13 flips all
> defaults together. Each task names failing tests to write before implementing it.

**Goal:** Move every WrOS graphical screen (greeter, writing session, lock screen, live
session and live installer) to Wayland under Cage using one shared `wl_shm` Unifont
presenter, move installed boot progress and disk unlock to Plymouth, keep the permanent
kernel-console TUI fallback at every stage, and land #173, #177, #178, #184 (mock-ups)
and #185.

**Architecture:** Installed boot uses Plymouth in systemd stage 1 with a supplemental
per-generation archive (`wros-firmware` + `wros-plymouth/palette.v1`). One workspace
crate (`crates/wros-wayland/`) renders `wros_graphics::Pixels` (Ratatui + Unifont) to
`wl_shm` and translates Wayland keyboard/pointer events for Grimoire, `wros-greeter`,
`wros-lock-screen` and `wros-installer`. Dedicated Cage instances own tty1 (greeter, then
writer), tty8 (lock screen, without `-s`), and tty7 (live installer). Nothing switches on
for writers until Task 13.

**Tech stack:** NixOS, systemd, GRUB, Plymouth, packaged Cage (`os/vendor/cage/`) and
wlroots 0.18, Rust (Ratatui, `soft_ratatui`, Unifont, locked `wayland-client` /
`wayland-protocols` / `xkbcommon` / `calloop`), Python stdlib for machine helpers and
archive tooling, QEMU VM tests.

**Spec:** [rc34 design](../specs/2026-11-28-rc34-plymouth-wayland-design.md).
Decision numbers below refer to its *Decisions* section.

## Global Constraints

- **Nothing switches on for writers until Task 13.** Build Plymouth, greeter Cage,
  session Cage, lock Cage and live/installer Cage behind explicit Nix options or
  session flags (`wros.boot.plymouth`, `wros.wayland.enable`, `WROS_SESSION=wayland`),
  exercised by dedicated VM tests in Tasks 1 through 12, then flip every default
  together in Task 13.
- **Permanent console fallback outranks everything.** `wros.unlock=text`,
  `wros.session=console`, the greeter's Console switcher, and automatic fallback on any
  Wayland failure must always reach a usable console TUI with unsaved work intact.
- **Preserve security invariants.** Keep the tty8 VT lock model (authenticated hand-off,
  PAM `vlock`, fail-closed termination, no Cage as root), live installer contracts
  (fresh-target guards, locked `_wros-installer` UID, target-only cleanup, nonce-bound
  proof), and rc33 per-generation firmware + Go back contracts.
- **Minimal diff in shared files.** Put new code in WrOS-owned crates, modules and
  scripts. Shared upstream Grimoire files receive small hooks only. Reuse the Wayland
  and XKB crates already locked in `Cargo.lock`; ask before adding new dependencies.
- **No machine-specific data in the signed Nix closure.** Every update-site file stays
  under 95 MB. Keep `boot.initrd.secrets == {}`.
- **Commands:** in this plan, `check.sh <mode>` and `vm.sh <name>` mean, from Git Bash,
  `MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc33-work/<script> <argument>`.
  Run serially with this checkout's pin.

## Review Focus

1. Test both parts of the supplemental initrd archive independently and inside the kernel.
   A bad theme must keep usable firmware; failed firmware must never publish a theme-only
   file.
2. Verify DRM master and VT ownership at every hand-off (Plymouth -> greeter Cage ->
   writing Cage <-> tty8 lock Cage, and live Cage <-> tty7 installer Cage), with real
   rendered frames and input checks in VMs.
3. Audit every root-running helper (`wros-initrd-append`, `wros-lock`,
   `wros-install-session`, `wros-update-engine.py`, `wros-keyboard`) for symlink/TOCTOU
   safety, privilege separation (never run Cage as root), and fail-closed behavior.
4. Keep Plymouth shutdown/reboot units disabled in both stages.
5. Collect HP Stream 11 hardware measurements before publishing rc34.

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

### Task 3: Shared Wayland presenter crate and Cage live-keymap reload

**Files:** new `crates/wros-wayland/` (added to workspace `Cargo.toml` members, reusing
locked `wayland-client`, `wayland-protocols`, `wayland-cursor`, `xkbcommon`, `calloop`,
`wros-graphics`, `ratatui`), `os/vendor/cage/seat.c` (keymap reload from
`/run/wros/keyboard-active`), `os/scripts/wros-keyboard` (write `/run/wros/keyboard-active`
and signal Cage alongside `loadkeys`), `nixos/pkgs/cage.nix`, `nixos/pkgs/rust-packages.nix`;
unit tests in `crates/wros-wayland/src/tests.rs` and `os/tests/test_keyboard.py`.
(Decisions 1, 5 and shared-presenter decision.)

**Interfaces:** `wros_wayland::Presenter` implements `ratatui::backend::Backend` over
`wros_graphics::Pixels`, manages a 2-buffer `wl_shm` XRGB8888 pool, handles
`xdg_toplevel::configure`, `wl_output::scale`, `wl_surface::frame` callbacks, first-frame
readiness hook, `wl_keyboard` (XKB + repeat + compose via `WROS_PATH_X11_COMPOSE`),
`wl_pointer` (scaled cell hit-testing + cursor shape), and `suspend()` /
`service_locked()` / `resume()` / `drain_input()`. `wros-keyboard` writes
`/run/wros/keyboard-active` (root-owned 0644) on `boot`, `preview`, `confirm`, `cancel`,
`rollback`; patched Cage reloads the XKB keymap on every keyboard group.

- [ ] Add failing Rust unit tests `wayland_shm_matches_unifont_pixels_and_cell_hits`,
  `wayland_buffers_wait_for_release`, `wayland_drops_input_on_focus_loss`,
  `wayland_compose_and_colemak_decode_events`, and Python tests in `test_keyboard.py`
  asserting `/run/wros/keyboard-active` updates on preview, confirm, cancel and rollback.
  Run `check.sh rust` and `check.sh py` (expected red).
- [ ] Implement `crates/wros-wayland/` and the minimal Cage keymap-reload patch in
  `os/vendor/cage/seat.c` + `os/scripts/wros-keyboard`.
- [ ] Run `check.sh rust`, `check.sh py`, `check.sh gates`, `vm.sh keyboard-preview`.
  Expected green with zero clippy warnings and zero new external Cargo dependencies.

---

### Task 4: Greeter on `wros-wayland` under Cage and Plymouth hand-off (behind flag)

**Files:** `crates/wros-greeter/Cargo.toml`, `crates/wros-greeter/src/main.rs`,
`crates/wros-greeter/src/keyboard.rs`, new `nixos/scripts/wros-greeter-session`,
`nixos/modules/session.nix`, `nixos/modules/boot.nix`, `nixos/pkgs/helpers.nix`,
`nixos/pkgs/paths.nix`; extend `nixos/tests/boot-seams.nix`, `start-frames.nix`, and add
new `nixos/tests/wayland-greeter.nix` in `flake.nix`. (Decisions 1, 2, 3.)

**Interfaces:** Behind `wros.wayland.enable` (default `false` until Task 13), `greetd`
runs `wros-greeter-session` as `_greetd` on tty1. The wrapper sets `XKB_DEFAULT_*` from
`/etc/wros/keyboard.json`, runs `cage -- wros-greeter` with a ready-file check, and falls
back to console `wros-greeter` if Cage fails before its first frame. `wros-greeter` uses
`wros_wayland::Presenter` when `WAYLAND_DISPLAY` is set and plain console crossterm when
not; `form.rs`, `transport.rs` and `power.rs` stay unchanged. One bounded
`plymouth-quit` / `plymouth-quit-wait` release point runs `Before=greetd.service`,
retiring `wros-splash-handover` when Plymouth is active.

- [ ] Add failing VM test `wayland-greeter` asserting Plymouth -> greeter Cage hand-off,
  real rendered login frame, Colemak live preview + 15-second revert under Cage, Console
  session switcher, and power actions (with no Plymouth shutdown screen). Extend
  `boot-seams` for Plymouth release bounds. Run `vm.sh wayland-greeter` and
  `vm.sh boot-seams` (expected red).
- [ ] Wire `wros-greeter` onto `wros-wayland`, implement `wros-greeter-session` and
  bounded Plymouth release in `session.nix` / `boot.nix`.
- [ ] Run `check.sh rust`, `check.sh py`, `vm.sh wayland-greeter`, `vm.sh boot-seams`,
  `vm.sh start-frames`, `vm.sh boot-unlock-login`, `vm.sh helpers-no-fhs`. Expected green.

---

### Task 5: Writing session (Grimoire) on `wros-wayland` under Cage (behind flag)

**Files:** `Cargo.toml` (feature/dep for `wros-wayland`), `src/display.rs`,
`src/display/backend.rs`, `src/session.rs`, `os/scripts/wros-session`,
`nixos/pkgs/{rust-packages,paths,helpers}.nix`; extend
`os/tests/test_session_launcher.py`, `tests/driven.rs`, and add
`nixos/tests/wayland-session.nix` in `flake.nix`. (Decisions 1, 4, 5.)

**Interfaces:** `WROS_SESSION=wayland` selects `Backend::Wayland(Box<wros_wayland::Presenter>)`
in `src/display/backend.rs`. `wros-session` supports `"backend": "wayland"` (plus
diagnostic `"drm-native"`, `"foot"`, `"wgpu"`), sets `XKB_DEFAULT_*`, runs
`wros-display prepare-compositor`, launches `cage -s -- grimoire`, and arms
`WROS_READY_FILE` and update probation (`wros-update-healthy ready`) only after the first
`wl_surface::frame` callback. On Wayland disconnect mid-session, Grimoire flushes its
recovery file before exiting.

- [ ] Add failing launcher tests in `test_session_launcher.py` (`wayland` selection,
  diagnostic `drm-native`/`foot`/`wgpu` selection, `WROS_READY_FILE` check) and failing
  VM test `wayland-session` asserting real Unifont frame, Colemak + compose typing,
  pointer click/scroll, resize/scale, and media keys without duplicates. Run `check.sh py`,
  `check.sh rust`, `vm.sh wayland-session` (expected red).
- [ ] Implement `Backend::Wayland` in `src/display/`, wire `wros-session` for
  `WROS_SESSION=wayland` and `drm-native`, and add recovery flush on Wayland disconnect.
- [ ] Run `check.sh rust`, `check.sh py`, `vm.sh rust-driven-suite`,
  `vm.sh wayland-session`, `vm.sh media-keys`. Expected green.

---

### Task 6: Lock screen (`wros-lock-screen`) in a dedicated tty8 Cage (behind flag)

**Files:** `crates/wros-greeter/src/bin/wros-lock-screen/main.rs`, `os/scripts/wros-lock`,
`nixos/modules/guards.nix`, `nixos/pkgs/helpers.nix`; extend `os/tests/test_console_lock.py`
(or `test_lock_helper.py` if present) and add `nixos/tests/wayland-lock.nix` in `flake.nix`.
(Decision 1.)

**Interfaces:** Behind `wros.wayland.enable` (or `/etc/wros/locker` mode), `wros-lock`
keeps its tty1 caller verification (`trusted_compositor`, active tty1, `/dev/tty1` on
fds 0..2), disables SysRq, creates root-only `/run/wros-lock/unlocked`, and launches an
unprivileged tty8 Cage **without `-s`** (blocking Ctrl+Alt+F1..F12) inside a dedicated
seatd/logind session for tty8. `wros-lock-screen` receives its pre-opened `PROOF` fd
(opened by root worker, never accessible to other writer processes, `PR_SET_DUMPABLE=0`),
draws via `wros_wayland::Presenter`, authenticates via PAM `vlock`, writes `unlocked\n`
only on PAM success, and exits 0. Cage never runs as root. Any other exit fails closed
and terminates the writing session.

- [ ] Add failing VM test `wayland-lock` covering normal lock/unlock, wrong then right
  password, Ctrl+Alt+F1 blocked while locked, killed `wros-lock-screen`, killed tty8 Cage,
  missing proof, stale-key flush on return to tty1, and a second monitor. Run
  `vm.sh wayland-lock` (expected red).
- [ ] Implement unprivileged tty8 Cage launch in `os/scripts/wros-lock`, wire
  `wros-lock-screen` onto `wros_wayland::Presenter` with inherited `PROOF` fd, and update
  `locker_ready()` to verify tty8 active + Cage without `-s` + `wros-lock-screen` ready.
- [ ] Run `check.sh rust`, `check.sh py`, `vm.sh wayland-lock`, `vm.sh console-lock`,
  `vm.sh console-lock-text`, `vm.sh console-lock-vlock`, `vm.sh helpers-no-fhs`. Expected
  green.

---

### Task 7: Sleep, resume, restart and shut down through the new hand-offs

**Files:** `os/scripts/wros-lock`, `crates/wros-greeter/src/bin/wros-lock-screen/main.rs`,
`src/display/backend.rs`, `nixos/modules/guards.nix`; extend `nixos/tests/wayland-lock.nix`,
`nixos/tests/wayland-greeter.nix`, `nixos/tests/boot-seams.nix`. (Decision 1.)

**Interfaces:** `wros-lock --suspend` verifies tty8 lock Cage readiness, signals
`wros-lock-screen` (or gates libinput) to ignore input while logind `PreparingForSleep`
is `true`, writes `/run/wros-lock/suspend`, and calls `systemctl suspend`.
`wros-lock assert-suspend` verifies `wros-console-lock.service` active, tty8 active,
input gated, and `wros-lock-screen` alive in the unit cgroup. On wake, tty8 stays locked
until PAM succeeds; on return to tty1, Grimoire resets modifier/repeat/compose state and
redraws. Restart and shut down from greeter Cage or writing Cage exit cleanly with no
Plymouth shutdown splash.

- [ ] Add failing tests in `wayland-lock` for suspend/resume (verify `assert-suspend`
  passes, keys typed during `PreparingForSleep` are discarded, tty8 stays locked after
  wake, unlock returns cleanly to tty1) and in `boot-seams` for clean restart/shutdown
  without Plymouth. Run `vm.sh wayland-lock` and `vm.sh boot-seams` (expected red).
- [ ] Implement `PreparingForSleep` input gating for tty8 lock Cage and verify
  `assert-suspend` and resume redraw/state reset.
- [ ] Run `check.sh py`, `vm.sh wayland-lock`, `vm.sh console-lock`, `vm.sh boot-seams`.
  Expected green.

---

### Task 8: Console-TUI fallback at every stage

**Files:** `os/scripts/wros-session`, `nixos/scripts/wros-greeter-session`,
`os/scripts/wros-lock`, `nixos/scripts/wros-install-session`, `src/display.rs`; extend
`os/tests/test_session_launcher.py`, `nixos/tests/wayland-greeter.nix`,
`nixos/tests/wayland-session.nix`, `nixos/tests/wayland-lock.nix`. (Decision 3 and
anti-goal.)

**Interfaces:** Every Wayland wrapper detects startup failure before first frame and
restores VT state (`KD_TEXT`, `K_UNICODE`) before launching its console fallback:
greeter Cage -> console `wros-greeter`; writer Cage -> console Grimoire (`FAILED_ONCE` /
`FAILED_TWICE`, 2-failure latch); mid-session writer Cage crash -> flush recovery and
return to `greetd` (never launch a second editor); tty8 lock Cage -> text-console
`wros-lock-screen` (`hold_text_vt()`); tty7 installer Cage -> console `wros-installer`.

- [ ] Add failing tests for forced Cage startup failure at every stage: greeter fallback
  in `wayland-greeter`, 1st + 2nd writer fallback and mid-session crash recovery flush in
  `wayland-session` and `test_session_launcher.py`, and tty8 Cage failure -> text locker
  fallback in `wayland-lock`. Run `check.sh py`, `vm.sh wayland-greeter`,
  `vm.sh wayland-session`, `vm.sh wayland-lock` (expected red).
- [ ] Implement bounded startup timeouts, VT reset, and fallback paths across all four
  wrappers.
- [ ] Run `check.sh py`, `vm.sh wayland-greeter`, `vm.sh wayland-session`,
  `vm.sh wayland-lock`, `vm.sh recovery-menu`. Expected green with zero black screens or
  hung boots.

---

### Task 9: Live ISO session and tty7 installer under Cage (behind flag)

**Files:** `nixos/modules/live.nix`, `nixos/scripts/wros-live-session`,
`nixos/scripts/wros-install-session`, `crates/wros-installer/Cargo.toml`,
`crates/wros-installer/src/main.rs`, `os/scripts/wros-session`, `src/install.rs` (or
wherever Grimoire invokes `wros-install-session`); extend
`os/tests/test_nixos_installer.py`, `nixos/tests/live-graphical.nix`,
`nixos/tests/live-session.nix`, `nixos/tests/install-encrypted.nix`. (Decision 1.)

**Interfaces:** Remove the `self.live()` Cage bypass in `wros-session` when
`wros.wayland.enable` is on so `wros-live` runs Grimoire under Cage on tty1. Update
`wros-install-session` `session_allowed()` and `validate_caller()` to accept
`Type=wayland` with `trusted_compositor(parent, UID)` (matching `wros-lock`), and launch
`wros-installer` inside a dedicated unprivileged Cage on tty7 as `_wros-installer` (with
console fallback if tty7 Cage fails). Wire `wros-installer` onto `wros_wayland::Presenter`
when `WAYLAND_DISPLAY` is set. Preserve `wros-live-rescue` text specialisation,
`capture_storage_baseline`, `cleanup_target_stack`, and nonce-bound completion proof.

- [ ] Add failing Python tests in `test_nixos_installer.py` (`Type=wayland` accepted only
  with packaged Cage ancestor; non-Cage rejected) and extend `live-graphical` and
  `install-encrypted` to assert live session + installer render under Cage and complete an
  encrypted install. Run `check.sh py`, `vm.sh live-graphical`, `vm.sh install-encrypted`
  (expected red).
- [ ] Implement `wros-installer` `wros-wayland` integration, `wros-install-session`
  Wayland caller check + tty7 Cage launch, and `wros-live-session` greeter wrapper.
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

**Interfaces:** Run `sunsetr` unprivileged inside the writer's Cage session as single
gamma owner per output. Settings store on/off, *Day temperature* (neutral default on
fresh install) and *Night temperature*; equal warm temperatures stay warm all day;
upgraded rc33 warmth migrates to constant warmth. Offline solar schedule uses
`/etc/localtime` + packaged coordinates table with fixed-hours fallback and visible
notice. Preserve 15-second preview/Keep/revert (even if Grimoire exits) and reapply on
resume/hotplug. Keep `wluma` experimental and off by default with `capturer = "none"`,
manual `brightnessctl` precedence, and separate opt-in webcam consent.

- [ ] Add failing tests `test_equal_temperatures_stay_warm_all_day`,
  `test_a_saved_warmth_setting_migrates_to_constant_warmth`,
  `test_timezone_schedule_handles_dst_and_missing_zone`,
  `test_preview_reverts_without_the_editor`,
  `test_resume_and_hotplug_reapply_without_a_second_gamma_owner`, and fake `wluma` tests
  asserting no default capture/webcam open and no manual-brightness conflict. Run
  `check.sh rust` and `check.sh py` (expected red).
- [ ] Trial pinned `sunsetr 0.12.2` and `wluma 4.10.0` on the Stream 11 under patched
  Cage; wire verified config/IPC and Settings controls.
- [ ] Run `check.sh rust`, `check.sh py`, `vm.sh wayland-session`, `vm.sh wayland-lock`.
  Expected green.

---

### Task 11: Read firmware sticks without kernel filesystem mounts (#185)

**Files:** `nixos/scripts/wros-update-engine.py` (`import_stick_firmware`),
`nixos/pkgs/helpers.nix`; extend `os/tests/test_nixos_update.py`,
`nixos/tests/firmware-set.nix`, and add `nixos/tests/firmware-stick-mountless.nix` in
`flake.nix`.

**Interfaces:** Replace kernel `mount` of untrusted USB media in `import_stick_firmware`
with a bounded userspace reader (reading FAT32/ISO9660/squashfs from read-only block
devices via unprivileged/sandboxed userspace tooling, enforcing exact store-path match,
NAR SHA-256 and size against the running system's `wros-firmware.json`, refusing symlinks
and traversal).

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

### Task 13: Switch every default together, update help/docs, and qualify rc34

**Files:** `nixos/modules/{installed,live,boot,plymouth,session}.nix`,
`os/scripts/wros-session`, `assets/help/{01-getting-started,23-settings,28-wros}.md` (and
every topic mentioning old boot/login/display/lock wording), `docs/NIXOS_UPDATES.md`,
`docs/HARDWARE_CHECKLIST.md`, `CHANGELOG.md`, `README.md`; extend
`os/tests/test_session_launcher.py`. (Decisions 1 through 7.)

**Interfaces:** Flip `wros.boot.plymouth.enable = true` and `wros.wayland.enable = true`
as the installed and live defaults. Map absent and legacy stock `"backend": "drm"` in
`~/.config/wros/session.json` to Wayland while keeping explicit `"console"` and
diagnostic `"drm-native"`, `"foot"`, `"wgpu"` choices intact.

- [ ] Add failing default-selection tests in `test_session_launcher.py` (fresh install ->
  Wayland, upgraded legacy `drm` -> Wayland, explicit `console` -> console, explicit
  `drm-native` / `foot` / `wgpu` -> respective diagnostic backend). Run `check.sh py`
  (expected red).
- [ ] Flip all defaults together. Search `assets/help/` for any old native-DRM /
  boot-splash / display-warmth wording and update every affected topic in the same change
  (following `CLAUDE.md` house style: casual, warm, plain, short sentences, no em dashes,
  `›` for menu paths). Update `CHANGELOG.md` and docs.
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
  (boot seams, RSS/PSS, key-to-panel latency, lid suspend/resume, hotplug, gamma,
  fallback, update/Go back) before publishing rc34.

## Outside this plan

Publishing or signing the rc34 release, implementing #184 UI changes before owner
mock-up approval, removing native DRM / Foot / wgpu before the rc35 review, per-theme
day variants, and GPU/PDF page rendering.
