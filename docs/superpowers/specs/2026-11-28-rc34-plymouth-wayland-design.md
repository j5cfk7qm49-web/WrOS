# WrOS rc34 Plymouth and Wayland Design

**Status:** approved decisions for rc34, revised for sway everywhere and themed swaylock (updated 2026-11-29).

## Why

WrOS maintains roughly 10,000 lines across native DRM graphics, raw input, greeter, lock screen and boot splash. The fixes in #104, #158, #165, #166 and #176 show the cost of owning display modesetting, input decoding and VT hand-offs across every screen on a small appliance.

In rc34, WrOS moves **every** graphical screen to Wayland under **sway** (from nixpkgs, via NixOS's `programs.sway`) and moves boot progress and disk unlock to Plymouth in systemd stage 1. Cage (`os/vendor/cage/`, `nixos/pkgs/cage.nix`) is dropped in the rc34 switch-over task: sway provides `ext-session-lock-v1` (eliminating a second compositor on tty8 for locking), live XKB layout switching via `swaymsg` IPC (eliminating local compositor patches for keyboard preview), `wlr-gamma-control`, and `wlr-screencopy` out of the box. Grimoire, the greeter and the live installer keep their existing Ratatui layouts and Unifont pixels by sharing **one** `wl_shm` Wayland presenter crate, while the lock screen uses themed `swaylock` from nixpkgs. The kernel-console TUI stays permanently as the safe fallback when Wayland is unavailable or fails.

## Decisions

These binding decisions govern rc34:

1. **All-at-once move to Wayland under sway in rc34; Cage is dropped.** No piecemeal rollout and no opt-in release. The installed default switches to Wayland in rc34 itself, using stock nixpkgs `sway` (removing `os/vendor/cage/` and `nixos/pkgs/cage.nix` in the switch-over task once nothing uses them):
   - **Login screen:** `greetd` starts a minimal sway on tty1 as `_greetd` whose config runs `wros-greeter` full screen.
   - **Writing session:** sway configured as a strict kiosk on tty1 as the writer: one full-screen Grimoire, no bar, no default keybindings except what WrOS explicitly defines, and no way to launch other programs.
   - **Lock screen:** themed **`swaylock`** (from nixpkgs, installed via `programs.sway.extraPackages = [ pkgs.swaylock pkgs.swayidle ]`, omitting NixOS's default launcher and terminal) runs as the `ext-session-lock-v1` client inside the writing session's sway. No second compositor on tty8. A `swaylock` PAM service uses the same stack as `os/config/vlock.pam` (`pam_unix` through `unix_chkpwd`), run as the writer; credentials never reach Grimoire. `wros-lock-screen` and the tty8 lock path are retired for graphical sessions in Task 13 while remaining intact for the console-TUI fallback.
   - **Live ISO:** sway on tty1 as `wros-live`, configured like the writing session.
   - **Live installer:** its own small sway on tty7 as locked system user `_wros-installer` (with `seatd` or equivalent seat hand-off) so password entry stays isolated from the live session. Keep all existing installer contracts (fresh-target guards, locked `_wros-installer` UID, target-only cleanup, nonce-bound completion proof).
2. **Boot and disk unlock:** Plymouth in the installed system's systemd stage 1. `systemd-cryptsetup` uses Plymouth's password agent once all four keyboard layouts (QWERTY, Colemak, Colemak-DH ANSI, Colemak-DH ISO) are verified. The systemd text prompt stays available for recovery and wherever graphical input is unsafe.
3. **Permanent kernel-console TUI fallback:** reachable from GRUB (`wros.unlock=text` / `wros.session=console`) and the login screen's session switcher, and opened automatically whenever sway fails at any stage. This is the one non-Wayland path that stays permanently, and it must keep working on its own.
4. **Diagnostics retained in rc34, reviewed at rc35:** native DRM, Foot and `gui-wgpu` stay in the rc34 build as developer diagnostics only, used by nothing by default and never on a path a writer sees.
   - Native DRM: set `"backend": "drm-native"` in `~/.config/wros/session.json` (distinct from legacy `"drm"`, which upgrades to Wayland in rc34), or launch with `WROS_SESSION=drm-native`.
   - Foot: set `"backend": "foot"` in `~/.config/wros/session.json` (starts sway with `foot --config=… -- grimoire`).
   - wgpu: set `"backend": "wgpu"` in `~/.config/wros/session.json` (starts sway with `WROS_SESSION=wgpu grimoire`).
5. **Renderer:** the existing software Unifont raster (`soft_ratatui` + `wros_graphics::unifont`), presented through `wl_shm`. `wgpu` waits for the later PDF and page-view decision.
6. **Boot palette:** the latest saved palette applies to every retained, compatible installed generation. Each generation keeps its own firmware set (rc33's per-generation firmware sets and Go back stay unchanged).
7. **Display controls:** `sunsetr` warmth through sway's `wlr-gamma-control` (now including the lock screen, since gamma is per output) after a trial on the HP Stream 11, with a neutral day on fresh installs and a *Day temperature* setting for warmth all day (#173). `wluma` (including sway screen-content capture) stays experimental and off by default, with separate webcam consent (#177).

Also decided and in scope for rc34:
- **One shared Wayland presenter** (`crates/wros-wayland/`), used by Grimoire, `wros-greeter` and `wros-installer` so their form, auth, power and editor logic stay intact.
- **#178 start-up continuity:** carry one WrOS welcome element through boot, login and the first page, show a short list of real milestones during boot, and use WrOS's own artwork.
- **#184 clickable bottom-bar indicators:** make volume, Wi-Fi, battery and clock on the upper bottom bar look clickable, **mock-ups first** before any UI code changes.
- **#185 mountless firmware sticks:** read firmware packages from a USB stick without mounting an untrusted filesystem in the kernel.

### Goals

- Ship every graphical screen (greeter, writing session, lock screen, live session, live installer) on Wayland under stock nixpkgs sway with the same Ratatui layout and Unifont pixels.
- Boot installed WrOS through Plymouth with offline machine-local palette changes that never rebuild Nix or touch firmware bytes.
- Keep the kernel-console TUI working independently and reachable automatically on any sway failure.
- Preserve every security invariant across disk unlock, login, locking, sleep, updates and installation.

### Non-goals

- Per-theme day variants, PDF or page rendering, a full desktop environment, or exposing sway window management to writers in rc34.
- A new display manager, a new credential protocol, or changes to when the machine locks, sleeps, restarts or shuts down.
- Plymouth shutdown or reboot splash screens (Plymouth is startup-only in rc34).
- Removing native DRM, Foot or wgpu before the rc35 review.

### Anti-goals

- **A failure anywhere in the Wayland stack must land the writer in the console TUI with their work, never at a black screen or a hung boot.**
- A splash covering a text password prompt.
- Credentials reaching Grimoire, or any writing frame or queued keystroke reaching the session while locked.
- A boot theme that can overwrite executable initrd content, make firmware disappear, or break boot when settings are missing or malformed.

## One shared Wayland presenter

Today `wros-greeter` and `wros-lock-screen` (`crates/wros-greeter/`, ~3,400 lines) draw Ratatui frames through `wros_graphics::init`, `grimoire` draws through `src/display.rs` (`wros_graphics::Screen` or `crate::window::Engine`), and `wros-installer` (`crates/wros-installer/src/main.rs:128`) draws through plain crossterm (`ratatui::try_init()`). Their application logic (`form.rs`, `transport.rs`, `power.rs`, PAM `vlock`, installer debconf protocol, Grimoire editor) does not need to change.

Create one small workspace crate, **`crates/wros-wayland/`**, reusing `wros_graphics::Pixels` (`soft_ratatui::SoftBackend<unifont::Unifont>`) and the Wayland/XKB crates already locked in `Cargo.lock` (`wayland-client`, `wayland-protocols 0.32.13` which includes `ext-session-lock-v1`, `wayland-cursor`, `xkbcommon`, `calloop`):

- **Ratatui backend:** implements `ratatui::backend::Backend` over `wros_graphics::Pixels`. On `flush()`, copies the 24-bit RGB pixmap into an XRGB8888 `wl_shm` buffer from a bounded pool (2 buffers per surface, never writing into an unreleased buffer), attaches, damages, requests a `wl_surface::frame` callback, and commits.
- **Toplevel surface (`xdg_toplevel`):** used by Grimoire, `wros-greeter` and `wros-installer`. Listens to `xdg_toplevel::configure` and `wl_output::scale`, recomputes `(columns, rows)` from logical pixels divided by Unifont's `8x16` cell, and derives pointer cell hit-testing from the same scale. (Because `swaylock` owns `ext-session-lock-v1`, the shared presenter does not need a session-lock role.)
- **Input:** decodes `wl_keyboard` keymap via `xkbcommon` (keymap fd from sway, key repeat via `wl_keyboard::repeat_info`, compose via `xkb_compose_state` using `WROS_PATH_X11_COMPOSE`), `wl_pointer` (motion, buttons, wheel, compositor cursor shape), and surface focus gain/loss. Emits `ratatui::crossterm::event::Event` values so all four clients keep their existing event loops.
- **Multi-window toplevels per process (#190):** one `WaylandPresenter` connection manages any number of `xdg_toplevel` surfaces keyed by `WindowId`. Each surface owns its own `WindowConfig` (`app_id` and `title`), pixel and cell dimensions, `wros_graphics::Pixels` raster, 2-buffer `wl_shm` pool and release ring, keyboard/pointer focus state, and close event. `wros-wayland` contains no Grimoire-specific code.
- **Stable `app_id` scheme:** every WrOS Wayland surface sets a validated reverse-domain `app_id` (ASCII alphanumeric start, characters `[A-Za-z0-9._-]`, at most 128 bytes) so sway rules and tests can match windows reliably:
  - `wros.grimoire` for Grimoire's main writing surface (future secondary windows from the same process use `wros.grimoire.<role>`, e.g. `wros.grimoire.notes`),
  - `wros.greeter` for the login screen,
  - `wros.installer` for the live installer.
- **Readiness hook:** exposes a first-frame-committed callback (for `WROS_READY_FILE` and update probation) and `drain_input()` for auth screens.

## The lock under themed `swaylock` (`ext-session-lock-v1`)

WrOS uses nixpkgs **`swaylock`** as the `ext-session-lock-v1` client inside the writing session's sway, replacing the tty8 VT hand-off for Wayland sessions:

- **What `ext-session-lock-v1` guarantees:** once sway sends `ext_session_lock_v1::locked`, sway hides Grimoire on every output, routes keyboard and pointer input exclusively to `swaylock`, blocks normal keybindings while locked, and **keeps the session locked and blanked** even if `swaylock` crashes or is killed.
- **PAM verification:** `nixos/modules/guards.nix` installs `/etc/pam.d/swaylock` with the exact same stack as `os/config/vlock.pam` (`pam_unix` through `unix_chkpwd`, uid > 0), run as the writer. Credentials never reach Grimoire.
- **Supervision and recovery ("never unlock without the right password"):**
  - A thin supervisor (`wros-session-lock`) starts `swaylock --config ~/.local/state/wros/swaylock/config` and monitors its exit:
    - Exit 0 (PAM accepted the password and `swaylock` unlocked cleanly): returns to Grimoire.
    - Non-zero exit or signal (crash or kill): sway holds every output locked and blank; `wros-session-lock` restarts `swaylock` up to 3 times with brief backoff so a transient crash does not strand the writer.
    - After 3 consecutive failures, `wros-session-lock` exits sway cleanly (Grimoire already saved before locking), returning to `greetd` (or console login). It **never** unlocks the session.
- **Confirmed lock before sleep:**
  - `swaylock -f` daemonizes (returns exit 0 from the parent) **only once** `ext-session-lock-v1` is locked and painted on every output.
  - Both `swayidle`'s `before-sleep` hook and Grimoire's explicit Sleep / lid-close / low-battery path run `swaylock -f --config ...` (via `wros-session-lock --suspend`) before releasing the sleep inhibitor / calling `systemctl suspend`.
  - `nixos/modules/guards.nix:65-67` (`wros-lock assert-suspend`) is updated to accept either the console-TUI tty8 lock proof (unchanged) or a verified active `swaylock` running inside the packaged sway session on tty1.
- **Theming in one place (extensible for future local swaylock patches):**
  - **Generator location:** a small Rust helper in `crates/wros-shell/` (invoked by Grimoire on theme change and at session start via `wros-session`). Rust in `wros-shell` is chosen over a separate Python script because `wros_shell::grimoire_theme` is already the single source of truth for all built-in and custom WrOS palettes (including future rc37 day themes), avoiding duplicated colour tables.
  - **Generated files (in writer state, never in the signed Nix closure):** `~/.local/state/wros/swaylock/config` and a per-theme background PNG `~/.local/state/wros/swaylock/bg.png` rendered in WrOS's look (theme background, subtle border and WrOS mark). Because all styling lives in one generated config and one Nix package input, a later local `swaylock` patch (e.g. a message line or WrOS-drawn form) slots into the same generator and package override without changing PAM, sleep, or supervision.
  - **Theme colour -> `swaylock` option mapping** (works identically for dark themes and future rc37 day themes):
    - `bg` -> `color`, `inside-color`, `inside-clear-color`, `inside-ver-color`, `inside-wrong-color`, and background PNG base fill
    - `border` -> `ring-color`, `line-color`, `separator-color`, `layout-border-color`
    - `accent` -> `key-hl-color`, `ring-ver-color`, `ring-clear-color`
    - `warning` -> `ring-wrong-color`, `bs-hl-color`, `ring-caps-lock-color`, `caps-lock-key-hl-color`, `text-wrong-color`, `text-caps-lock-color`
    - `text` -> `text-color`, `text-ver-color`, `text-clear-color`, `layout-text-color`
    - `dim` -> `layout-bg-color` (or `bg` when contrast requires it)
    - Typography & indicators: `font=Unifont`, `indicator-caps-lock`, `show-keyboard-layout`, `image=~/.local/state/wros/swaylock/bg.png`.
- **What stays vs what is retired:**
  - **Stays (unchanged):** the tty8 `os/scripts/wros-lock` / `wros-console-lock.service` / `vlock` path stays intact for the permanent **console-TUI fallback** (and diagnostic `drm-native` mode).
  - **Retired in Task 13:** `wros-lock-screen` and the graphical tty8 lock path are retired once sway + `swaylock` becomes the default.

## Sway as a kiosk: the lock-down config

The writing session (and live ISO session) starts sway with `--config /etc/wros/sway-writing.conf` (read-only from the Nix store, never reading `~/.config/sway/config`).

**Every sway default turned off and why:**
- **No default keybindings:** omit `include /etc/sway/config` entirely and define zero `bindsym` rules for terminals, launchers (`dmenu`/`wmenu`), reload, kill, split, workspace switching, floating, or resize. That guarantees sway passes **all** writer shortcuts straight through to Grimoire (`Esc`, `Super` tap, `Super+1` through `Super+4`, `F10`, `Alt-↑`/`Alt-↓`, `Alt-W`, `Alt-C`, `Alt-<menu letter>`, `Ctrl-K`, `Ctrl-D`, `Ctrl-F`; see `assets/help/24-every-key.md`).
- **No bar:** omit `bar { ... }` completely (Grimoire draws its own top and bottom bars).
- **No `swaynag`:** `swaynag_command false` (never pop a sway warning banner with clickable terminal/exit buttons over the writing desk).
- **No window borders or titlebars:** `default_border none`, `default_floating_border none`, `titlebar_border_thickness 0`.
- **No XWayland:** `xwayland disable` (saves RAM and removes an unneeded attack surface).
- **No mouse-drag window moving/resizing:** `floating_modifier none`, `focus_follows_mouse no`.
- **Single-client fullscreen policy:** `for_window [app_id=".*"] fullscreen enable`, `workspace_layout default`.
- **Keyboard layout at startup:** `include /run/wros/sway-keyboard.conf` (root-owned 0644 file written by `wros-keyboard` on boot/preview/confirm/cancel/rollback with `input type:keyboard { xkb_layout us; xkb_variant <variant>; }`), with fallback to `input type:keyboard { xkb_layout us }`.
- **Single startup command and clean exit:** `exec wros-session-client` (runs Grimoire; when Grimoire exits normally, `swaymsg exit` ends sway cleanly so `greetd` returns to the login screen, matching today's behavior where exiting Grimoire returns to login rather than exposing a shell).
- **Media/brightness keys:** handled by `triggerhappy` (`nixos/modules/hardware.nix:94-104`) as today; sway defines no conflicting media key bindings.
- **VT switching** stays available through sway's built-in `Ctrl+Alt+F2`. Sway handles the shortcut before delivering keys to the lock surface. The maintenance console on tty2 requires its own login. Returning to tty1 still shows the lock screen.

The **greeter sway config** (`/etc/wros/sway-greeter.conf`) uses the same locked-down base (no bar, `xwayland disable`, `swaynag_command false`, no default bindings, `include /run/wros/sway-keyboard.conf`), and runs `exec "wros-greeter; swaymsg exit"`.

## Keyboard layouts via sway IPC

Stock sway supports live XKB layout changes over IPC with zero compositor patches:

- `os/scripts/wros-keyboard` keeps running `loadkeys` (so the console TUI and `nixos/tests/keyboard-preview.nix`'s `dumpkeys` check keep working) **and**:
  1. Atomically writes `/run/wros/sway-keyboard.conf` (`input type:keyboard { xkb_layout us; xkb_variant <mapped>; }`, root-owned 0644) on `boot`, `preview`, `confirm`, `cancel`, and `rollback` (15-second timer expiry).
  2. When a sway instance is running (greeter `_greetd` or active writer session), applies the layout live via `swaymsg -s <sock> input type:keyboard xkb_layout us` and `swaymsg -s <sock> input type:keyboard xkb_variant <mapped>` (or `wros-greeter` / Grimoire runs `swaymsg` directly against its own `$SWAYSOCK` upon `wros-keyboard` reply, avoiding root ever connecting to an unprivileged user's sway socket!).
  - **Preferred trust boundary:** `wros-keyboard` (root) updates the kernel console keymap (`loadkeys`), `/etc/wros/keyboard.json`, `/run/wros/sway-keyboard.conf`, and the 15-second `wros-keyboard-revert.timer`. The unprivileged client (`wros-greeter` or Grimoire, plus a lightweight session watcher on `/run/wros/sway-keyboard.conf` for timer-driven rollback) applies the layout to its own `$SWAYSOCK` via `swaymsg input type:keyboard ...`. That way root **never** connects to a user-owned Wayland/sway IPC socket!
- `crates/wros-greeter/src/keyboard.rs` keeps its exact state machine (`Preview`, `Confirm`, `Cancel`, 15-second revert timer, blocked auth while busy/unverified); on `receive()`, it applies the returned active layout to `$SWAYSOCK` and drains queued Wayland input.
- `nixos/modules/session.nix`: `wros-keyboard.service` still runs `before = [ "getty@tty1.service" "greetd.service" ]` so `/run/wros/sway-keyboard.conf` exists before greeter sway starts.

## Boot to writing, end to end

| Stage & Hand-off | Before (DRM / VT owner) | After (DRM / VT owner) | Synchronization / Wait | On failure | Replaces |
|---|---|---|---|---|---|
| **1. GRUB to Stage 1** | Firmware / GRUB on UEFI framebuffer | Kernel KMS (`i915`/`virtio_gpu`/`bochs`/`simpledrm`) on tty1 | Kernel extracts main initrd then supplemental file (`/wros-firmware/...` + `/wros-plymouth/palette.v1`) before PID 1. | Missing/bad palette uses shipped defaults; `wros.unlock=text` skips Plymouth. | `nixos/modules/boot.nix` (keeps GRUB menu, pending flag, text entry) |
| **2. Stage 1 unlock (Plymouth)** | Kernel KMS, tty1 | `plymouthd` holds DRM master on tty1; `systemd-cryptsetup` owns LUKS via Plymouth ask-password agent | Stage-1 setup mounts ESP read-only, validates `/boot/wros-boot/{keyboard.json,boot-screen}` and `/wros-plymouth/palette.v1`, writes Plymouth layout and runtime theme script, starts `plymouthd` before `systemd-cryptsetup`. | Esc, `boot-screen=text`, `wros.unlock=text`, bad layout, or Plymouth/DRM failure stops `plymouthd` and hands tty1 to `systemd-ask-password-console`. | `wros-boot unlock`, ramfs passphrase hand-off (`crates/wros-boot/src/unlock.rs`), native initrd splash |
| **3. Switch-root & boot milestones** | `plymouthd` in stage 1 on tty1 | Same `plymouthd` carried across `switch-root` on tty1 | Fixed milestone hooks send plain messages (`Unlock the disk`, `Opening the disk`, `Starting WrOS`, `Opening sign-in`) via `plymouth display-message`. | If `plymouthd` dies, boot continues normally; `plymouth-quit-wait` is bounded. | `wros-boot-splash.service` (`nixos/modules/boot.nix:304-328`) |
| **4. Plymouth to greeter sway** | `plymouthd` holds DRM master on tty1 | `greetd` launches `wros-greeter-session` -> minimal `sway -c /etc/wros/sway-greeter.conf` as `_greetd` on tty1; sway holds DRM master | One bounded release unit (`plymouth-quit.service` + bounded `plymouth-quit-wait.service`) runs `Before=greetd.service` so `plymouthd` releases DRM master and tty1 before `greetd` starts sway. | Timeout force-stops `plymouthd`. If greeter sway fails before `wros-greeter` commits a frame, wrapper resets tty1 (`KD_TEXT`, `K_UNICODE`) and execs console `wros-greeter`. | `wros-splash-handover` (`nixos/modules/session.nix:61-71`), `greetd-handover.patch` |
| **5. Greeter sway to writing sway** | `_greetd` sway holds DRM master on tty1 | Writer's `wros-session` runs kiosk `sway -c /etc/wros/sway-writing.conf` on tty1; writer's sway holds DRM master | After PAM succeeds, `wros-greeter` exits -> greeter sway runs `swaymsg exit` and releases DRM master and tty1 -> `greetd` opens the writer's PAM/logind session on tty1 and execs `wros-session`. `wros-session` runs `wros-display prepare-compositor`, starts sway, and Grimoire writes `WROS_READY_FILE` after its first `wl_surface::frame` callback. | If writer sway exits before `WROS_READY_FILE`, `wros-session` increments failure counter, restores tty1 (`KD_TEXT`, `K_UNICODE`), and execs Grimoire in console TUI (`WROS_SESSION=console`). After 2 failures, stays in console until re-enabled in Settings. | Native DRM default (`os/scripts/wros-session:172-174`) and Cage |
| **6. Lock (inside writing sway)** | Writer's sway holds DRM master on tty1; Grimoire visible | Same writer's sway holds DRM master on tty1; themed `swaylock` holds `ext-session-lock-v1` on all outputs; Grimoire hidden and receives no input | Grimoire saves and invokes `wros-session-lock` -> spawns `swaylock` with generated WrOS theme config/PNG -> receives `locked` event and paints lock surface on every output. No VT switch. | Dead `swaylock` leaves sway locked and blank; supervisor restarts up to 3 times, then exits sway cleanly (never unlocking). | `wros-lock-screen` and tty8 VT hand-off for graphical sessions (`os/scripts/wros-lock` kept for console TUI) |
| **7. Unlock** | Writer's sway locked by `swaylock` | Writer's sway unlocked; Grimoire visible and focused | PAM `swaylock` (`unix_chkpwd`, same stack as `vlock.pam`) accepts password -> `swaylock` calls `unlock_and_destroy()` and exits 0 -> sway restores Grimoire and sends fresh focus/keymap state. | Wrong password stays locked; crash never unlocks. | Same PAM stack as `vlock.pam` |
| **8. Sleep, idle and resume** | Writer's sway locked (`swaylock -f` confirmed) | Same locked sway on wake | Logind ignores lid/power/idle (`os/config/60-wros-power-guard.conf`). Grimoire saves on lid close / critical battery / Sleep action and calls `wros-session-lock --suspend`, which runs `swaylock -f` (daemonizing only once locked on all outputs), then calls `systemctl suspend` (verified by `wros-lock assert-suspend`). `swayidle` handles `before-sleep` (`swaylock -f`), idle dim / screen-off (`output * power off` / `on`), and idle lock without changing existing sleep thresholds. | Failed `swaylock -f` refuses suspend. On wake, outputs power on and stay locked until PAM succeeds; `sunsetr` reapplies gamma if needed. | `os/scripts/wros-lock:304-374` (kept for console fallback) |
| **9. Shut down and restart** | Greeter sway or writing sway on tty1 | Kernel shutdown console (no Plymouth) | Power action calls `systemctl poweroff` / `reboot`. Plymouth shutdown/reboot units stay disabled in both stages. | Standard systemd shutdown timeouts. | Existing `power.rs` and Grimoire Power menu |

## The live ISO and installer under sway

- **Live session (`nixos/modules/live.nix`, `nixos/scripts/wros-live-session`):** `[default_session]` runs `wros-greeter-session` (greeter sway) as `_greetd`; `[initial_session]` runs `wros-session` as `wros-live`, starting kiosk sway + Grimoire on tty1 (removing the `self.live()` bypass in `os/scripts/wros-session:173`). `wros-live-rescue` stays a pure text specialisation on tty1 with no sway or greetd.
- **Installer sway (`nixos/scripts/wros-install-session`, `crates/wros-installer/`):**
  - `session_allowed()` (`lines 140-150`) and `validate_caller()` (`lines 495-502`) accept `Type=wayland` when `trusted_compositor(parent, UID)` proves Grimoire is a child of packaged `sway` in the active tty1 logind session. Grimoire passes `/dev/tty1` on fds 0..2 as `src/console_lock.rs:165-171` does.
  - To keep installer password entry isolated from `wros-live`, `worker()` (`lines 669-697`) runs a dedicated minimal sway on tty7 as locked system user `_wros-installer` using `seatd` (a minimal NixOS `services.seatd.enable = true` restricted to a dedicated group, or a transient PAM/logind session for tty7) with `/etc/wros/sway-installer.conf`.
  - **Passing `--frontend-fd` through sway:** sway's `exec` spawns commands via `/bin/sh -c` and closes non-stdio file descriptors marked `FD_CLOEXEC` (and may close high fds across its own startup). Rather than relying on raw fd inheritance across sway's `exec`, `wros-install-session` creates a root-prepared private Unix domain socket in a `0700` directory owned by `_wros-installer` (e.g., `/run/wros-installer/frontend/debconf.sock`, `0600`), passes its path via `--frontend-socket` (or `WROS_INSTALLER_SOCK`) to `wros-installer`, and verifies peer UID == `_wros-installer` via `SO_PEERCRED` on `accept()` before speaking the debconf protocol! That avoids any fragile fd-inheritance assumption across sway while preserving exact `_wros-installer` isolation.
  - `crates/wros-installer/src/main.rs` uses `wros_wayland::Presenter` when `WAYLAND_DISPLAY` is set and falls back to `ratatui::try_init()` on `/dev/tty7` if tty7 sway fails to start.
  - All existing installer safety contracts (`capture_storage_baseline`, `cleanup_target_stack` restricted to `is_writable_target_block`, `UNSHARE` without private IPC, nonce-bound `verify_nixos_completion_proof`, and refusing `chvt 1` if the live Grimoire caller died) stay unchanged.

## The fallback: console TUI at every stage

A failure anywhere in the Wayland stack must land the writer in the console TUI with their work, never at a black screen or a hung boot:

1. **Boot / Plymouth failure:** `wros.unlock=text`, saved `boot-screen=text`, bad layout, or Plymouth/DRM failure stops `plymouthd` and hands tty1 to `systemd-ask-password-console`.
2. **Greeter sway failure.** `wros-greeter-session` waits up to 15 seconds for the ready file from `wros-greeter`'s first `wl_surface::frame` callback. If sway exits before the file appears or the wait times out, the launcher stops sway, resets tty1 (`KD_TEXT`, `K_UNICODE`), and execs `wros-greeter` on the console. `wros.session=console` and `wros.unlock=text` select the console directly.
3. **Writing session sway failure at startup.** `wros-session` waits up to 20 seconds for Grimoire's `WROS_READY_FILE`. If sway exits before the file appears or the wait times out, `wros-session` stops sway, increments the failure counter, calls `restore_console()`, and execs `grimoire` with `WROS_SESSION=console` and `FAILED_ONCE` / `FAILED_TWICE`. Two consecutive startup failures latch to console until re-enabled in Settings.
4. **Writing session sway crash (mid-session, after ready):** on Wayland disconnect, Grimoire flushes its recovery journal immediately before exiting so unsaved words are preserved, and `wros-session` returns cleanly to `greetd` (never launching a second editor over an uncertain seat).
5. **Lock client failure:** sway's `ext-session-lock-v1` keeps the screen locked and blank; `wros-session-lock` restarts `swaylock` up to 3 times, and on repeated failure exits sway cleanly to `greetd` (or console login), never unlocking. In console-TUI sessions, `os/scripts/wros-lock` on tty8 continues to work independently.
6. **Installer sway failure (tty7):** if tty7 sway exits before `wros-installer` connects to the debconf socket, `wros-install-session` resets tty7 to text mode and runs `wros-installer` directly on `/dev/tty7`.

## One GRUB appender and two archives

Keep the per-generation hook (`append-initrd-secrets`) and published filename (`/boot/kernels/<system>-secrets`). The trailing file holds the rc33 firmware newc archive followed by a separately complete, 4-byte-aligned newc theme archive with its own `TRAILER!!!`:
- The main initrd owns the Plymouth plugin, WrOS theme script template, fonts, logo and default colours. Only `wros-plymouth/` and `wros-plymouth/palette.v1` (<= 512 bytes, 6-digit RGB hex for `accent`, `text`, `dim`, `border`, `warning`) live in the supplemental tail.
- `wros-initrd-append build <toplevel> <GRUB temp path>` stages `wros-firmware initrd`, appends the palette tail, and publishes atomically (emitting firmware alone if theme fails; never publishing a theme-only file on firmware failure; reusing a same-generation firmware prefix only with a verified root-only receipt).
- `wros-boot-settings` refreshes only the verified tail on every retained, compatible generation under lock order: update transaction -> GRUB writer (queue lock dropped first), preserving the 64 MiB ESP reserve, legacy `/boot/wros-boot/` copies, and rc33 Go back.

## Night light (#173), automatic brightness (#177), #178, #184 and #185

- **Night light (#173):** Trial pinned `sunsetr 0.12.2` under stock sway on the HP Stream 11. Run `sunsetr` unprivileged inside the writer's sway session using sway's `wlr-gamma-control` (which applies per output, so warmth now carries cleanly onto the `ext-session-lock-v1` lock screen too). Derive offline solar schedules from `/etc/localtime` + packaged zone-to-coordinates table (fixed local-time fallback with visible notice). Expose *Day temperature* (neutral on fresh installs) and *Night temperature*; identical warm temperatures produce constant warmth all day, and upgraded rc33 warmth migrates to constant warmth. Keep 15-second preview/Keep/revert and reapply on resume/hotplug.
- **Automatic brightness (#177):** Trial pinned `wluma 4.10.0` under sway (`wlr-screencopy` for screen-content mode and/or local ambient sensor). Keep `wluma` experimental and **off by default**, pause/stop it on manual `brightnessctl` changes, and require explicit separate consent with a visible off switch before any webcam sensor is opened.
- **Start-up continuity (#178):** Share one WrOS welcome mark and palette across Plymouth, `wros-greeter`, and the first writing/welcome screen where space permits, with fixed milestone copy (`Unlock the disk`, `Opening the disk`, `Starting WrOS`, `Opening sign-in`). Returning writers still open directly into their project.
- **Clickable bottom-bar indicators (#184):** Produce static mock-up images (80x24 and 120x35) showing clickable cues for Wi-Fi, sound, battery and clock on `InfoBar` (`src/app/overlays/bar/info.rs`) for owner approval before any UI code changes.
- **Mountless firmware sticks (#185):** Replace kernel `mount` in `import_stick_firmware` (`nixos/scripts/wros-update-engine.py:2203`) with a bounded userspace reader verifying exact store-path, NAR SHA-256 and size against `wros-firmware.json`.

## What sway enables later (roadmap, not rc34)

Moving to stock sway in rc34 unlocks future capabilities without switching compositors again:
- Side-by-side reader, reference pane, or Brain window next to the manuscript.
- External monitors with independent resolution and per-output fractional scaling.
- Touchpad and pointer settings (tap-to-click, natural scroll, accel) exposed in Settings via `swaymsg input type:touchpad ...`.
- Layer-shell (`wlr-layer-shell`) overlays for volume, brightness and brief notifications without disturbing Grimoire's grid.
- Full IME support (`text-input-v3` / `input-method-v2`) for CJK and accented writing.
- Native screenshots with `grim` and headless sway (`WLR_BACKENDS=headless`) for fast, deterministic visual regression tests.

## Risks (ranked)

1. **Kiosk lock-down surface in sway.**
   - *Why:* Sway is a full tiling window manager with many built-in commands, IPC endpoints (`SWAYSOCK`), and default config conventions. An overlooked default binding, `swaynag` button, or IPC escape could let a writer accidentally leave the writing desk or drop into an unintended state.
   - *Mitigation:* Never `include /etc/sway/config`; load only a minimal read-only store config with zero default bindings, `swaynag_command false`, `xwayland disable`, `default_border none`, and automated VM tests asserting default sway bindings (`Mod4+Return`, `Mod4+d`, `Mod4+Shift+q`, `Mod4+Shift+c`) pass through or do nothing.
   - *Tested by:* `wayland-session` kiosk lock-down assertions and `wayland-greeter`.
2. **`ext-session-lock-v1` client crashes, suspend races, and `assert-suspend` trust model.**
   - *Why:* A crashed `swaylock` leaves sway blank and locked; a slow lock start before suspend could let sleep race ahead of the `locked` event; and unlike root-supervised tty8 `wros-console-lock.service`, sway and `swaylock` run as the writer's UID.
   - *Mitigation:* Bounded restart loop (3 tries, then clean sway exit to `greetd`, never unlocking); `swaylock -f` confirmation (plus `swayidle` `before-sleep`) before suspending; updated `wros-lock assert-suspend` verifying packaged sway + active `swaylock`; keep the tty8 console locker intact for console fallback.
   - *Tested by:* `wayland-lock` VM test (killed lock client, wrong/right password, input isolation, confirmed lock before suspend, suspend input discard, second monitor) and `console-lock*` regressions.
3. **Sway on Intel Gemini Lake (HP Stream 11) i915 graphics.**
   - *Why:* QEMU `virtio_gpu` cannot catch i915 eDP modesetting quirks, `wlr-gamma-control` LUT commits across lid suspend/resume, or HDMI hotplug behavior on Gemini Lake.
   - *Mitigation:* Keep `wl_shm` software rendering in clients, keep `drm-native` diagnostic mode and permanent console TUI fallback, and run the full Stream 11 hardware checklist before flipping defaults.
   - *Tested by:* Stream 11 hands-on pass.
4. **Sway memory footprint on 4 GB RAM.**
   - *Why:* Stock sway + wlroots + Mesa/GLES2 compositor overhead plus `wl_shm` double buffers will use more RAM than native DRM (estimated ~60 to 100 MiB total for sway + Grimoire + `sunsetr`, vs ~39 MiB native DRM in historical Debian measurements).
   - *Mitigation:* `xwayland disable`, no `swaybar`, no `swaybg` wallpaper process, bounded 2-buffer `wl_shm` pool; measure idle and peak RSS/PSS and swap pressure on the Stream 11 during writing, locking, and resume as a qualification record.
   - *Tested by:* Stream 11 RSS/PSS measurement.
5. **Input migration and live keyboard layout preview.**
   - *Why:* Four layouts (including Colemak) must match across Plymouth, greeter sway, writing sway, `swaylock` (with `show-keyboard-layout`), and console fallback, and `triggerhappy` must not double-fire media keys.
   - *Mitigation:* Single `/run/wros/sway-keyboard.conf` + `swaymsg input type:keyboard ...` live reload from unprivileged clients; `loadkeys` kept for console.
   - *Tested by:* `boot-unlock-login`, `keyboard-preview`, `wayland-greeter`, `wayland-session`, `media-keys`.
6. **Boot time, storage and ESP headroom.**
   - *Why:* Plymouth adds initrd dependencies, and sway + `swayidle` add closure size; every update-site file must stay under 95 MB and `/boot` must keep 64 MiB free.
   - *Mitigation:* Minimal version-independent Plymouth initrd (`initrd-stable`), small supplemental palette tail, verify delta sizes in `firmware-table` and `thin-update`.
   - *Tested by:* `initrd-stable`, `firmware-table`, `firmware-sets`, `firmware-set`, `thin-update`, `update-goback`.

## Qualification

Because everything switches together in rc34, **all** of these VM tests must pass before flipping defaults and shipping:

- **Existing VM tests (updated for Plymouth/sway):** `boot-unlock-login`, `unlock-waits`, `boot-seams`, `start-frames`, `keyboard-preview`, `console-lock`, `console-lock-text`, `console-lock-vlock`, `live-graphical`, `live-session`, `live-rescue`, `install-encrypted`, `media-keys`, `recovery-menu`, `firmware-set`, `thin-update`, `update-goback`, `update-apply-fails`.
- **New VM tests:**
  - `wayland-session`: real kiosk sway + logind VT on QEMU DRM; verifies first painted `wl_shm` Unifont frame, default sway bindings disabled (and `Super`, `Super+1..4`, `Esc`, `F10` reach Grimoire), Colemak + compose typing, live keyboard preview/revert via sway IPC, pointer clicks/scroll, resize/scale, `sunsetr` single gamma owner, and automatic console fallback on sway startup failure (1st and 2nd failure).
  - `wayland-greeter`: real Plymouth -> greeter sway -> login -> writing sway hand-off, live keyboard preview/revert under greeter sway, Console session switcher, power actions (no Plymouth shutdown), and greeter sway failure fallback to console greeter.
  - `wayland-lock`: real themed `swaylock` (`ext-session-lock-v1`) inside writing sway; asserts lock surface with theme colours/image shown on all outputs, keyboard/pointer input does not reach Grimoire while locked, wrong then right password, `swaylock -f` lock confirmed before suspend (`assert-suspend` passes), killed `swaylock` keeps session locked (and restarts cleanly; 3 consecutive crashes exit sway cleanly without unlocking), and second monitor locked.
  - `firmware-stick-mountless`: verifies #185 reads valid firmware packages from a USB stick image without calling kernel `mount`, and refuses bad hashes or symlink/traversal entries.
- **Non-VM checks:** `gates`, `python-suite`, `rust-suite`, `rust-suite-no-audio`, `rust-driven-suite`, `app-suite`, `firmware-table`, `firmware-lists-current`, `firmware-sets`, `helpers-no-fhs`, `initrd-stable`, `no-source-in-closure`.

### Hands-on HP Stream 11 checklist (before publishing rc34)

- [ ] **Boot and unlock:** cold and warm boot with QWERTY and Colemak passphrases; verify Plymouth prompt, wrong-then-right retry, Esc to text prompt, and `wros.unlock=text`. Record boot timings and seam flashes.
- [ ] **Greeter and login:** verify Plymouth -> greeter sway hand-off, live keyboard preview and 15-second revert, Console session switcher, and Power menu (no Plymouth shutdown splash).
- [ ] **Writing session and kiosk lock-down:** verify crisp Unifont rendering, typing latency, scrolling, pointer clicks, `Super` / `Super+1..4` / `Esc` / `F10` reaching Grimoire, default sway bindings inactive, media/brightness keys (no double events), and idle/peak RSS/PSS on 4 GB RAM.
- [ ] **Lock, idle and sleep:** lock via Power/shortcut (themed `swaylock`), verify WrOS colours, Unifont, layout indicator and background image, verify Grimoire is hidden and unreachable, close and open lid to suspend/resume, verify `swaylock -f` confirmed lock before sleep, verify idle dim/screen-off (`swayidle`), unlock cleanly back to Grimoire.
- [ ] **Display controls:** verify `sunsetr` neutral day on fresh install, *Day temperature* warm-all-day mode, warmth preserved on the lock screen, preview/revert, and gamma reapply after lid wake and HDMI hotplug. Confirm `wluma` is off by default and manual brightness works.
- [ ] **Fallback and recovery:** force sway failure once and twice to verify automatic console TUI fallback with unsaved words intact; test live USB boot and encrypted install under sway; test offline/online update and Go back to rc33.
