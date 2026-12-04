# WrOS, Neon round 21: make VM test checks safe from broken pipes

## 0. Tools and source

Same sandbox and rules as round 18. Use a fresh clone of `neon/base-r19` (must print
`e1db4ae2b08547446f9ce19a7e08b4342f2c1945`). Read `CLAUDE.md` and `AGENTS.md` first. Return
patches; Codex checks them, then Claude reviews them.

## 1. Why

The NixOS test driver runs every guest command under `set -euo pipefail`. In a pipeline like
`journalctl -u cache | grep -q 'GET /nar/'`, `grep -q` exits at its first match; the writer on the
left then gets SIGPIPE (exit 141) once its output is bigger than the pipe buffer, and with
`pipefail` the whole command fails even though the text was there. This made `wayland-lock` and
`wayland-session` fail today (night-light-vm.nix, fixed in e7d79d19 by `grep -E … >/dev/null`,
which reads all of its input).

## 2. Do

In `nixos/tests/`, fix every command where a producer that can write more than a few KB pipes into
`grep -q` (or `grep -…q…`), `head` or anything else that may stop reading early. Known ones on the
base (check each, and look for others the same way, including `head -n1` after a long producer):

- `book-timeline.nix:236` (`receipts + " | grep -q ."`)
- `encrypted-disk.nix:153` (`loginctl list-sessions --no-legend | grep -q _greetd`)
- `install-encrypted.nix:187` (`mount | grep -q …`)
- `thin-update.nix:210` and `:237` (`journalctl -u cache… | grep -q 'GET /nar/'`)
- `wayland-greeter.nix:137` and `:146` (`printf '%s' "$inputs" | grep -qi colemak`)
- `wayland-session.nix:73` (`tr … < /proc/{pid}/environ | grep -qx …`)

Use `grep … >/dev/null` (or `grep -c`, or a here-string where the input is already a variable),
keeping each check exactly as strict as it is (same pattern, same flags apart from `-q`, same
negation). Small producers (a short variable, one environ file) are low risk: fix them the same way
for consistency, or leave them and say why. **Don't touch** `wayland-lock.nix`, `boot-seams.nix`,
`start-frames.nix`, `boot-unlock-login.nix` or `night-light-vm.nix`: others are changing them.

## 3. Checks

For each file you changed: extract the test script's Python and check it compiles
(`python3 -m py_compile`), and run `ruff check --select F --ignore F821` on it as in round 16. List
the VM tests Claude must run (each file's test).

## What to return

`WrOS-Neon-result-r21.zip` offered as a download here: `patches/0001-….patch` (round 18's
format), `NEON_TESTS.txt`, `NEON_REPORT.md` (every line changed, before and after, and every
pipeline you checked and left alone, with why). Also paste NEON_REPORT.md's text in the chat.
