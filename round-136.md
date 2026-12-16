# WrOS, Neon round 136: Markdown export, three last Majors (PR #253)

Base: branch `astra/r121` of the public repo https://github.com/j5cfk7qm49-web/WrOS at `e749a2b1` or
later. Work on a local branch `neon/export-r136`.

## What and why

Rounds 129 and 135 fixed the export findings under three invariants (they still hold):

1. Remove or overwrite only what WrOS can prove it made.
2. Consent names one folder identity (device and inode), the LATEST content and the export identity,
   checked under the lock just before commit.
3. The LATEST.txt rename is the commit point, with a cancel check just before it.

CodeRabbit's review of `e749a2b1` found three more Majors. Each is real. Read the code on your base
for each before changing anything. Minor findings on the PR are out of scope for this round.

### A. Recording a file the export did not create (threads 4943793326 and 4941728245)

`StagingDir::write_file` in `crates/grimoire-brain/src/graph/markdown/publish.rs` checks whether the
name exists, then calls the sink. If another process creates that name in between, the sink's
`create_new` fails with `AlreadyExists` and leaves it alone, but `write_file` still records that
file's identity, and `Drop` later unlinks it.

Fix: record ownership from the file the exporter actually created. The sink's exclusive create
returns a handle; take the identity from that handle (for example, have the sink return the
created file's `(dev, ino)`, or `None` if it created nothing) and record it even when a later write
or sync on that handle fails, so cleanup still removes a file WrOS did create. Never record from a
path lookup.

Tests: `r136_a_foreign_file_created_between_check_and_create_new_survives` (use a `#[cfg(test)]`
hook between the check and the sink call to create the foreign file; the export fails and the
foreign file survives) and `r136_a_file_created_then_failed_write_is_cleaned_up` (WrOS's own file
is removed when its write fails). The first must fail on your base.

### B. `LATEST.txt` replaced by another program before the rename (thread 4943793356)

The publication lock stops another WrOS export, but not an ordinary save by another program. If
`LATEST.txt` is replaced after `inspect_owned_latest` validated it, the final
`rename(tmp, LATEST.txt)` overwrites the newcomer.

Fix it on Linux with `renameat2` (the `libc` crate is already a dependency; no new crate):

- When `LATEST.txt` must be absent: `RENAME_NOREPLACE`. If it now exists, refuse as replaced after
  choice; nothing is overwritten.
- When `LATEST.txt` must be replaced: `RENAME_EXCHANGE` the temporary pointer with `LATEST.txt`, then
  check that the file now at the temporary path is the one consent expected (same `(dev, ino)` as
  inspected, same content). If it is not, exchange back at once, so the newcomer returns to
  `LATEST.txt` untouched, and refuse as replaced after choice. If it is, remove it (it is the
  expected old pointer, inside the owned export folder).
- If `renameat2` is not supported (`EINVAL` or `ENOSYS`), refuse the export with a clear error
  rather than fall back to an unconditional rename. Keep the non-Linux build compiling; it is not a
  WrOS target.

Say plainly in the report what window, if any, remains, and why it cannot lose the newcomer.

Tests: `r136_b_latest_created_after_validation_is_kept` (absent case) and
`r136_b_latest_replaced_after_validation_is_restored` (replace case), each using a `#[cfg(test)]`
hook just before the rename to put a writer's file in place. Both must fail on your base.

### C. A prepared export after the Brain reopens (thread 4943793409)

`GraphHistoryPin` (`crates/grimoire-brain/src/storage.rs`) holds back pruning through an
`active_pins` counter owned by one `Journal`. If the Brain is dropped and reopened, the new `Journal`
starts at zero pins and its checkpoints can prune the files the pin still needs. A pin to a removed
checkpoint fails. Worse, a pin taken before the first checkpoint can read a journal range whose
files are gone and publish an export with notes missing.

Fix both halves:

- Share the pin count across `Journal` lifetimes for the same store directory in this process (for
  example a process-wide registry keyed by the canonical store root, holding the same
  `Arc<AtomicUsize>`), so a reopened `Journal` still skips `prune_before` while any pin is alive.
- Make `GraphHistoryPin::read` refuse an incomplete read: at pin time record exactly which journal
  update numbers it needs (`covered + 1 ..= journal_tail`, minus any that `Journal::open`
  quarantined, so record the list actually present), and at read time require every one of them,
  and the checkpoint slot if any, to be present. If anything is missing, return an error. The
  export must fail, never publish a partial index.

Tests: `r136_c_pin_survives_reopen_and_two_checkpoints` (prepare, drop the Brain, reopen,
checkpoint twice, then read; the read matches the pinned revision) and
`r136_c_pin_with_missing_journal_file_fails_instead_of_publishing` (remove a needed update file;
the read errors). Both must fail on your base.

## Your files

`crates/grimoire-brain/src/graph/markdown/publish.rs`, `crates/grimoire-brain/src/graph/markdown.rs`
(only the sink call), `crates/grimoire-brain/src/storage.rs` (pins only), and their tests
(`crates/grimoire-brain/tests/bounded_markdown.rs`, `graph_markdown*.rs`, unit tests beside the
code). Help: if a writer can now see a new refusal message, check `assets/help/43-outline-notes.md`
and `22-on-disk.md` still describe what happens, in plain words. If the build truly needs another
file, list it with the reason.

## Rules that always hold

- No saved-format change to the Brain (journal, checkpoints, commands). The journal's pruning rule
  stays as it is apart from the shared pin count.
- Never `remove_dir_all` on any path in production code. Never relax or delete existing tests.
- Off limits always: the lock screen, sign-in, installer, updater, anything run as root,
  `os/scripts/*`, `flake.lock`, CI workflows, new crates, `Cargo.lock`.
- List every remove, rename and overwrite your change adds or touches, with its ownership proof, in
  the same table format as round 135's report.

## Checks

`cargo fmt --all --check` (check only); `cargo clippy -p grimoire-brain --all-targets -- -D warnings`
and the same with `--features runtime`; `cargo clippy -p grimoire-tui --all-targets -- -D warnings`;
`python3 -I tools/check-wros.py`; `cargo test -p grimoire-brain --features runtime` (one target at
a time if disk is tight); `cargo test -p grimoire-tui --bin grimoire -- outline_markdown_export r129
r135 r136`.

`NEON_REPORT.md` opens with a table: thread, verdict, fix, tests, what each proves, failed first on
the base, passes now. Then the remove/rename/overwrite table, then the remaining-window note for B,
then a short ready-to-post reply for each thread, then every check result.

## Disk and delivery

Shallow-clone only the branch you need (`git clone --depth 50 -b astra/r121`). Use
`CARGO_TARGET_DIR=/tmp/target`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`, build with
`-j2`. If `/tmp` is short, set `TMPDIR=/dev/shm` for tests, and remove build output between check
groups.

You are read-only on GitHub: do not push, comment or open PRs. Commit locally on
`neon/export-r136` in small commits that each keep the build green. Then make
`WrOS-Neon-result-r136.zip` holding `NEON_REPORT.md` and the output of
`git format-patch astra/r121..HEAD` (one file per commit); use Python's `zipfile` if `zip` is
missing, without asking. Put `NEON_REPORT.md` inside the zip as well as in your reply. Offer the zip
for download. Your final reply must hold `NEON_REPORT.md` in full (not the patches). No
credentials, and never ask for any.
