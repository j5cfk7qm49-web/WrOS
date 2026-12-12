# Graphical renderer trial

WrOS starts in the Wayland writing session on installed and live systems.
The other writing renderers are packaged for diagnostics.

| Session | `backend` in `~/.config/wros/session.json` |
|---|---|
| Wayland under sway | `wayland` or leave the file absent |
| Console | `console` |
| Native DRM and libinput | `drm-native` |
| Single terminal through Foot under sway | `foot` |
| OpenGL window under sway | `wgpu` |

The old stock value `drm` now selects Wayland. The choice takes effect at the
next sign-in. **Console session** at sign-in applies for one login. The launcher
keeps a first-frame marker and failure state for each compositor-backed
selection. If startup fails twice, turn **Graphical session** on in Display
to retry. See [Graphical screens](GRAPHICAL_SESSION.md).

The [measurement tool](../tools/graphical_trial.py) uses private demo projects
and homes. It records the first draw and process memory. Its Wayland key
test includes screenshot overhead and requires Grim. Non-headless runs
require an authenticated tty1. Physical display, latency, power use and
suspend need the [hardware checks](HARDWARE_CHECKLIST.md).

The [driven Rust suite](TESTING.md) uses headless sway for OpenGL. Current
NixOS VM coverage includes [Wayland writing](../nixos/tests/wayland-session.nix),
[multi-view graphical desk](../nixos/tests/desk-session.nix),
[Wayland lock](../nixos/tests/wayland-lock.nix) and
[console lock](../nixos/tests/console-lock.nix).

## History

The 2026-11-08 Debian renderer comparison and its executable identities remain in
the [measurement record](evidence/rc10-graphical-trial-current.json); Debian
lock regressions remain in the [lock record](evidence/rc10-lock-action.json).
The retained [Debian trial driver](../os/tests/graphical_session_vm.py) covers
the native DRM diagnostic. The historical Debian results describe those
builds.
