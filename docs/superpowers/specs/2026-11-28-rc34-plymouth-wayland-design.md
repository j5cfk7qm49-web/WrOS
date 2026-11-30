# WrOS rc34 Plymouth and Wayland Design

**Status:** approved decisions for rc34 (updated 2026-11-29).

## Why

WrOS maintains roughly 10,000 lines across native DRM graphics, raw input, greeter, lock screen and boot splash. The fixes in #104, #158, #165, #166 and #176 show the cost of owning display modesetting, input decoding and VT hand-offs across every screen on a small appliance.

In rc34, WrOS moves **every** graphical screen to Wayland under the already packaged Cage compositor, and moves boot progress and disk unlock to Plymouth in systemd stage 1. Grimoire, the greeter, the lock screen and the live installer all keep their existing Ratatui layouts and Unifont pixels by sharing **one** `wl_shm` Wayland presenter crate. The kernel-console TUI stays permanently as the safe fallback when Wayland is unavailable or fails.

## Decisions

These seven decisions are binding for rc34:

1. **All-at-once move to Wayland in rc34.** No piecemeal rollout and no opt-in release. The installed default switches to Wayland in rc34 itself, and all four graphical clients run under the packaged Cage (`nixos/pkgs/cage.nix`, `os/vendor/cage/`):
   - **Login screen:** `wros-greeter`, launched by `greetd` inside Cage on tty1 as `_greetd`.
   - **Writing session:** Grimoire, one full-screen client under Cage on tty1 as the writer.
   - **Lock screen:** `wros-lock-screen`, launched inside a dedicated Cage instance on tty8. Keep its security model: authenticated tty8 VT hand-off, PAM `vlock` stack, and fail-closed session termination on any ending other than a correct password. Credentials never reach Grimoire, and no writing frame or queued keystroke reaches the session while locked. Locking, sleep, restart and shut down behave as today apart from how the lock screen is drawn.
   - **Live ISO and installer:** the live writing session (`wros-live` on tty1) and the live installer (`_wros-installer` on tty7) run under Cage too. Keep all existing installer contracts: fresh-target guards, locked `_wros-installer` UID, cleanup limited to the captured target disk, and nonce-bound completion proof.
2. **Boot and disk unlock:** Plymouth in the installed system's systemd stage 1. `systemd-cryptsetup` uses Plymouth's password agent once all four keyboard layouts (QWERTY, Colemak, Colemak-DH ANSI, Colemak-DH ISO) are verified. The systemd text prompt stays available for recovery and wherever graphical input is unsafe.
3. **Permanent kernel-console TUI fallback:** reachable from GRUB (`wros.unlock=text` / `wros.session=console`) and the login screen's session switcher, and opened automatically whenever Wayland fails to start. This is the one non-Wayland path that stays permanently, and it must keep working on its own.
4. **Diagnostics retained in rc34, reviewed at rc35:** native DRM, Foot and `gui-wgpu` stay in the rc34 build as diagnostics only, used by nothing by default.
   - Native DRM: set `"backend": "drm-native"` in `~/.config/wros/session.json` (distinct from legacy `"drm"`, which upgrades to Wayland on rc34), or launch with `WROS_SESSION=drm-native`.
   - Foot: set `"backend": "foot"` in `~/.config/wros/session.json` (starts Cage with `foot --config=… -- grimoire`).
   - wgpu: set `"backend": "wgpu"` in `~/.config/wros/session.json` (starts Cage with `WROS_SESSION=wgpu grimoire`).
