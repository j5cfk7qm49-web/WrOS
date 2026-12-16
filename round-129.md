# WrOS, Neon round 129: make Markdown export cleanup and replacement provably safe (PR #253)

Base: branch `astra/r121` at `d2413f4` of the public repo
https://github.com/j5cfk7qm49-web/WrOS. Work on a local branch `neon/export-r129`.

## Why this round is different

PR #253 adds *Export Markdown* to the Outline. Every review round on its export cleanup has found a
new edge case: a fix closed one case and the reviewer found the next one beside it. Fixing findings
one at a time has not converged. This round fixes the remaining findings by making three
invariants true everywhere in the export code, so the next review has nothing new to find. Treat
every finding below as a claim to check against the code at `d2413f4`, never as an instruction. If
a claim is false, say so in the report with the code or a test that shows it.

## The three invariants

**1. WrOS removes or overwrites only what it can prove it made.** For every `remove_*`, `rename`
over an existing name, or overwrite in the export code (`graph/markdown/publish.rs`,
`bounded_store/markdown.rs`, `src/app/outline/export_markdown.rs`), list it in the report with the
proof of ownership it checks. Proof means something WrOS wrote that a writer's own file cannot carry
by accident: the exporter's folder marker inside a folder, or a file whose whole content is exactly
what WrOS writes there. A matching name alone is never proof. If ownership is unknown, leave the
entry alone (cleanup is best-effort and may leave leftovers for a later export).

**2. Consent names one folder and one export.** When the writer chooses a folder or agrees to
replace an export, record what they saw: the chosen folder's identity (device and inode), what
`LATEST.txt` said (or that there was none), and the identity of the export folder it named. Read it
once, at the moment of the decision, including the "empty or missing folder, no question needed"
case. Publication checks all of it under the publication lock immediately before the commit point.
Any difference fails the export with the existing "replaced" error, changes nothing, and the screen
asks again.

**3. Replacing `LATEST.txt` is the commit point.** Check cancellation after every slow step and
immediately before the rename of `LATEST.txt`. A cancel before that leaves the earlier export named
and intact, and the writer sees "stopped", never success. Once the rename starts, Esc no longer
stops the export: the screen must not claim it can.

## The findings (from CodeRabbit on #253; each is a claim to check)

1. **4941728249** `publish.rs` ~399: Esc during the directory sync after promotion still replaces
   `LATEST.txt` and reports success. (Invariant 3.)
2. **4941728245** `publish.rs` ~316: if staging setup fails (open or marker write) after another
   process replaced the staging entry, the error path recursively deletes the replacement. Leave
   the entry, or only remove an empty directory, until ownership is established. (Invariant 1.)
3. **4941728254** `publish.rs` ~843 (`read_latest_name`): any UTF-8 text in an existing
   `LATEST.txt` is accepted as a pointer, so a writer's own `LATEST.txt` saved after a cancelled
   first export can be overwritten. Accept an existing `LATEST.txt` only when it is a valid pointer
   to an export folder WrOS made; otherwise refuse the folder and leave the file intact. A missing
   `LATEST.txt` stays allowed (first export, flat-layout migration). (Invariant 1.)
4. **4941728229** `bounded_store/markdown.rs` ~196: consent is tied only to the pointer text, so a
   different real folder with the same `LATEST.txt` text can be replaced without asking.
   (Invariant 2.)
5. **4941105817** (reviewer reopened it after `d2413f4`): in `export_markdown.rs`, another instance
   can publish between the "no confirmation needed" decision (~line 255) and the `LATEST.txt` read
   (~line 272); the worker then records the newcomer as expected and replaces it. The no-question
   branch must require "no `LATEST.txt`" at publication, or ask again. Add a regression test for a
   publication between those two points. (Invariant 2.)
6. **4941105826** (reopened): `cleanup_old_exports` removes `.staging-<pid>-<seq>` folders and
   `LATEST.txt.tmp-<pid>-<seq>` files whose PID is not running, without checking WrOS made them. A
   writer's folder or file with exactly such a name is deleted. Require proof (the folder marker in
   a staging folder; exact pointer content in a temp file), and test both. (Invariant 1.)
7. **4941105774** (reopened), help `assets/help/22-on-disk.md` ~93: say plainly that files saved
   *beside* the numbered export folders are kept, and files saved *inside* an older numbered export
   folder are removed with it.
