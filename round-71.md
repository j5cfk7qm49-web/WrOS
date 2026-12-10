# WrOS, Neon round 71: stop the sway Grimoire before the console part of the EPUB VM test

Branch `neon/epub-console` (PR #230), tip `0fd8a1ba` (your round 69 applied). Pull it.

## What happened

Your Ctrl-K palette change works. In two VM runs (ci/vm-epub32 and ci/vm-epub33), the console
Grimoire on tty 3 received `find_action("read")`, but its status line said:

```
Could not open read · Another process already has the Brain open for writing
```

and it stayed in Write, so `wait_until_tty_matches("3", "Along the Estuary")` timed out. The
message comes from `crates/grimoire-brain/src/storage.rs:26` via `src/app/outline.rs:885`. The sway
session's Grimoire (started from `nixos/modules/sway.nix:59-60`) is still running when the subtest
starts the console one with `openvt`, and it holds the Brain's write lock. In a real WrOS session
only one Grimoire runs, so this is the test's setup, not a product bug.

## What to do (only `nixos/tests/epub-reader.nix`)

1. In the console subtest, before the `openvt` line, end the sway session's Grimoire cleanly.
   `src/shutdown.rs` handles SIGTERM by saving and exiting, so send it SIGTERM (to the right
   processes: the main window and the companion window if that's a separate process; check from
   the code and the test's own `sway -t get_tree` helpers). Then wait until no Grimoire process is
   left, with `pgrep -f '^[^ ]*/grimoire( |$)'` (Linux cuts `comm` to 15 characters, so use `-f`).
   The short-lived `grimoire --wros-reset-gamma` calls match too, which is fine to wait out.
2. Check what happens after that Grimoire exits: `sway.nix` and `os/scripts/wros-session`, and
   the test's node config (autologin or not). If the session restarts Grimoire on its own, it
   would take the lock again. In that case, stop the session in a way that doesn't restart it, and
   say in the report what you found.
3. Keep the draft checks honest: the earlier sway subtests' text must be on disk before the console
   part reads it. SIGTERM saves, but wait for the process to be gone before going on.
4. If the console Grimoire still can't open read, `wait_tty_or_dump` already prints tty 3; leave
   that as it is.

## Off limits

Everything except `nixos/tests/epub-reader.nix`.

## Checks

`py_compile` on the extracted `testScript` (replace `${...}` with a placeholder), and `gates`.
Any wrapper or helper you add must keep the driver's exact signatures (the driver type-checks the
script).

## Return

`git format-patch` from `0fd8a1ba`, and `WrOS-Neon-result-r71.zip` with the patch, `NEON_REPORT.md`
(which processes you stop and why, what the session does afterwards) and the check logs. Offer it
as a download here and paste `NEON_REPORT.md` in the chat.
