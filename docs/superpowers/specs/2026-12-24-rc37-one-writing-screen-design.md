# RC37: one graphical writing screen

Draft: not yet approved by the owner. The removal itself is approved (#270); how it is done here is
not.

## Intent

The writing app can draw in four ways. Writers use two: the Wayland desk under sway, and the plain
console when sway can't start. The other two were trials from rc10: drawing straight to the display
(`gui-drm`) and an OpenGL window (`gui-wgpu`). Each later slice of RC37 changes the desk, so every
renderer that stays has to be kept working through all of them.

**Goals:** the app draws under sway or on the console, and nothing else. A saved choice of an old
renderer still opens the desk.

**Non-goals:** changing how sign-in, the disk prompt, the lock or the installer draw. Changing what a
writer sees in Display.

**It has failed if** a laptop with an old session file doesn't reach the desk, or if start-up, the
text lock or the text login lose something they draw with.

## Who uses the shared code

| Code | Used by | What happens |
|---|---|---|
| `wros-graphics`: `kms`, `Screen` | `wros-boot` (disk prompt, loading), sign-in and lock when they run without sway | Stays |
| `wros-graphics`: `kms/cursor`, `pointer`, `pointer_focus`, `reclaim`, `with_text_size` | Only the app on native DRM | Removed |
| `wros-graphics`: raster, Unifont, clock | Every graphical screen | Stays |
| `wros-input`: the separate reader for terminal input | The console session | Stays |
| `wros-input`: `native` (libinput, XKB, seat) | Only the app on native DRM | Removed, with the `input` crate |
| `xkbcommon` | `wros-wayland` | Stays |
| `libdrm` | `wros-display-hw` (Warm screen on the console) | Stays |
| `src/display/window.rs`, `ratatui-wgpu`, `wgpu`, `winit`, `futures-lite` | Only the OpenGL window | Removed |
| `src/compositor_warmth*`: the colour worker | A `wgpu` session without the night light service, which the launcher never starts | Removed |
| `src/compositor_warmth*`: the reset to standard colours (`grimoire --wros-reset-gamma`) | The night light service, when it stops | Stays, as `src/standard_colours.rs` |

## What changes

1. **Session files.** `drm`, `drm-native`, `wgpu` and `foot` all mean the Wayland desk. If sway isn't
   there, or failed twice, the console opens as it does today. `console` still means the console.
2. **The app.** `Backend` has two kinds, `Tty` and `Wayland`. On the console the app draws through
   ratatui's own terminal backend. `WROS_SESSION=drm` is no longer read.
3. **Features.** `gui-drm`, `gui-wgpu` and `compositor-warmth` go. The Wayland window has no feature of its
   own: every Linux build has it. `grimoire --wros-renderers` reports `console` and `wayland`.
4. **Packages.** The Nix build drops both features and any library only they needed.
5. **Docs.** GRAPHICAL_TRIAL.md keeps its history and says the trial is over. The pages that offered the
   native session stop offering it.

## Tests

Each dropped test covers only a removed renderer. What it also happened to cover gets a test on a
renderer that stays:

- `live-graphical` (VM) checks that the native reader starts on slow media, and the arrow drawn without
  a cursor plane. Both go with the renderer. `wayland-live` already checks that the live desk keeps
  running, and now looks again after 30 seconds, as `live-graphical` did.
- `console-lock` (VM), step 10, locks from native DRM. The step goes. `wayland-lock` covers the picture
  coming back after a lock. The check that the same app is still running after the unlock moves to the
  console part of the test.
- `tests/colour_process.rs` and the worker's own tests go with the colour worker. The tests of the reset to
  standard colours stay.
- `os/tests/graphical_session_vm.py`, the Debian harness for native DRM, goes. Nothing has run it since NixOS.
- `wros-input`'s native tests go with the native reader. Its ownership tests stay for the terminal
  reader.
- The launcher's tests for the two backends become tests that old files open the desk, or the console
  when sway is missing.

## Report

What the change saves: crates in `Cargo.lock`, and the size of the packaged app before and after.
