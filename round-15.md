# WrOS, Neon round 15: drive the tty7 installer test by journal signals, not OCR

## 0. Tools and source

Same sandbox as before (run the Rust tests in parts; say which you ran).

```sh
git clone --branch neon/base-r15 --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros
cd wros && git log -1 --format=%H   # must print 448fbe951958fa3a24820fdf0f864040538a4fc3
```

That is your round-14 work (all three patches applied) plus one commit of mine in
`nixos/tests/wayland-live.nix`. Return patches made with `git diff` against it, as before.

## 1. Rules

As in round 13 (section 1 of
https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/round-13.md), no `Cargo.toml` or
`Cargo.lock` changes, and don't touch `nixos/pkgs/rust-packages.nix`. Code that runs as root gets
the full review. **Never log a password, a passphrase or any answer the writer typed**; log names
of steps only.

## 2. Results of round 14

All three patches applied, and I reviewed them: the live idle-lock change, the `video`/`render`
groups for `_wros-installer`'s sway and the screen-by-screen test are sound. On GitHub CI
everything passed (gates, every suite, the builds including the `grimoire-tui` tests, and the VM
tests `install-encrypted`, `live-graphical`, `live-session`, `live-rescue`, `helpers-no-fhs`,
`wayland-greeter`, `wayland-session`, `wayland-lock`, `wayland-seams`) **except `wayland-live`**,
three runs:

1. Your `wait_screen` timed out on the live install prompt although the screenshot shows it
   plainly ("Live session / Install WrOS to disk / Try it first", a small box over the busy
   Project Format page): one `get_screen_text()` pass read only the page behind it. I switched
   `wait_screen` to `"\n".join(machine.get_screen_text_variants())` (my commit).
2. With that, the live subtest passed. The installer subtest then started `_wros-installer`'s sway
   (it opened the DRM node this time, so your groups work; Mesa found only software rendering, so
   wlroots used pixman, which is expected in the VM), `wros-installer` connected and drew, and the
   ready file appeared. But the screen stayed on **"Preparing installation…"** for the whole
   45 s wait: the backend's first question (keyboard layout) never arrived. In round 13 the layout
   screen was up about one second after the ready file. Nothing in the journal says why.
3. Run unchanged, the **live** subtest failed again on OCR (last OCR read `"[\n\n[T\n\n1]"`).

So OCR is not a reliable gate for this test, and step 2 is an open question about the product.

## 3. What to do

1. **Give the installer's steps a journal trail.** In the installer backend
   (`nixos/scripts/wros-installer-backend`; read how it talks to the frontend) log one line per
   step to the journal: when it starts, when it sends each question to the frontend (the
   question's *name*, for example `keyboard-layout`, never its answer), when the install itself
   starts and ends, and any failure. Plain wording a person reading `journalctl` understands. This
   helps real installs on the laptop too, so it is product behaviour, not a test hook. Unit tests
   that the lines are written and that no answer or password ever appears in them.
2. **Find and fix the "Preparing installation…" stall.** With those lines, work out whether the
   backend started, whether it sent the first question, and whether the frontend received and drew
   it. Compare with round 13, where it worked: the differences are your round-14 changes (the
   sway child's groups via `setgroups`, the live module) and the test. Read the frontend's
   Wayland input/backend loop (`crates/wros-installer/src/main.rs`, around the
   `has_pending_input` wait) for a case where a backend message arrives but the screen isn't
   redrawn under Wayland. Say what you found and what you changed, with a test.
3. **Gate the VM test on signals, not OCR.** In `nixos/tests/wayland-live.nix`:
   - the live prompt: wait on `/run/user/1000/wros-live-install-prompt` (already there) and take
     a screenshot; OCR only printed, never asserted;
   - each installer step: wait for its journal line (`journalctl -b --grep …` in
     `wait_until_succeeds`), take a named screenshot, then send that step's keys;
   - keep the checks after the install (outcome file, target contents) and the forced tty7
     failure subtest.
   OCR may still be printed for the record.

## 4. Checks

`cargo fmt --all -- --check`, clippy `-D warnings`, the Rust tests (in parts), and
`python3 -m unittest discover -s os/tests -t os/tests`, unpiped. For each VM test you touched:
preamble plus `testScript` through `ruff check --select F --ignore F821`, no stray `''`,
`tr '\\0' '\\n'` for any environ read.

## What to return

`WrOS-Neon-result-r15.zip`: `patches/…` as before, `NEON_TESTS.txt` (`wayland-live`,
`install-encrypted`, `live-graphical`, `live-session`, `live-rescue`, `helpers-no-fhs`, plus any
new one) and `NEON_REPORT.md` (files changed; tests added and what each proves; the exact journal
lines and an example run of them; what caused the stall and what you changed; what you ran with
each result; what you couldn't verify; candid risks).
