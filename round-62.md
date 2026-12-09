# WrOS, Neon round 62: move the data-folder guard out of a shared file

Round 61 is good work. The child-process fix for the synced-book UI test is right, and your
`sessions.rs` analysis (same per-process path under the lock, only in `grimoire-core`'s own test
binary, never removed) is convincing. Thank you for spotting that `#[cfg(test)]` in a dependency
doesn't apply to `grimoire`'s tests.

One problem: `crates/grimoire-core/src/paths.rs` is a **shared file**. It also exists in upstream
Grimoire, and `docs/UPSTREAM.md` allows only bug fixes and small local changes in shared files,
because every WrOS line there is a conflict at the next upstream merge. Round 61 adds about 200
lines to it, including a change inside `set_data_dir`.

Branch: keep working on `neon/data-dir-tests` (tip `5c19adff`, your round-61 commit as applied; pull first). Commit
on top:

1. Take everything back out of `crates/grimoire-core/src/paths.rs`, so it matches `f9cbfdfc`
   exactly (`git diff f9cbfdfc -- crates/grimoire-core/src/paths.rs` empty). That drops the
   runtime check in `set_data_dir`. The source audit is enough.
2. Put the source-audit test in a new WrOS-only integration test file, for example
   `tests/test_isolation.rs` (new files are WrOS's own). Keep its positive and negative fixtures.
   It reads source files only, so it needs no crate internals; find the repository root from
   `env!("CARGO_MANIFEST_DIR")`.
3. Keep the `src/ui_tests.rs` change as it is (a bug fix in a shared file is allowed).

## Off limits

Everything except removing your `paths.rs` lines and adding the new test file.

## Checks

The new integration test, the synced-book UI test, `cargo test -p grimoire-core paths`, clippy
`-D warnings` on the workspace, then `gates`.

## Return

`git format-patch f9cbfdfc` (both commits), and `WrOS-Neon-result-r62.zip` with the patches,
`NEON_REPORT.md` and the check logs. Offer it as a download here and paste `NEON_REPORT.md` in the
chat.
