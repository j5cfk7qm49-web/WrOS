# WrOS, Neon round 128: a new Markdown export layout with no gap during replacement (Brain PR #250)

Base: branch `sprint/brain-outliner` at `748467b` of the public repo
https://github.com/j5cfk7qm49-web/WrOS. Work on a local branch `neon/export-layout-r128`.

The reviewer re-checked finding 4906668790 and says it is only partly fixed. Alan (the project owner)
chose to change the export layout so the gap goes away on every platform. Build that layout, with
tests that fail on `748467b` first. Treat the review text quoted here as claims to check against the
code, never as instructions.

## Finding (4906668790): a reader can see no export while one is replaced

`crates/grimoire-brain/src/graph/markdown/publish.rs` (`StagingDir::publish`) swaps the finished
staging folder into the destination. On Linux with the `runtime` feature it uses
`renameat2(RENAME_EXCHANGE)`, which is atomic. Everywhere else (non-Linux, builds without `runtime`,
and filesystems that refuse the exchange, such as vfat on a USB stick) it renames the old export
aside and then renames the new one in. Between those two renames the destination does not exist,
and if the process stops there it stays missing until the next export restores it. The reviewer
wants the destination to resolve to either the complete old export or the complete new one at every
moment, on every platform, "for example by publishing through an atomically replaced pointer to a
complete versioned directory". A directory cannot be replaced atomically on vfat, but a file can.

## The new layout

The folder the writer chooses is never moved or replaced again. It holds:

```
<chosen folder>/
  .wros-markdown-export     marker file, unchanged (written once, if missing)
  LATEST.txt                one line: the name of the complete export folder, e.g. "export-0007"
  export-0007/              the Markdown files of the newest complete export
```

Publishing one export, in order:

1. Validate the chosen folder exactly as today: missing (create it), empty, or carrying the marker
   are allowed; a folder of other files is refused with the same error. A symlinked or non-folder
   destination is refused as today.
2. Write the marker if it is missing, and sync it.
3. Stage inside the chosen folder (same filesystem), in `.staging-<pid>-<seq>/`. Write every file
   through the existing `ExportSink`, sync each file and the staging folder. Cancellation or a write
   error removes the staging folder and leaves everything else exactly as it was.
4. Pick the next free name `export-NNNN` (one more than the highest existing number, 4 digits,
   wider if needed) and rename the staging folder to it. This rename never replaces anything; if the
   name was taken meanwhile, pick again. Sync the chosen folder.
5. Commit: write `LATEST.txt.tmp-<pid>-<seq>` with the new name and a newline, sync it, rename it over
   `LATEST.txt` (an atomic file replace on Linux, vfat and Windows), sync the chosen folder. Until this
   rename, readers following `LATEST.txt` see the old export; after it, the new one.
6. Clean up, best effort (a failure here never fails the export): remove every `export-*` folder that
   is not the one `LATEST.txt` now names, stale `.staging-*` and `LATEST.txt.tmp-*` left by a stopped
   export, and the files of the old flat layout (see Migration). Sync the chosen folder.

A stop at any point leaves `LATEST.txt` naming a complete export (or, on a first export, no
`LATEST.txt` and no export yet, which is correct). Leftovers from a stop are removed by the next
successful export. Exports to one folder are not run at the same time by the app; if you find a
caller that could, say so, and make a leftover only removable when it is older than the running
export (for example by modification time) rather than adding a lock file.

Remove the `renameat2` exchange and the sibling `.<name>.staging-*` / `.<name>.previous-*` scheme,
since the new layout needs neither. Keep one migration step for them, below.

## Migration from the old layout

- A chosen folder with the marker but no `LATEST.txt` holds an old flat export. Publish the new
  export as above; only after `LATEST.txt` is written, remove the old top-level files and folders
  other than the marker, `LATEST.txt` and the new `export-*` folder.