5. **Renderer:** the existing software Unifont raster (`soft_ratatui` + `wros_graphics::unifont`), presented through `wl_shm`. `wgpu` waits for the later PDF and page-view decision.
6. **Boot palette:** the latest saved palette applies to every retained, compatible installed generation. Each generation keeps its own firmware set (rc33's per-generation firmware sets and Go back stay unchanged).
7. **Display controls:** `sunsetr` warmth after a trial on the HP Stream 11, with a neutral day on fresh installs and a *Day temperature* setting for warmth all day (#173). `wluma` stays experimental and off unless explicitly enabled, with separate webcam consent (#177).

Also decided and in scope for rc34:
- **One shared Wayland presenter** (`crates/wros-wayland/`), used by Grimoire, `wros-greeter`, `wros-lock-screen` and `wros-installer` so their form, auth, power and editor logic stay intact.
- **#178 start-up continuity:** carry one WrOS welcome element through boot, login and the first page, show a short list of real milestones during boot, and use WrOS's own artwork.
- **#184 clickable bottom-bar indicators:** make volume, Wi-Fi, battery and clock on the upper bottom bar look clickable, **mock-ups first** before any UI code changes.
- **#185 mountless firmware sticks:** read firmware packages from a USB stick without mounting an untrusted filesystem in the kernel.

### Goals

- Ship every graphical screen (greeter, writing session, lock screen, live session, live installer) on Wayland under Cage with the same Ratatui layout and Unifont pixels.
- Boot installed WrOS through Plymouth with offline machine-local palette changes that never rebuild Nix or touch firmware bytes.
- Keep the kernel-console TUI working independently and reachable automatically on any Wayland failure.
- Preserve every security invariant across disk unlock, login, locking, sleep, updates and installation.

### Non-goals

- Per-theme day variants, PDF or page rendering, a full desktop environment, or night light on the lock screen.
- A new display manager, a new credential protocol, or changes to locking, sleep, restart, shut down or installer security policy.
- Plymouth shutdown or reboot splash screens (Plymouth is startup-only in rc34).
- Removing native DRM, Foot or wgpu before the rc35 review.

### Anti-goals

- **A failure anywhere in the Wayland stack must land the writer in the console TUI with their work, never at a black screen or a hung boot.**
- A splash covering a text password prompt.
- Credentials reaching Grimoire, or any writing frame or queued keystroke reaching the session while locked.
- A boot theme that can overwrite executable initrd content, make firmware disappear, or break boot when settings are missing or malformed.

## One shared Wayland presenter

Today `wros-greeter` and `wros-lock-screen` (`crates/wros-greeter/`, ~3,400 lines) draw Ratatui frames through `wros_graphics::init`, `grimoire` draws through `src/display.rs` (`wros_graphics::Screen` or `crate::window::Engine`), and `wros-installer` (`crates/wros-installer/src/main.rs:128`) draws through plain crossterm (`ratatui::try_init()`). Their application logic (`form.rs`, `transport.rs`, `power.rs`, PAM `vlock`, installer debconf protocol, Grimoire editor) does not need to change.

Create one small workspace crate, **`crates/wros-wayland/`**, reusing `wros_graphics::Pixels` (`soft_ratatui::SoftBackend<unifont::Unifont>`) and the Wayland/XKB crates already locked in `Cargo.lock` (`wayland-client`, `wayland-protocols`, `wayland-cursor`, `xkbcommon`, `calloop`):

- **Ratatui backend:** implements `ratatui::backend::Backend` over `wros_graphics::Pixels`. On `flush()`, copies the 24-bit RGB pixmap into an XRGB8888 `wl_shm` buffer from a bounded pool (2 buffers, never writing into an unreleased buffer), attaches, damages, requests a `wl_surface::frame` callback, and commits.
- **Sizing and scaling:** listens to `xdg_toplevel::configure` and `wl_output::scale` / `wp_fractional_scale` (integer buffer scale first), recomputes `(columns, rows)` from logical pixel size divided by Unifont's `8x16` cell, and derives pointer cell hit-testing from the same scale.
- **Input:** decodes `wl_keyboard` keymap via `xkbcommon` (keymap fd from Cage, key repeat via `wl_keyboard::repeat_info`, compose via `xkb_compose_state` using `WROS_PATH_X11_COMPOSE`), `wl_pointer` (motion, buttons, wheel, compositor cursor shape), and `wl_surface` focus gain/loss. Emits `ratatui::crossterm::event::Event` values so all four clients keep their existing event loops.
- **Readiness and lock hooks:** exposes a first-frame-committed callback (for `WROS_READY_FILE` and update probation) and `suspend()` / `service_locked()` / `resume()` (submits a cleared frame, drops all client events while locked, pumps Wayland pings without dispatching writing input, resets modifiers/repeat/compose on resume).
- **Clients using it:**
  1. `grimoire` (`src/display/backend.rs` adds `Backend::Wayland(Box<wros_wayland::Presenter>)`, selected when `WROS_SESSION=wayland`).
  2. `wros-greeter` (`crates/wros-greeter/src/main.rs` uses `wros_wayland::Presenter` when `WAYLAND_DISPLAY` is set, falling back to plain console crossterm when not).
  3. `wros-lock-screen` (`crates/wros-greeter/src/bin/wros-lock-screen/main.rs` uses `wros_wayland::Presenter` when `WAYLAND_DISPLAY` is set, falling back to text console `hold_text_vt()` when not).
  4. `wros-installer` (`crates/wros-installer/src/main.rs` uses `wros_wayland::Presenter` when `WAYLAND_DISPLAY` is set, falling back to `ratatui::try_init()` when not).

### Keyboard layouts and live preview under Cage

Today `os/vendor/cage/seat.c:392` compiles the XKB keymap once at device creation from `XKB_DEFAULT_*` environment variables, while `os/scripts/wros-keyboard` only runs `loadkeys` on the Linux console. That breaks live layout preview (`crates/wros-greeter/src/keyboard.rs` and `nixos/tests/keyboard-preview.nix`) under Cage unless Cage can reload its keymap.

How all four layouts (`qwerty`, `colemak`, `colemak-dh-ansi`, `colemak-dh-iso`) and preview keep working:
- `wros-keyboard` continues running `loadkeys` (so the console TUI and `keyboard-preview.nix`'s `dumpkeys` check keep working) **and** atomically writes the active layout name (`qwerty`, `colemak`, `colemak-dh-ansi`, or `colemak-dh-iso`) to a root-owned 0644 runtime file `/run/wros/keyboard-active` on `boot`, `preview`, `confirm`, `cancel`, and `rollback` (timer expiry).
- A small local patch to vendored `os/vendor/cage/seat.c` watches `/run/wros/keyboard-active` (or handles `SIGUSR1` sent by `wros-keyboard` to packaged Cage instances) and recompiles the XKB keymap (`layout = "us"`, mapped variant) for every keyboard group via `wlr_keyboard_set_keymap`, which pushes a new `wl_keyboard::keymap` fd to the active client (`wros-greeter` or `grimoire`).
- `crates/wros-greeter/src/keyboard.rs` stays unchanged in its state machine (`Preview`, `Confirm`, `Cancel`, 15-second revert timer, blocked auth while busy or unverified). Its `drain_input()` calls the presenter's event drain when on Wayland and `tcflush` when on console.
- Every Cage launcher (`greetd` greeter wrapper, `wros-session`, `wros-lock`, `wros-install-session`) also sets `XKB_DEFAULT_LAYOUT=us` and `XKB_DEFAULT_VARIANT` from `/etc/wros/keyboard.json` at startup so the first keystroke is already in the committed layout.

## Boot to writing, end to end

Every hand-off below names the current code it replaces, who owns DRM master and the active VT before and after, how the next stage waits, and what happens on failure.

| Stage & Hand-off | Before (DRM / VT owner) | After (DRM / VT owner) | Synchronization / Wait | On failure | Replaces |
|---|---|---|---|---|---|
| **1. GRUB to Stage 1** | Firmware / GRUB on UEFI framebuffer | Kernel KMS (`i915`/`virtio_gpu`/`bochs`/`simpledrm`) on tty1 | Kernel extracts main initrd then supplemental file (`/wros-firmware/...` + `/wros-plymouth/palette.v1`) before PID 1. | Missing/bad palette falls back to shipped default colours; text entry (`wros.unlock=text`) skips Plymouth. | `nixos/modules/boot.nix` (keeps GRUB menu, pending flag, text entry) |
| **2. Stage 1 unlock (Plymouth)** | Kernel KMS, tty1 | `plymouthd` holds DRM master on tty1; `systemd-cryptsetup` owns the LUKS request via Plymouth's ask-password agent | Stage-1 setup mounts ESP read-only, validates `/boot/wros-boot/{keyboard.json,boot-screen}` and `/wros-plymouth/palette.v1`, writes Plymouth's XKB/console layout and runtime theme script, then starts `plymouthd` before `systemd-cryptsetup`. | Esc, `boot-screen=text`, `wros.unlock=text`, bad layout, or Plymouth/DRM failure stops `plymouthd` and hands tty1 to `systemd-ask-password-console` with the loaded console keymap. | `wros-boot unlock`, ramfs passphrase hand-off (`crates/wros-boot/src/unlock.rs`), native initrd splash |
| **3. Switch-root & boot milestones** | `plymouthd` in stage 1 on tty1 | Same `plymouthd` carried across `switch-root` on tty1 | Fixed milestone units/hooks send plain messages (`Unlock the disk`, `Opening the disk`, `Starting WrOS`, `Opening sign-in`) via `plymouth display-message`; no unit names or secrets. | If `plymouthd` dies, boot continues normally; `plymouth-quit-wait` is bounded. | `wros-boot-splash.service` (`nixos/modules/boot.nix:304-328`) |
| **4. Plymouth to greeter Cage** | `plymouthd` holds DRM master on tty1 | `greetd` launches `_greetd` wrapper -> `cage -- wros-greeter` on tty1; Cage holds DRM master | One bounded release unit (`plymouth-quit.service` + bounded `plymouth-quit-wait.service`) runs `Before=greetd.service` so `plymouthd` releases DRM master and tty1 before `greetd` starts Cage. (Splash retention `--retain-splash` is used only if verified to release DRM cleanly on i915 without hanging Cage.) | If `plymouth-quit-wait` times out, force-stop `plymouthd` and let `greetd` proceed. If greeter Cage fails before painting a frame, wrapper restores tty1 (`KD_TEXT`, `K_UNICODE`) and runs `wros-greeter` directly on the console. | `wros-splash-handover` in `nixos/modules/session.nix:61-71`, `nixos/pkgs/greetd-handover.patch` |
| **5. Greeter Cage to writing Cage** | `_greetd` Cage holds DRM master on tty1 | Writer's `wros-session` runs `cage -s -- grimoire` on tty1; writer's Cage holds DRM master | After PAM succeeds, `wros-greeter` exits cleanly; `_greetd` Cage exits and releases DRM master and tty1; `greetd` waits for greeter process group exit, opens the writer's PAM/logind session on tty1, and execs `wros-session`. `wros-session` runs `wros-display prepare-compositor`, launches Cage, and Grimoire writes `WROS_READY_FILE` after its first `wl_surface::frame` callback. | If writer Cage exits before `WROS_READY_FILE`, `wros-session` increments failure counter, restores tty1 (`KD_TEXT`, `K_UNICODE`), and execs Grimoire in console TUI (`WROS_SESSION=console`). After 2 failures, stays in console until re-enabled in Settings. | Native DRM default in `os/scripts/wros-session:172-174` |
| **6. Writing Cage to lock Cage (tty8)** | Writer's Cage holds DRM master on tty1 | Lock Cage on tty8 holds DRM master and tty8 (`allow_vt_switch` off, no `-s`); writer's Cage is paused on tty1 | Grimoire saves/flushes, clears its Wayland buffer (`suspend()`), retires input dispatch, opens `/dev/tty1` for `pkexec wros-lock`, and enters `wait_for()` (`service_locked()`). `wros-lock` validates caller (`trusted_compositor` + tty1 active), disables SysRq, creates empty root-only `/run/wros-lock/unlocked`, switches to tty8, and starts `wros-console-lock.service` running an unprivileged tty8 Cage (no `-s`, via a dedicated logind/seatd session so Cage never runs as root) hosting `wros-lock-screen` (which holds a pre-opened fd to `/run/wros-lock/unlocked` passed by the root worker before privilege drop, or verifies via a root-owned helper socket, and stays `PR_SET_DUMPABLE=0`). Logind/libseat revokes tty1 Cage's DRM master and input devices as tty8 becomes active. | If tty8 Cage fails to start within a bounded window, `wros-lock` falls back immediately to the existing text-console `wros-lock-screen` (`hold_text_vt()`) on tty8, never returning unlocked. Any exit of `wros-lock-screen` or tty8 Cage without valid `UNLOCKED` proof causes `wros-lock` to fail closed and terminate the writing session (returning to `greetd`). | Native DRM drawing in `wros-lock-screen` (`crates/wros-greeter/src/bin/wros-lock-screen/main.rs:231-235`) |
| **7. Unlock (tty8 Cage back to tty1)** | Lock Cage holds DRM master on tty8 | Writer's Cage regains DRM master on tty1 | PAM `vlock` accepts password -> `wros-lock-screen` writes `unlocked\n` to its proof fd and exits 0 -> tty8 Cage exits cleanly -> `wros-lock` verifies `unlock_proven()`, switches active VT back to tty1 (`chvt 1`), restores SysRq -> logind/libseat restores DRM master and input to tty1 Cage -> Grimoire flushes stale keys/modifiers/compose, redraws, and reapplies session warmth (`sunsetr`). | If `unlock_proven()` is false or `chvt 1` fails, `wros-lock` kills the writing session cleanly. | Same `os/scripts/wros-lock` unlock path |
| **8. Sleep and resume** | Lock Cage holds DRM master on tty8 (input gated during `PreparingForSleep`) | Same Lock Cage on tty8 after wake | `wros-lock --suspend` starts and verifies tty8 lock readiness first, gates lock input during suspend, writes `/run/wros-lock/suspend`, and calls `systemctl suspend` via logind (which notifies NetworkManager and runs `systemd-suspend` guard `wros-lock assert-suspend`). On wake, tty8 remains active and locked until PAM succeeds; after unlock back on tty1, Grimoire redraws and reapplies `sunsetr` gamma once outputs are usable. | If lock readiness or `assert-suspend` fails, suspend is refused and the session stays locked or returns error cleanly. | `os/scripts/wros-lock:304-374`, `nixos/modules/guards.nix` |
| **9. Shut down and restart** | Greeter Cage or writing Cage on tty1 | Kernel shutdown console (no Plymouth) | Power action calls `systemctl poweroff` / `reboot`. Plymouth shutdown/reboot units stay masked/disabled in both stages so shutdown is fast and plain. | Standard systemd shutdown timeouts. | Existing `power.rs` and Grimoire Power menu |

## The live ISO and installer under Cage

**What changes:**
- `nixos/scripts/wros-live-session`: `[default_session]` launches the greeter Cage wrapper (`_greetd`) and `[initial_session]` launches `wros-session` as `wros-live` (which now runs Cage + Grimoire on tty1 instead of skipping Cage on live media; remove the `or self.live()` bypass in `os/scripts/wros-session:173`).
- `nixos/scripts/wros-install-session`:
  - `session_allowed` (`lines 140-150`) and `validate_caller` (`lines 495-502`): accept `Type=wayland` when `trusted_compositor(parent, UID)` proves Grimoire is a direct child of packaged Cage in the same tty1 logind session (matching `os/scripts/wros-lock:94-100,189-214`). Grimoire opens `/dev/tty1` for fds 0..2 when invoking `pkexec wros-install-session`, just as `src/console_lock.rs:165-171` does for `wros-lock`.
  - `worker()` (`lines 669-697`): launches `wros-installer` inside a dedicated Cage instance on tty7 running as `_wros-installer` (with its own seat/DRM access and `XKB_DEFAULT_*`, passing `--frontend-fd` through to `wros-installer` on the shared `wros-wayland` presenter). If tty7 Cage fails to start, falls back to plain console `wros-installer` on `/dev/tty7`.
- `crates/wros-installer/src/main.rs`: uses `wros_wayland::Presenter` when `WAYLAND_DISPLAY` is set, keeping `ratatui::try_init()` as the console fallback.

**What stays unchanged:**
- `nixos/modules/live.nix`: `WROS_LIVE` label, FAT32/ISO9660 `fsType = "auto"` mount (#132), `wros-live-rescue` text specialisation (`systemd.unit=wros-live-rescue.target` on tty1, no Cage/greetd), locked `_wros-installer` account (`uid < 1000`, `nologin`, `passwd -S` == `L`), reserved tty7 (`getty@tty7` and `autovt@tty7` disabled).
- All installer safety contracts in `nixos/scripts/wros-install-session`: `capture_storage_baseline` (exactly one unmounted writable target disk, `dev`/`size`/`diskseq` identity), `cleanup_target_stack` restricted strictly to `is_writable_target_block`, `UNSHARE` without private IPC (#136), nonce-bound `verify_nixos_completion_proof`, and refusing automatic `chvt 1` if the live Grimoire caller died.

## The fallback: console TUI at every stage

A failure anywhere in the Wayland stack must land the writer in the console TUI with their work, never at a black screen or a hung boot:

1. **Boot / Plymouth failure:** `wros.unlock=text`, saved `boot-screen=text`, bad layout, or Plymouth/DRM failure stops `plymouthd` and hands tty1 to `systemd-ask-password-console`. Stage 2 continues to `graphical.target`.
2. **Greeter Cage failure:** A thin greeter launcher script (`wros-greeter-session`, run by `greetd` as `_greetd`) starts `cage -- wros-greeter` with a ready-file check. If Cage exits before `wros-greeter` signals its first Wayland frame (or if `wros.session=console` / `wros.unlock=text` is set), the wrapper resets tty1 to `KD_TEXT` / `K_UNICODE` and execs `wros-greeter` directly on the console.
3. **Writing session Cage failure (at startup):** `wros-session` checks `WROS_READY_FILE` (written by Grimoire only after its first `wl_surface::frame` callback). If Cage exits before `WROS_READY_FILE` appears, `wros-session` increments the failure counter, calls `restore_console()` (`KD_TEXT`, `K_UNICODE`), and execs `grimoire` with `WROS_SESSION=console` and a plain notice (`FAILED_ONCE` or `FAILED_TWICE`). After two consecutive startup failures, WrOS stays in the console until re-enabled in *Settings › System › Display*.
4. **Writing session Cage crash (mid-session, after ready):** Grimoire's 2-second autosave and recovery journal (`~/.local/state/grimoire/` / `.grimoire/recovery`) already protect unsaved words. On Wayland disconnect (`BrokenPipe` / `EPIPE` / protocol error), Grimoire flushes its recovery file immediately before exiting so zero typed words are lost, and `wros-session` does **not** relaunch a second editor over an uncertain seat (returning cleanly to `greetd`, where the writer logs back in and recovers their words, or picks Console from the greeter).
5. **Lock screen Cage failure (tty8):** If tty8 Cage fails to start or dies before `wros-lock-screen` signals ready, `wros-lock` immediately starts `wros-lock-screen` in text-console mode (`hold_text_vt()`) on tty8 rather than unlocking or killing the session. Only if the text locker also fails (or is killed) does `wros-lock` fail closed.
6. **Live installer Cage failure (tty7):** If tty7 Cage fails before `wros-installer` connects on `--frontend-fd`, `wros-install-session` resets tty7 to text mode and runs `wros-installer` directly on `/dev/tty7`.

## One GRUB appender and two archives

Keep the per-generation hook (`append-initrd-secrets`) and published filename (`/boot/kernels/<system>-secrets`). The trailing file holds the rc33 firmware newc archive followed by a separately complete, 4-byte-aligned newc theme archive with its own `TRAILER!!!`.

- **Immutable vs mutable theme content:** the main initrd owns the Plymouth plugin, WrOS theme script template, fonts, logo and default colours. The only mutable members in the theme archive are directory `wros-plymouth` and regular file `wros-plymouth/palette.v1` (at most 512 bytes, carrying `accent`, `text`, `dim`, `border` and `warning` as 6-digit RGB hex). Stage 1 validates the palette and substitutes numeric colours into a runtime copy of the shipped script.
- **Producer and safety:** `wros-initrd-append build <toplevel> <GRUB temp path>` invokes `wros-firmware initrd` into a sibling temp file, generates the palette tail separately, and appends it before moving the candidate into place. On a bad or missing theme, it emits firmware alone. A firmware failure never publishes a theme-only archive; verified same-generation firmware reuse is authorized only by a root-only receipt (prefix length + SHA-256) on encrypted storage.
- **Settings refresh:** `wros-boot-settings` writes the palette tail and replaces only the verified tail on every retained, compatible installed generation (preserving firmware bytes identically), holding the lock order: update transaction lock -> GRUB writer lock (queue lock dropped first). Keeps the 64 MiB ESP reserve, keeps legacy `/boot/wros-boot/` copies for keyboard, screen choice and rc33 Go back, and never touches the main initrd or signed toplevel.

## Night light (#173), automatic brightness (#177), #178, #184 and #185

- **Night light (#173):** Trial pinned `sunsetr 0.12.2` under patched Cage on the HP Stream 11. Run `sunsetr` unprivileged inside the writer's Cage session as the single gamma owner per output (using `wros-display prepare-compositor` to release native gamma first). Derive offline solar schedules from `/etc/localtime` and a packaged zone-to-coordinates table (with a fixed local-time fallback and visible notice if zone data is missing). Expose *Day temperature* (neutral on fresh installs) and *Night temperature* in Display; equal warm values produce constant warmth all day, and upgraded rc33 warmth settings migrate to constant warmth. Keep the 15-second preview/Keep/revert contract and reapply after resume and output hotplug.
- **Automatic brightness (#177):** Trial pinned `wluma 4.10.0` with `capturer = "none"` and any local ambient light sensor. Treat missing sensor, unusable Vulkan on Gemini Lake, or missing backlight access as unavailable. Manual brightness via `brightnessctl` pauses/stops `wluma` first. Keep `wluma` off by default, and require explicit separate consent with a visible off switch before any webcam sensor is ever opened.
- **Start-up continuity (#178):** Share one WrOS welcome mark and palette across Plymouth, `wros-greeter`, and the first writing/welcome screen where space permits. Plymouth shows a short fixed list of real milestones (`Unlock the disk`, `Opening the disk`, `Starting WrOS`, `Opening sign-in`). A returning writer's document still opens directly with no extra dialog.
- **Clickable bottom-bar indicators (#184):** Design and produce static mock-up images (no app code yet) showing how Wi-Fi, sound, battery and clock on `InfoBar` (`src/app/overlays/bar/info.rs`) can look visibly clickable at 80x24 and 120x35 for owner review before implementation.
- **Mountless firmware sticks (#185):** Replace kernel `mount` in `import_stick_firmware` (`nixos/scripts/wros-update-engine.py:2203`) with a bounded userspace reader (e.g. reading FAT32/ISO9660/squashfs or raw partition images with unprivileged/sandboxed userspace tooling, or `mtools`/`unsquashfs` on read-only block devices) so reading firmware packages from a USB stick never invokes kernel filesystem parsers on untrusted media.

## Risks (ranked)

1. **Lock hand-off between two Cage instances (tty1 writer Cage to tty8 lock Cage).**
   - *Why it is highest risk:* Running Cage on tty8 requires seat/DRM access (`libseat` via logind or `seatd`), must **never** run wlroots/libinput as root, must disable Cage VT switching (no `-s`), must hold the root-only `PROOF` handle safely while `PR_SET_DUMPABLE=0`, and must gate libinput during suspend (since `KDSKBMODE(K_OFF)` on tty8 only silences the kernel console, not libinput).
   - *Mitigation:* Run tty8 Cage unprivileged under a dedicated seatd/logind session without `-s`; pass the pre-opened `PROOF` fd (or root-verified Unix socket) only to `wros-lock-screen`; gate lock input while `PreparingForSleep` is true; keep instant fallback to the proven text-console `wros-lock-screen` (`hold_text_vt()`) if tty8 Cage fails to start.
   - *Tested by:* `wayland-lock` VM (lock, wrong password, Ctrl+Alt+F1 blocked, killed locker, killed Cage, missing proof, suspend/resume, stale input, second monitor, tty8 Cage failure fallback) plus `console-lock*` regressions and Stream 11 lid-suspend tests.
2. **Input migration (four keyboard layouts, live preview, pointer scaling, media keys).**
   - *Why:* Moving from `wros-input` + kernel console keymaps to libinput + XKB inside Cage changes how Colemak, compose, live 15-second preview, and pointer hit-testing work. Stock Cage only reads `XKB_DEFAULT_*` at startup (`os/vendor/cage/seat.c:392`). Meanwhile `triggerhappy` (`nixos/modules/hardware.nix:94-104`) also reads `/dev/input/event*` for media/brightness keys and must not double-fire or fight Cage.
   - *Mitigation:* Patch vendored Cage to reload XKB keymaps when `wros-keyboard` updates `/run/wros/keyboard-active` (keeping `loadkeys` for console); test all four layouts in Plymouth, greeter Cage, session Cage and lock Cage; verify `triggerhappy` media keys do not produce duplicate events in Grimoire.
   - *Tested by:* `boot-unlock-login`, `keyboard-preview`, `wayland-session`, `media-keys`, and Stream 11 manual typing in Colemak/DH.
3. **Intel Gemini Lake (HP Stream 11) graphics under Cage.**
   - *Why:* QEMU `virtio_gpu` cannot reproduce i915 modesetting quirks, eDP panel resume timing, gamma LUT commits (`zwlr_gamma_control_manager_v1`), or multi-monitor hotplug on Gemini Lake.
   - *Mitigation:* Keep `wl_shm` software rendering (zero EGL/Vulkan in clients), keep `drm-native` diagnostic mode and permanent console fallback, and run a dedicated Stream 11 hardware pass before flipping defaults.
   - *Tested by:* Stream 11 hands-on checklist (cold/warm boot, lid suspend/resume, hotplug, gamma at day/night and after wake, key-to-panel latency).
4. **Memory on a 4 GB machine.**
   - *Why:* Running Cage + `wl_shm` double buffers for the writing session, and briefly a second Cage on tty8 during lock, adds RAM over native DRM (historical Debian-era reference: ~39 MiB native vs ~76.5 MiB Cage/Foot).
   - *Mitigation:* Bounded 2-buffer `wl_shm` pool sized to exact output pixels; single-client Cage with no desktop shell; measure total RSS/PSS and swap pressure on the Stream 11 during writing and lock/unlock.
   - *Tested by:* Stream 11 RSS/PSS measurement during editing, lock, and resume.
5. **Boot time and VT/DRM seam races.**
   - *Why:* Booting through Plymouth -> greeter Cage -> writing Cage adds two compositor startups and two DRM master hand-offs. A slow release or unguarded `plymouth-quit` can flash blank frames or stall tty1.
   - *Mitigation:* Explicit bounded `plymouth-quit-wait` before `greetd.service`; wait for greeter Cage process-group exit before starting `wros-session`; measure seam timing and blank frames on real hardware.
   - *Tested by:* `boot-seams`, `start-frames`, and Stream 11 high-frame-rate boot video.
6. **Boot storage, update deltas and ESP headroom.**
   - *Why:* Plymouth adds packages to the main initrd, which must stay under the 95 MB GitHub Pages per-file cap and leave at least 64 MiB free on `/boot`.
   - *Mitigation:* Keep Plymouth theme assets minimal and version-independent (`initrd-stable` check), keep palette changes in the tiny supplemental tail, and verify compressed delta sizes in `firmware-table` / `thin-update`.
   - *Tested by:* `initrd-stable`, `firmware-table`, `firmware-sets`, `firmware-set`, `thin-update`, `update-goback`.

## Qualification

Because everything switches together in rc34, **all** of these VM tests must pass before flipping defaults and shipping:

- **Existing VM tests (updated for Plymouth/Wayland):** `boot-unlock-login`, `unlock-waits`, `boot-seams`, `start-frames`, `keyboard-preview`, `console-lock`, `console-lock-text`, `console-lock-vlock`, `live-graphical`, `live-session`, `live-rescue`, `install-encrypted`, `media-keys`, `recovery-menu`, `firmware-set`, `thin-update`, `update-goback`, `update-apply-fails`.
- **New VM tests:**
  - `wayland-session`: real Cage + logind VT on QEMU DRM; verifies first painted frame (`wl_shm` Unifont pixels), Colemak and compose typing, pointer clicks/scroll, resize/scale, `sunsetr` single gamma owner, and automatic console fallback on Cage startup failure (1st and 2nd failure).
  - `wayland-greeter`: real Plymouth -> greeter Cage -> login -> writing Cage hand-off, greeter keyboard preview/revert under Cage, session switcher to console, power actions, and greeter Cage failure fallback to console greeter.
  - `wayland-lock`: real tty1 writing Cage -> tty8 lock Cage hand-off, wrong then right password, Ctrl+Alt+F1 blocked, killed locker/Cage fails closed, missing proof fails closed, suspend/resume with input gated, stale-key flush on return, second output, and tty8 Cage startup failure fallback to text locker.
  - `firmware-stick-mountless`: verifies #185 reads valid firmware packages from a USB stick image without calling kernel `mount`, and refuses bad hashes or symlink/traversal entries.
- **Non-VM checks:** `gates`, `python-suite`, `rust-suite`, `rust-suite-no-audio`, `rust-driven-suite`, `app-suite`, `firmware-table`, `firmware-lists-current`, `firmware-sets`, `helpers-no-fhs`, `initrd-stable`, `no-source-in-closure`.

### Hands-on HP Stream 11 checklist (before publishing rc34)

- [ ] **Boot and unlock:** cold and warm boot with QWERTY and Colemak passphrases; verify Plymouth prompt, wrong-then-right retry, Esc to text prompt, and `wros.unlock=text` entry. Record boot timings and seam flashes.
- [ ] **Greeter and login:** verify Plymouth -> greeter Cage hand-off, live keyboard preview and 15-second revert, Console session switcher, and Power menu (Restart / Shut down with no Plymouth shutdown splash).
- [ ] **Writing session:** verify crisp Unifont rendering, typing latency, sustained scrolling, pointer clicks, media/brightness keys (no double events), and idle/peak RSS/PSS on 4 GB RAM.
- [ ] **Lock and sleep:** lock screen on tty8 Cage, try Ctrl+Alt+F1/F2 (must stay blocked), close and open lid to suspend/resume, verify no typed keys leak during sleep, unlock back to tty1, verify writing resumes cleanly with no stale keys.
- [ ] **Display controls:** verify `sunsetr` neutral day on fresh install, *Day temperature* warm-all-day mode, preview/revert, and gamma reapply after lid wake and HDMI hotplug. Confirm `wluma` is off by default and manual brightness works cleanly.
- [ ] **Fallback and recovery:** force Wayland failure once and twice to verify automatic console TUI fallback with work intact; test live USB boot and encrypted install under Cage; test offline/online update and Go back to rc33.
