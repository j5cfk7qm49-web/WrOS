# WrOS, Neon round 135: Markdown export, the last three ownership gaps (PR #253)

Base: branch `astra/r121` of the public repo https://github.com/j5cfk7qm49-web/WrOS at `65b5be08` or
later. Work on a local branch `neon/export-r135`.

## What and why

Round 129 fixed eight export findings on PR #253 under three invariants (they still hold):

1. Remove or overwrite only what WrOS can prove it made.
2. Consent names one folder identity (device and inode), the LATEST content and the export identity,
   checked under the lock just before commit.
3. The LATEST.txt rename is the commit point, with a cancel check just before it.

CodeRabbit re-reviewed and keeps three threads open. Each one is a real gap in invariant 1 or in its
tests. Read the code on your base for each before changing anything.

### A. Stale `LATEST.txt.tmp-*` files (thread 4941105826)

`remove_owned_latest_tmp` in `crates/grimoire-brain/src/graph/markdown/publish.rs` deletes a
dead-PID `LATEST.txt.tmp-<pid>-<seq>` whose content is a valid pointer. The content and identity
checks show the path still names the inspected file. They do not show WrOS created it: a writer's own
file named `LATEST.txt.tmp-4294967294-5` holding `export-0001\n` is deleted.

Fix it so that WrOS never deletes a temporary pointer file it cannot prove it made. Preferred: write
the temporary pointer inside a folder WrOS owns and marks (for example inside the new
`export-NNNN` folder or the staging folder), then rename it to `LATEST.txt` in the destination
(same filesystem, so the rename stays atomic), so no temporary pointer ever sits loose at the top
level and leftovers go with an owned folder. If that is not simple and safe, the fallback is to
stop deleting loose `LATEST.txt.tmp-*` files at all and leave them (they are a few bytes, left only
after a crash). Say which you chose and why. Old loose tmp files that earlier versions left must be
left alone either way.

Test: `r135_a_writer_file_named_like_a_tmp_pointer_is_kept` (exact case above: dead PID, exact
pointer content), failing first on your base.

### B. Staging setup race (thread 4941728245)

`StagingDir::create_for_with_consent` runs `create_dir`, then opens a `HeldFolder` on the path. If
another process replaces the folder in between, the handle can refer to the replacement. If that
folder has no marker, marker creation succeeds in it, and dropping the uncommitted `StagingDir` can
then delete the replacement folder's contents.

Fix it by binding cleanup to what the exporter actually made, not to the folder handle:

- Right after opening, check the folder is empty (a folder we just made is). If it is not empty, it is not ours: abandon it without writing or deleting anything and
  try the next staging name (or fail with a clear error).
- `StagingDir` records every entry it creates (name and `(dev, ino)` where available). Its cleanup
  unlinks only those entries, each checked against the recorded identity, then calls non-recursive
  `fs::remove_dir`. If that fails because something else is inside, leave the folder.
- Keep the marker check for cleanup of an earlier run's dead-PID staging folders as it is.

Tests: `r135_b_unmarked_replacement_between_create_and_open_is_left_alone` (replace the folder with an
unmarked one holding a file, between `create_dir` and the open; the file and folder survive), and
`r135_b_foreign_file_added_to_staging_survives_cleanup` (a file dropped into our staging folder by
someone else survives a failed or cancelled export). Both failing first. Use a test-only hook to run
code between the two calls if you need one, gated behind `#[cfg(test)]`.

### C. No-confirmation race through the UI (thread 4941105817)

The fix is in, but the regression test calls the backend directly. Add a test through the export
UI in `src/app/outline/export_markdown.rs` (see the existing `outline_markdown_export` and
`r129_f1_ui_*` tests for how they drive it): the writer picks a missing or empty destination, the UI
decides no confirmation is needed, then another export publishes into that destination before
commit. Assert the newcomer is kept untouched and the replace prompt (`ConfirmReplace`) appears.
Name it `r135_c_no_confirm_export_through_ui_asks_again_when_newcomer_arrives`. If it passes on your
base because the fix already works, say so plainly and keep it as a regression test.

## Your files

`crates/grimoire-brain/src/graph/markdown/publish.rs`, `crates/grimoire-brain/src/bounded_store/markdown.rs`
if needed, `src/app/outline/export_markdown.rs` (tests only unless the UI truly needs a change),
and their tests (`crates/grimoire-brain/tests/bounded_markdown.rs`, `graph_markdown*.rs`, the
outline export tests). Help: if what WrOS leaves behind after a crash changes, update
`assets/help/22-on-disk.md` in plain words. If the build truly needs another file, list it with the
reason.

## Rules that always hold

- No saved-format change to the Brain (journal, checkpoints, commands). The export folder layout may
  gain or move a temporary file only as described in A.
- Never `remove_dir_all` on any path in production code. Never relax or delete existing tests.
- Off limits always: the lock screen, sign-in, installer, updater, anything run as root,
  `os/scripts/*`, `flake.lock`, CI workflows, new crates, `Cargo.lock`.
- List every remove, rename and overwrite your change adds or touches, with its ownership proof, in
  the same table format as round 129's report.

## Checks

`cargo fmt --all --check` (check only; do not let `cargo fmt` rewrite files as part of the check);
`cargo clippy -p grimoire-brain --all-targets -- -D warnings` and the same with `--features runtime`;
`cargo clippy -p grimoire-tui --all-targets -- -D warnings`; `python3 -I tools/check-wros.py`;
`cargo test -p grimoire-brain --features runtime` (one target at a time if disk is tight);
`cargo test -p grimoire-tui --bin grimoire -- outline_markdown_export r129 r135`.

`NEON_REPORT.md` opens with a table: thread, verdict, fix, tests, what each proves, failed first on
the base, passes now. Then the remove/rename/overwrite table, then a short ready-to-post reply for
each of the three threads, then every check result.

## Disk and delivery

Shallow-clone only the branch you need (`git clone --depth 50 -b astra/r121`). Use
`CARGO_TARGET_DIR=/tmp/target`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`, build with
`-j2`. If `/tmp` is short, set `TMPDIR=/dev/shm` for tests, and remove build output between check
groups.

You are read-only on GitHub: do not push, comment or open PRs. Commit locally on
`neon/export-r135` in small commits that each keep the build green. Then make
`WrOS-Neon-result-r135.zip` holding `NEON_REPORT.md` and the output of
`git format-patch astra/r121..HEAD` (one file per commit); use Python's `zipfile` if `zip` is
missing, without asking. Offer the zip for download. Your final reply must also hold
`NEON_REPORT.md` in full (not the patches). No credentials, and never ask for any.