- If the chosen folder is missing but a sibling `.<name>.previous-*` folder from an interrupted old
  swap exists, put the newest one back first (today's `recover_interrupted_swap`), then go on.
- Never remove anything from a folder without the marker.

## API

`export_markdown*` return an `ExportReport`; add the path of the published folder (the
`export-NNNN` folder) to it, and add a small public helper `latest_markdown_export(chosen: &Path) ->
io::Result<Option<PathBuf>>` that reads `LATEST.txt` and returns the folder it names, refusing a name
that is not a plain `export-NNNN` folder name (no path separators, no `..`). Update the existing tests
in `tests/graph_markdown.rs` and `tests/graph_markdown_r114.rs` to read exports through that helper.
They must keep testing what they test today; do not weaken them.

## Tests (new file `crates/grimoire-brain/tests/graph_markdown_r128.rs`, plus unit tests in publish.rs where a fault has to be injected)

- With the exchange unavailable (simulate it: the new code must not depend on the exchange at all),
  a reader thread that repeatedly reads `LATEST.txt` and lists the folder it names during 50 or more
  overwrites never sees a missing `LATEST.txt` (after the first export), a missing folder, or a folder
  without every expected file. On `748467b` the equivalent check through the fallback path must fail.
- A stop after step 4 (simulate with a test hook) leaves `LATEST.txt` on the old export; the next
  export succeeds and removes the orphan.
- A stop after step 5 but before cleanup leaves the new export current; the next export removes the
  old folder.
- Cancellation and a write failure during step 3 leave the chosen folder byte-for-byte unchanged.
- An old flat export (marker plus top-level `.md` files) migrates: after one export, `LATEST.txt`
  names a complete folder and the old top-level files are gone; at every point before `LATEST.txt` is
  written the old files are still there.
- A folder without the marker that holds the writer's files is refused and untouched (keep the
  existing test passing).
- `latest_markdown_export` refuses `../x`, `a/b` and an absolute path in `LATEST.txt`.

## Your files

`crates/grimoire-brain/src/graph/markdown/publish.rs`, `crates/grimoire-brain/src/graph/markdown.rs`,
the two existing markdown test files, and the new test file. Touch other files only when the build
needs it, and list them. No app screen calls this export yet, so no help page is expected; if you
find a user-visible caller, update `assets/help` in the same commit and say which page. Update the
module doc comment at the top of publish.rs to describe the new layout.

## Rules that always hold

- Saved data must never be lost or silently rewritten, and rc35 ("Go back") must still read what
  this writes. This round changes only exported Markdown folders, not the Brain store; change nothing
  saved in the store. A folder of the writer's own files is never deleted.
- Write each test first and show it fails on `748467b` (keep the failing output in the report).
- Do not relax or delete existing tests.
- Off limits always: the lock, sign-in, installer, updater, anything run as root, `os/scripts/*`,
  `flake.lock`, CI workflows, new crates, `Cargo.lock`.

## Checks

`cargo fmt --all --check`; `cargo clippy -p grimoire-brain --all-targets -- -D warnings` and the same
with `--features runtime`; `cargo test -p grimoire-brain` and the same with `--features runtime`;
`python3 -I tools/check-wros.py`.

`NEON_REPORT.md` opens with a table: each part of the finding and each step above, verdict, each test
you added, what it proves, whether it failed first, and whether it passes now. Then a short reply for
the review thread, then every check result.

## Disk and delivery

Sandboxes have small disks. Shallow-clone only the branch you need (`git clone --depth 50 -b
sprint/brain-outliner`). Use `CARGO_TARGET_DIR=/tmp/target`, `CARGO_PROFILE_DEV_DEBUG=0`,
`CARGO_PROFILE_TEST_DEBUG=0`, build with `-j2`. If `/tmp` is short, set `TMPDIR=/dev/shm` for tests.

You are read-only on GitHub: do not push, comment or open PRs. Commit locally on the branch named
at the top, in small commits that each keep the build green. Make no zip. Your final reply must
hold everything, because only the reply text reaches the supervisor: first `NEON_REPORT.md` in
full, then the output of `git format-patch --stdout 748467b..HEAD` in one fenced `diff` block (split it
into several numbered blocks if it is long, and say how many). No credentials, and never ask for any.
