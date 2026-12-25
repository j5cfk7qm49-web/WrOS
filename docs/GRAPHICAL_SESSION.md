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
saved another renderer (`drm`, `drm-native`, `wgpu` or `foot`). If sway is
missing it opens the console. **Settings › System › Display › Graphical session**
changes the next login. **Console session** at sign-in applies for one login.
See [Graphical session measurements](GRAPHICAL_TRIAL.md) for measuring a build.

## Font

The desk draws GNU Unifont's own 8×16 bitmaps, so text matches the console's font.
A 1366×768 panel holds 170×48 cells. A glyph wider than its cells is squeezed into
them and never covers its neighbours. A character Unifont lacks shows a box.
Symbols that Unifont draws two cells wide are fitted into one when WrOS is built.
[Font source and details](../assets/fonts/UNIFONT-SOURCE.md)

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

RC37 removed the native DRM/KMS writing screen and the OpenGL window. WrOS
writes under sway, or on the text console when sway can't start. The start,
sign-in and text lock screens still draw through DRM/KMS on their own.
`grimoire --wros-renderers` reports the screens a build has as JSON.

Results from Debian builds are in the [archive](archive/DEBIAN_QUALIFICATION.md#graphical-screens-rc10-to-rc13).
