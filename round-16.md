# WrOS, Neon round 16: Task 11, read firmware sticks without kernel mounts (#185)

## 0. Tools and source

Same sandbox as before (run the Rust tests in parts; say which you ran).

```sh
git clone --branch neon/base-r16 --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros
cd wros && git log -1 --format=%H   # must print e59c6aac456b56a833066b303cc79f7431995465
```

That is your round-15 work plus five test fixes of mine (below). Return patches made with
`git diff` against it, as before.

## 1. Rules

As in round 13 (section 1 of
https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/round-13.md). No `Cargo.toml`
or `Cargo.lock` changes; don't touch `nixos/pkgs/rust-packages.nix`. This round's code runs
**as root against untrusted input** (a USB stick anyone could have prepared), so it gets the
strictest review: every path, size and name from the stick is hostile until checked.

## 2. Round 15 results

All three patches applied, and your stall diagnosis was right: `wros-wayland` dropped a deferred
present when both SHM buffers were held. Everything passes on GitHub CI, including all four
`wayland-live` subtests (boot under sway; forced tty7 sway failure falls back to the console
installer and cancels cleanly; a full encrypted install through the tty7 sway installer in 80 s;
forced writing-sway failure falls back to the console). The test needed five fixes of mine,
worth knowing for any future VM test:

1. After the install, the backend asks a last note (`wros/complete`) and waits for Enter; the test
   must press it.
2. Opening the installer through Ctrl-K's palette didn't work at that point (the palette never
   opened); use the live prompt (Up, Enter) instead, and run anything that cancels the installer
   **before** the full install, while the disk is still blank.
3. A new live session needs `rm -f /run/greetd.run` before `systemctl restart greetd.service`, and
   **also** `rm -f /run/user/1000/wros-live-install-prompt`: `/run/user/1000` outlives a quick
   restart, so the old marker satisfies the wait.
4. `outcome.json` is written twice: by the worker (with `host_cleanup_verified: false`) and then by
   root's cleanup, which adds `"host_cleanup"`. Wait for `"host_cleanup":` before reading it.
5. OCR stays a record, never a gate.

## 3. Task 11 (#185)

Read the plan's Task 11 (`docs/superpowers/plans/2026-11-28-rc34-plymouth-wayland.md`), issue #185
if you can reach it, and `import_stick_firmware` in `nixos/scripts/wros-update-engine.py` with
everything it calls. Today it `mount`s the stick, a kernel filesystem driver parsing hostile media
as root. Replace that with a bounded **userspace** reader:

1. **Verify first, and report:** which userspace readers for the stick formats WrOS accepts
   today (find them in the code: FAT32, exFAT, ISO 9660, ext4, …) are already in the installed
   closure, and the closure and delta-size cost of any you'd add. Prefer what is already there
   (for example `mtools`, `libarchive`/`bsdtar`, `squashfs-tools`, `e2fsprogs`'s `debugfs`). If a
   format can't be read without the kernel, say so and refuse it with a plain message.
2. **Run the parser unprivileged and sandboxed.** Root opens the block device read-only
   (`O_RDONLY`, no follow, and the existing checks that it is a removable USB device), and passes
   only that fd to the reader, which runs as an unprivileged, sandboxed process (for example
   `systemd-run --pipe --wait` with `DynamicUser=yes`, `PrivateNetwork=yes`,
   `ProtectSystem=strict`, no capabilities, a tight `MemoryMax`, `TasksMax` and a timeout, or an
   equivalent you justify). The reader copies only the wanted file(s) into a fresh private
   directory with size caps.
3. **Trust nothing from the stick:** the firmware package must match exactly the store path,
   NAR SHA-256 and size listed in the running system's `wros-firmware.json` (as the current code
   requires); refuse symlinks, hard links, device files, `..`, absolute paths, and anything over
   the expected size, before root uses a byte of it.
4. **Never `mount`.** Remove the mount path completely for stick import.
5. **Tests first.** Python tests in `os/tests/test_nixos_update.py`: `import_stick_firmware` never
   calls `mount`; it reads a valid package from an unmounted image (build small FAT32 and
   ISO 9660 images in the test where the tools allow); it refuses a wrong hash, a wrong size, a
   symlinked entry and a `..` entry. VM test `nixos/tests/firmware-stick-mountless.nix` (add it to
   `flake.nix` checks): attach a prepared stick image, import firmware from it, and assert no
   `mount` of that device happened (for example from `/proc/self/mountinfo` or the journal) and
   the package landed verified. `firmware-set` and `helpers-no-fhs` must still pass.

If it doesn't all fit, finish the reader, its sandbox and the unit tests first; the VM test can
come next round. Say where you stopped.

## 4. Checks

`cargo fmt --all -- --check`, clippy `-D warnings`, the Rust tests (in parts), and
`python3 -m unittest discover -s os/tests -t os/tests`, unpiped. For each VM test you touched:
preamble plus `testScript` through `ruff check --select F --ignore F821`, no stray `''`,
`tr '\\0' '\\n'` for any environ read.

## What to return

`WrOS-Neon-result-r16.zip`: `patches/…` as before, `NEON_TESTS.txt` (`firmware-stick-mountless`,
`firmware-set`, `helpers-no-fhs`, plus any other you touched) and `NEON_REPORT.md` (files changed;
tests added and what each proves; the tools you chose and their closure cost; the sandbox and why
it is enough; every root code change line by line; what you ran with each result; what you
couldn't verify; candid risks).
