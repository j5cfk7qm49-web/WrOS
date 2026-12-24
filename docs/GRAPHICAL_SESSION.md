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

Writing uses Wayland when there is no session file and when an earlier version
saved `"backend":"drm"`. **Settings › System › Display › Graphical session**
changes the next login. **Console session** at sign-in applies for one login.
See [Graphical renderer trial](GRAPHICAL_TRIAL.md) for diagnostic backends.

## Font (rc13)

The native session draws in GNU Unifont's own 8×16 bitmaps instead of
rasterising WrOS Mono (DejaVu Sans Mono) through cosmic-text. Pixels are the
font's pixels, so text matches the console's Fixed 8×16, which Debian builds
from Unifont. A 1366×768 panel holds 170×48 cells (it held 136×42). The startup,
login and writing screens share the 8×16 cell, since Unifont is crisp only at
its own size. A glyph wider than its cells is squeezed into them and never
paints its neighbours; a character Unifont lacks shows a box. Symbols
(U+2000-U+2BFF) that Unifont draws two cells wide but the layout gives one
are fitted into the cell at build time, scaled evenly so they keep their
shape; the 18 the interface itself uses are drawn by hand in the frame of
Unifont's own one-cell symbols. Letters of scripts drawn two cells wide keep
their height and are squeezed. Details and sources:
`assets/fonts/UNIFONT-SOURCE.md`. Previews: `docs/evidence/rc13-font/`
(1:1 and 2x screens, and `one-cell-sheet.png`: each one-cell drawing beside
Unifont's own and the earlier squeezed drawing).

## Native DRM diagnostic

The native renderer uses DRM/KMS and a separate libinput/XKB reader on tty1.
It restores the VT to text and retires the input reader before handing off
to the text locker. After unlock it opens a fresh reader and redraws the page.

Native devices are delegated through logind on the existing local tty1/seat0
session. The writer receives no input-group membership. Before lock, the child
closes every device and synchronously releases its seat controller; a killed or
failed native child cannot acknowledge safe retirement. On a VT switch it closes
devices and clears compose, modifier, drag and repeat state before resuming with
fresh device descriptors. The renderer reasserts its VT signals after each seat
acquisition and relinquishes them when handing back the console.

For an ordinary VT switch, the renderer acknowledges release, restores the
console and releases DRM master. It redraws on acquisition. Between modesets it
does not hold DRM master, so the existing narrow warm-screen helper can set
gamma.

## Lock, sleep and screen colour

The installed Wayland session shows WrOS · Locked with a clock and password
box in the writer's theme. The form shows the active keyboard layout and Caps
Lock. Sway covers the writing desk on every output and directs input to the
locker. If the locker crashes, sway holds that cover while WrOS restores the
form. After three failures, WrOS ends the session and returns to sign-in.
If the supervisor itself stops, a separate watcher ends the session while
sway still covers the desk. An oversized display can stay covered without a
form, freeing room for a form on another display. Use a display that shows
the password box to unlock.

After sway confirms the unlock, the supervisor asks sway to focus the writing
surface before it releases waiting callers. The locker can receive Wayland
object-deletion messages while it waits for the unlock confirmation. It waits
for the confirmation before reporting success. The supervisor logs any focus
request failure and completes the unlock. On a desk-initiated lock, Grimoire
keeps input that arrives with the restored focus while it waits for the
supervisor to exit. When the Lock helper reports successful unlock, Grimoire
first polls the Wayland connection without waiting. Focus loss in that batch
still clears provisional input, including any keys queued before the lock
screen took focus. Later input stays in order across paired-window focus
switches during display resume. For Sleep, the same helper reports that the
lock screen covers the desk, WrOS asks for sleep, and the helper stays until
that lock is unlocked. Grimoire resumes only then, with the same input check.

Manual, idle and suspend requests share a supervisor. The desk allows retries
before it requests sleep. The swayidle hook keeps its shorter readiness wait
while logind is preparing to sleep. Sway confirms coverage and the sleep
service verifies a fresh reply from the locker on that compositor.
The locker clears input and waits for logind to confirm the sleep cycle has
ended. It accepts fresh input as soon as sway completes the resume check.
The [console lock](CONSOLE_LOCK.md) uses a separate text screen on tty8.

Night light uses sway's output controls, so its warmth also reaches the
lock screen. See [Warm screen](WARM_SCREEN.md).

## Recovery and packaging

**WrOS (text start)** selects systemd's text disk-unlock prompt and opens the
text login and writing desk. Esc at the graphical disk prompt also opens the
text prompt. If sway cannot start, WrOS opens the console. Two failed writing
session starts keep it on the console until you re-enable it in Display. If
sway stops mid-session, Grimoire flushes its recovery journal and returns to
sign-in.

Changing the boot palette updates boot files without rebuilding the main
initrd. See [Start screen and rollback](NIXOS_UPDATES.md#7-start-screen-and-rollback-rc34-and-later).

The NixOS package includes `gui-drm`, `gui-wgpu` and `audio`.
`grimoire --wros-renderers` reports compiled renderer features as JSON.

## Debian qualification history (rc10–rc13)

The retained Debian release VM chain accepts `--bootscreen` to include graphical unlock,
loading/login handoff, writing, VT switching, lock, renderer SIGKILL and text
recovery after the saved-system update and feature checks. Its screenshots use
exact glyph atlases from `cargo run -p wros-graphics --example font_atlas`.
Set `WROS_NATIVE_FONT` to the startup atlas. Generate the writing atlas by adding
`-- --writing` to the command and set `WROS_NATIVE_WRITING_FONT` to that PPM file.

These runs do not qualify a NixOS release; current check definitions are in
`nixos/tests/`.

The [native input qualification record](evidence/rc10-native-input.json) retains
the isolated installed-VM checks for physical Colemak, compose, live layout
changes, repeat, cursor pixels, device retirement on VT switches, two locks,
suspend/wake and reader-crash recovery. The input milestone's native run is
`graphical-drm-20261108T123102Z`. Foot passed the lock/suspend regression. OpenGL
passed a 12-lock stress run. A later controlled regression reproduced a second
lock refused while the post-login health query was busy. The Lock row now shows
that it is waiting and becomes actionable after the request finishes.
[The follow-up record](evidence/rc10-lock-action.json) keeps the red/green checks
for [#101](https://github.com/j5cfk7qm49-web/WrOS/issues/101), including six locks
and suspend/wake. Earlier failed results and full software-check failures remain
in the input record.
