# WrOS, Neon round 40: close the last gap in the Rust check

Round 39 was very close: with line tables and `cargo clean`, `rust` compiled the whole workspace on
your 5.4 GiB tmpfs and only ran out linking the `grimoire-app` test binary, and the four shipped
drvPaths were unchanged. Good work. Two more settings should close the gap, still without changing
what the checks test or anything that ships.

Keep working on your branch `neon/rust-suite-disk` (on top of `ed4abf1a`), add one commit, and keep
the round 39 commit as it is.

## The change

Same file, `nixos/pkgs/rust-packages.nix`, in `mkRustSuite`'s `checkPhase`:

1. **No debug info in the checks.** Change the two exports to `CARGO_PROFILE_DEV_DEBUG=0` and
   `CARGO_PROFILE_TEST_DEBUG=0`. A failing test still prints "panicked at file:line": Rust stores
   panic locations in the binary itself, not in debug info. Only symbol names in backtraces are lost,
   and the checks don't print backtraces. Fix the comment to say that, briefly and plainly.
2. **No incremental cache.** Add `export CARGO_INCREMENTAL=0`, with a short comment: the check
   builds once in a fresh sandbox, so cargo's incremental cache (large, in `target/debug/incremental`)
   is never reused.

Keep the `cargo clean` from round 39. Don't add other changes; if these two don't fit, the next
idea (the vendor directory) is mine to decide.

## Prove it

1. Check the four shipped drvPaths (`grimoire`, `wros-greeter`, `wros-boot`, `wros-installer`) are
   still the same as in round 39.
2. Run `bash ../neon-prompts/neon-check.sh . rust`, first on the `/tmp` overlay with `cores = 2`
   (no tmpfs). If that runs out of space, rerun with `NIX_BUILD_TMPFS=5500M` and `cores = 1`. Log
   disk and memory every minute as before. Don't stop early: a full pass will take a while.
3. If `rust` passes, run `driven`, `app`, `python`, then `gates`, with the setup that worked.
4. **Watch for stalls.** If a build runs longer than your turn allows, keep checking its log until
   it finishes rather than ending the turn on "waiting".

## Return

`git format-patch origin/development` (both commits), and `WrOS-Neon-result-r40.zip` with the
patches, `NEON_REPORT.md` (the drvPaths, a table per check: result, time, peak build dir, peak RAM,
setup used) and the logs, offered as a download here. **Also paste `NEON_REPORT.md` in the chat**
(last round the chat only had the zip).
