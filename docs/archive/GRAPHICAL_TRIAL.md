# Graphical session measurements

> History. [GRAPHICAL_SESSION](../GRAPHICAL_SESSION.md#measuring-a-build) has the parts still in use.

WrOS starts in the Wayland writing session on installed and live systems, and
opens the text console when that can't start.

| Session | `backend` in `~/.config/wros/session.json` |
|---|---|
| Wayland under sway | `wayland` or leave the file absent |
| Console | `console` |

Any other saved value (`drm`, `drm-native`, `wgpu`, `foot`) is from an older
version and selects Wayland. The choice takes effect at the next sign-in.
**Console session** at sign-in applies for one login. The launcher keeps a
first-frame marker and counts failed starts. If startup fails twice, turn
**Graphical session** on in Display to retry. See
[Graphical screens](../GRAPHICAL_SESSION.md).

The [measurement tool](../../tools/graphical_trial.py) uses private demo projects
and homes. It records the first draw and process memory. Its key test includes
screenshot overhead and requires Grim. Non-headless runs require an
authenticated tty1. Physical display, latency, power use and suspend need the
[hardware checks](../HARDWARE_CHECKLIST.md).

The [driven Rust suite](../TESTING.md) runs the Wayland window under headless sway. Current
NixOS VM coverage includes [Wayland writing](../../nixos/tests/wayland-session.nix),
[multi-view graphical desk](../../nixos/tests/desk-session.nix),
[Wayland lock](../../nixos/tests/wayland-lock.nix) and
[console lock](../../nixos/tests/console-lock.nix).

## History

RC37 removed the native DRM/KMS writing screen and the OpenGL window, which had
been kept for diagnostics. The 2026-11-08 Debian comparison of the renderers and
its executable identities remain in the
[measurement record](../evidence/rc10-graphical-trial-current.json); Debian lock
regressions remain in the [lock record](../evidence/rc10-lock-action.json). Those
results describe those builds.
