# WrOS, Neon round 61: no test may leave the shared data folder changed

Round 60 is on #225 (`37d7cdeb`) and your reply is posted. Thank you for the note on
`ui_tests.rs`: that's this round.

Branch `neon/data-dir-tests` from `rc36/epub` at `f9cbfdfc` (pull first).

`grimoire_core::paths::set_data_dir` changes a process-wide folder, and the test harness runs tests
in parallel threads of one process. Three places call it from tests:

- `src/ui_tests.rs:3896`, `a_synced_book_with_history_inside_offers_to_move_it_out`: sets it,
  then removes the folder at the end without restoring it. This is the one that broke #225's tests.
- `crates/grimoire-core/src/sessions.rs:1576`: check what it does and whether it races.
- `src/app/timeline.rs:438-442`: the `with_book` child-process pattern, already isolated (your
  model in round 60).

Fix:
1. Run the `ui_tests.rs` test in its own child process with its own temporary data folder, the
   same way as `with_book` (or reuse your round-60 helper if it fits without moving it; say which).
2. Check the `sessions.rs` caller. If it can race with another in-process test that reads
   `paths::data_dir()`, isolate it the same way. If it can't, say why.
3. Add a guard so this can't come back quietly: for example a test, or a `#[cfg(test)]` check in
   `set_data_dir`, that fails when it is called outside an isolated child process. Keep it small,
   and don't change `set_data_dir`'s behaviour outside tests.

## Off limits

`src/app/read/`, `crates/grimoire-core/src/epub/`, `src/display/`, `crates/wros-wayland/`,
`crates/wros-greeter/`, `nixos/`, `Cargo.lock`. In `src/ui_tests.rs`, touch only that one test
(Codex is working near the EPUB quote tests).

## Checks

The changed tests three times in a row, the whole `grimoire` binary's tests once with
`-- --test-threads=16`, `cargo test -p grimoire-core sessions`, clippy `-D warnings` on the
workspace, then `gates`.

## Return

`git format-patch f9cbfdfc`, and `WrOS-Neon-result-r61.zip` with the patches, `NEON_REPORT.md` (each
change, the guard, what you found in `sessions.rs`) and the check logs. Offer it as a download
here and paste `NEON_REPORT.md` in the chat.
