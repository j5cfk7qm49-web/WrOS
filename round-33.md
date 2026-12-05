# WrOS, Neon round 33: two more lock-test fixes

## 0. Tools and source

Same sandbox and rules as round 18. Fresh clone of the lock screen's branch, which now has your
round 29:

```sh
git clone --branch rc36/lockbuild --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros33
cd wros33 && git log --oneline -1   # "Fix the lock screen's VM tests and the two-output check"
```

Change only `nixos/tests/wayland-lock.nix` and `nixos/tests/wayland-lock-outputs.nix`. Never change
the lock itself. Codex checks your work; Claude reviews it.

## 1. The rerun on GitHub (your round 29 worked: the tests now build and run)

`console-lock`, `wayland-greeter` and `wayland-session` passed. Two failures remain (log excerpts by
Claude; you can't read the Actions logs without a token):

1. **`wayland-lock`**: the lock screen drew, but the check failed with
   `AssertionError: HroS - Locked`. Tesseract read `WrOS · Locked` as `HroS - Locked`. The lock design
   (`docs/superpowers/specs/2026-12-04-wros-locker-design.md`, the tests section) already says OCR
   misreads the `W` and plans to **pair OCR with a glyph check**. Make the assertion robust without
   making it meaningless: accept OCR that matches `Locked` and the rest of the title within a small,
   documented edit distance, **and** add a pixel/glyph check that the title's cells are drawn (compare
   the screenshot region against the expected Unifont glyphs, or check the title's known colour
   pixels in the expected cells). Keep the wrong-password and unlock checks exactly as strict.
2. **`wayland-lock-outputs`** (two displays) timed out waiting for `/run/user/1000/wros-session-ready`.
   The journal shows why: with your round 29 setup (`-device virtio-vga,id=wros-display-0` plus
   `-device virtio-gpu-pci,id=wros-display-1`, i.e. **two separate GPUs**), sway exits before drawing:
   `wros-greeter: wayland poll failed` then
   `wros-greeter-session: sway exited before first greeter frame; resetting console and falling back`,
   and the writing session never becomes ready. A laptop with HDMI is **one GPU with two connectors**,
   so test that instead: one `virtio-vga` (or `virtio-gpu`) device with `max_outputs=2`, with the
   second head **connected** at boot (find the QEMU and kernel way to do that headless: for example the
   virtio-gpu `edid=on` and per-output `xres`/`yres` properties, or `video=Virtual-2:1024x768e` on the
   kernel command line to force the connector on), and map the two screendump heads to that one
   device (`screendump … wros-display <head>`). Explain the choice and what you could not check.
   Also note in your report, for Claude, that sway failing with two GPUs could matter on a laptop with
   a second GPU (it doesn't block this round).

## What to return

`WrOS-Neon-result-r33.zip` offered as a download here: patches, `NEON_REPORT.md` (each cause, the fix,
what you ran, what you couldn't run). Also paste the report in the chat.
