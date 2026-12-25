# Graphical screens

Plymouth shows boot progress and the installed disk-unlock prompt. Its four
bars mark disk unlock, the root mount, the local filesystems becoming ready,
and the handoff to sign-in. While a step runs, a short block moves in its bar.
The disk prompt waits with the bars still. The login screen, writing desk and
live installer run full-screen under sway. Grimoire
and the login and installer screens share the Wayland presenter in
`crates/wros-wayland`. It draws Ratatui with Unifont's 8×16 bitmaps and uses
Wayland keyboard, compose and pointer events. Sway loads the keyboard layout
selected in WrOS and has no desktop shortcuts or launcher.

## Font

The desk draws GNU Unifont's own 8×16 bitmaps, so text matches the console's font.
A 1366×768 panel holds 170×48 cells. A glyph wider than its cells is squeezed into
them and never covers its neighbours. A character Unifont lacks shows a box.
Symbols that Unifont draws two cells wide are fitted into one when WrOS is built.
[Font source and details](../assets/fonts/UNIFONT-SOURCE.md)

## Lock, sleep and screen colour

[LOCK_AND_POWER](LOCK_AND_POWER.md) describes the lock on the desk, sleep and the lid.
Night light uses sway's own controls, so its warmth also reaches the lock screen. See
[WARM_SCREEN](WARM_SCREEN.md).

## Recovery and packaging

**WrOS (text start)** selects systemd's text disk-unlock prompt and opens the
text login and writing desk. Esc at the graphical disk prompt also opens the
text prompt. If sway cannot start, WrOS opens the console. Two failed writing
session starts keep it on the console until you re-enable it in Display. If
sway stops mid-session, Grimoire flushes its recovery journal and returns to
sign-in.

Changing the boot palette updates boot files without rebuilding the main
initrd. See [Start screen and rollback](NIXOS_UPDATES.md#7-start-screen-and-rollback-rc34-and-later).

RC37 removed the native DRM/KMS writing screen and the OpenGL window. WrOS
writes under sway, or on the text console when sway can't start. The start,
sign-in and text lock screens still draw through DRM/KMS on their own.
`grimoire --wros-renderers` reports the screens a build has as JSON.

## Which session starts

| Session | `backend` in `~/.config/wros/session.json` |
|---|---|
| Graphical desk under sway | `wayland`, or no file |
| Text console | `console` |

Any other saved value (`drm`, `drm-native`, `wgpu`, `foot`) is from an older version and
opens the graphical desk. **Settings › System › Display › Graphical session** changes the
next sign-in, and **Console session** at sign-in counts for one login. WrOS opens the
console when sway is missing or fails. After two failed starts, turn **Graphical session**
on in Display to try again.

## Measuring a build

[tools/graphical_trial.py](../tools/graphical_trial.py) times the first picture and
measures memory, with practice projects in a home folder of its own. Its key test includes
the time to take a screenshot, and needs Grim. On a real screen it needs a signed-in tty1.
What a real screen, battery and sleep do is in [HARDWARE_CHECKLIST](HARDWARE_CHECKLIST.md).
The comparison of the older renderers is [in the archive](archive/GRAPHICAL_TRIAL.md).

## Start screens without Plymouth

Plymouth draws the start screens. WrOS's own ones, in `crates/wros-boot`, run only where
`wros.boot.plymouth.enable` is off (`nixos/modules/boot.nix`). The stick's rescue entry
turns Plymouth off too, and uses plain text.

`wros-boot unlock` asks for the disk password and writes it once to a file in memory, which
`systemd-cryptsetup` reads. It is never written to the disk. Esc, a crash or a wrong password
leads to systemd's plain text prompt, after `wros-console-reset` has put the console
right. `wros-boot splash` then shows the start-up's progress until sign-in takes the
screen.

They take their colours from `/etc/wros/boot-theme.toml`, and Settings › System › Display ›
**Start screen** chooses between WrOS's screen and plain text, as with Plymouth. The design
and its history are [in the archive](archive/RATATUI_BOOT.md).

Results from Debian builds are in the [archive](archive/DEBIAN_QUALIFICATION.md#graphical-screens-rc10-to-rc13).
