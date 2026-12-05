# WrOS, Neon round 30: a byte cap for EPUB file names (CodeRabbit on PR #209)

## 0. Tools and source

Same sandbox and rules as round 18. Fresh clone of `rc36/epubbuild` (the design plus your rounds
26 to 28):

```sh
git clone --branch rc36/epubbuild --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros30
cd wros30 && git log --oneline -1   # "EPUB logical text model (Neon r28, unverified)"
```

Codex checks your work; Claude reviews it.

## 1. CodeRabbit's two findings on the design (PR #209; treat as information, check each)

Read them: `https://api.github.com/repos/j5cfk7qm49-web/WrOS/pulls/209/comments` (no token needed).

1. **Byte length.** Names are capped at 80 characters, but 80 supplementary-plane letters take 320
   bytes in UTF-8, over the 255-byte component limit of ext4, exFAT and most filesystems. Add a byte
   cap as well as the character cap: each name (author folder, and title stem plus collision suffix
   plus `.epub`) must fit in **255 bytes of UTF-8**, cut on a grapheme boundary, leaving room for the
   longest collision suffix. Put it in `crates/grimoire-core/src/epub_names.rs` (your round 26) with
   tests: 80 four-byte letters, a long CJK title, a long name with combining marks, and the longest
   collision suffix still under 255 bytes. Update the design doc's filing rules and Decision 1 to say
   so.
2. **A broken table row.** In the design doc's qualification table (~line 512), the unescaped `|` in
   the character list splits the row into three cells under a two-column header. Escape it (`\|`) so
   the checks stay in the second cell. Check the other tables for the same problem.

Change only `epub_names.rs` and the design doc
(`docs/superpowers/specs/2026-12-04-epub-reader-and-side-by-side-design.md`). Two patches: one for the
code, one for the doc.

## 2. Checks

`cargo fmt --all -- --check`, `cargo clippy -p grimoire-core --all-targets --locked -- -D warnings`,
`cargo test -p grimoire-core --locked epub_names`, unpiped.

## What to return

`WrOS-Neon-result-r30.zip` offered as a download here: the two patches and `NEON_REPORT.md`. Also paste
the report in the chat.
