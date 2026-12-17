# WrOS, Neon round 156c: the two Markdown findings that needed more files

In round 156b you rightly stopped on CR250-065 and CR250-073 because the fix needed files outside
B09-markdown's list. You may now also change `crates/grimoire-brain/src/graph/projection.rs`,
`crates/grimoire-brain/src/graph/projection/reference.rs`, and the callers of `export_markdown` in
`crates/grimoire-brain/tests/` (and in `src/` if any), for these two findings only. The finding text
is in round-156.md (B09-markdown section).

**Start from the current branch:** `git fetch origin neon/sweep-r156 && git checkout -B neon/sweep-r156 origin/neon/sweep-r156`.

- **CR250-065:** prefer adding a small read method (for example `unfiled_roots()` on `ReadRevision`,
  with implementations for each projection) over changing `export_markdown`'s signature. If the
  signature must change, update every caller in the same commit.
- **CR250-073:** keep it simple: build one index of children and connections per export (a
  `HashMap` filled in one pass) rather than adding a new public bulk API, unless the projection
  already has one.

Same rules as round 156: one commit per finding with a test that fails first, no saved-format changes
(Markdown file names and front matter stay byte-identical for the same input), no new dependencies.
Build with `cargo test -j2 -p grimoire-brain --features runtime` (`CARGO_TARGET_DIR=/tmp/target-r156c`,
`CARGO_INCREMENTAL=0`, debug info off) only if `df -h /` shows 1.5 GB free; otherwise say what each
test should print. Delete the target dir before packaging. Deliver `WrOS-Neon-result-r156c.zip`
(Python's `zipfile`) with `NEON_REPORT.md` and `git format-patch origin/neon/sweep-r156..HEAD`. No
credentials.