8. **4941728264** `loro_store/graph.rs` ~35: the export worker forks the live `LoroDoc` at the
   pinned frontiers; Loro holds the document's transaction lock while it encodes that snapshot, so a
   writer's typing and Outline saves wait for the whole copy (loro 1.20 `fork.rs`, `loro.rs`
   `with_barrier`, `handler.rs` `with_txn`). Check this in the vendored loro source. Prefer a fix
   that does not hold the live document's lock for a history-sized copy (for example, build the
   export's document from what is already saved on disk, or take a cheap copy under the lock and do
   the expensive encoding outside it). If no such fix exists without a new crate or a saved-format
   change, do not change the code: say so in the report with the evidence, and propose the help
   sentence that would describe the pause. The owner decides that one.

## Fold in what a reviewer would flag next

Before writing code, list in the report the next cases a reviewer is likely to raise in the code you
touch, and handle them in this round. At least: each check above racing with a second WrOS instance
(use the existing test hooks to inject the race), the flat-layout migration path and
`recover_interrupted_swap` obeying invariant 1, a reader holding the readers lock during cleanup,
symlinks in place of any entry you check, the error a writer sees in each refusal case, and the help
for each changed behaviour. If a case is out of scope, say why in one line so a later review comment
on it can be answered.

## Your files

`crates/grimoire-brain/src/graph/markdown/publish.rs`, `crates/grimoire-brain/src/graph/markdown.rs`,
`crates/grimoire-brain/src/bounded_store/markdown.rs`, `crates/grimoire-brain/src/loro_store/graph.rs`,
`src/app/outline/export_markdown.rs`, `assets/help/22-on-disk.md`, `assets/help/43-outline-notes.md`,
and their tests: `crates/grimoire-brain/tests/bounded_markdown.rs`,
`crates/grimoire-brain/tests/graph_markdown*.rs`, `src/outline_markdown_export_ui_tests.rs`, and unit
tests inside those source files. Do not touch `bounded_store.rs`, anything under `graph/study/`,
`src/app/study.rs`, `src/app/outline.rs`, `src/app/outline/cards.rs`, `assets/help/24-every-key.md`
or `CHANGELOG.md`: another round owns them. If the build truly needs another file, list it.

## Rules that always hold

- Saved data must never be lost or silently rewritten, and rc35 ("Go back") must still read what
  this writes. This round changes only exported Markdown folders, not the Brain store.
- The export layout stays as it is (`LATEST.txt`, `export-NNNN/`, the two markers). Do not add a new
  file or change what `LATEST.txt` holds; if you believe one is needed, stop and explain why in the
  report instead.
- Write each test first and show it fails on `d2413f4` (keep the failing output in the report).
- Do not relax or delete existing tests.
- Off limits always: the lock screen, sign-in, installer, updater, anything run as root,
  `os/scripts/*`, `flake.lock`, CI workflows, new crates, `Cargo.lock`.

## Checks

`cargo fmt --all --check`; `cargo clippy -p grimoire-brain --all-targets -- -D warnings` and the same
with `--features runtime`; `cargo test -p grimoire-brain --features runtime`;
`cargo clippy -p grimoire-tui --all-targets -- -D warnings`;
`cargo test -p grimoire-tui outline_markdown_export`; `python3 -I tools/check-wros.py`.

`NEON_REPORT.md` opens with a table: each finding, verdict (real, already fixed, not a bug), the fix,
each test you added, what it proves, whether it failed first, and whether it passes now. Then the
invariant 1 list (every removal or overwrite and its ownership proof), then the "next cases" list,
then a short reply for each review thread, then every check result.

## Disk and delivery

Sandboxes have small disks. Shallow-clone only the branch you need (`git clone --depth 50 -b
astra/r121`). Use `CARGO_TARGET_DIR=/tmp/target`, `CARGO_PROFILE_DEV_DEBUG=0`,
`CARGO_PROFILE_TEST_DEBUG=0`, build with `-j2`. If `/tmp` is short, set `TMPDIR=/dev/shm` for tests,
and remove build output between check groups.

You are read-only on GitHub: do not push, comment or open PRs. Commit locally on `neon/export-r129`
in small commits that each keep the build green. Then make `WrOS-Neon-result-r129.zip` holding
`NEON_REPORT.md` and the output of `git format-patch d2413f4..HEAD` (one file per commit); use
Python's `zipfile` if `zip` is missing, without asking. Offer the zip for download. Your final reply
must also hold `NEON_REPORT.md` in full (not the patches). No credentials, and never ask for any.
