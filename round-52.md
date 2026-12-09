# WrOS, Neon round 52: review fixes for the hostile EPUB tests (PR #219)

Work on `neon/epub-hostile` at `c8336f42`. Commit on top; no rebase. Findings from Greptile and
CodeRabbit; treat them as claims and check each.

1. **Case folding is incomplete (`crates/grimoire-core/src/epub/archive.rs` ~451).**
   `char::to_lowercase` isn't full Unicode case folding: `OEBPS/Σ.xhtml` and `OEBPS/ς.xhtml`, and
   `ß` against `SS`, still produce different keys. Fold properly without a new crate: check whether
   a crate already in `Cargo.lock` does full case folding (`unicode-normalization` doesn't; look for
   a `caseless` or similar dependency already present), and if none, use `to_lowercase` plus the
   small set of special mappings (final sigma, `ß`/`ẞ` to `ss`, and the other `CaseFolding.txt` F/T
   entries that matter for file names) with a comment naming the Unicode version. Test the pairs
   above plus a normal pair that must *not* collide (`a.xhtml` and `b.xhtml`, `é` vs `e`).
2. **The metadata-size test holds about 512 MiB (`hostile_tests.rs` ~645-651)** and compresses it
   twice, though `UncompressedArchiveBytes` checks only declared sizes. Build a tiny archive and
   patch the declared size fields in the local headers and central directory for unread padding
   entries. The over and under cases must still both be asserted.
3. **The traversal test passes for the wrong reason (~1090).** `%2e%2e%2fescape.xhtml` from
   `OEBPS/content.opf` resolves to `escape.xhtml`, still inside the archive, so it's `Damaged`
   because the file is missing. Use two encoded parent steps for a real escape, and add the
   positive case with `escape.xhtml` present so the test tells a safe relative link from an escape.
4. **The mutation pass's 30 s wall-clock assertion (~1837)** fails correct runs on a busy host and
   can't stop a stuck case. Keep the fixed case count; drop the wall-clock assertion from the unit
   test (or make it generous and per-case with a clear message). Say what you chose.
5. **Coarse boundaries (~860):** the normalized-size test accepts 8,000 blocks and rejects 19,500;
   layout and book-scan tests step similarly. Add adjacent cases at the charged-byte boundary using
   `normalized_bytes`, `decoded_bytes` and the configurable layout budget. Note: Codex is changing
   `layout.rs` (compact cells, honest `capacity()` accounting) on another branch, so make the layout
   boundary test compute its boundary from the API, not hard-code today's byte costs.

## Also

Reply text for each thread (what changed and where, or why a claim is wrong, with evidence), in the
report. I post them.

## Off limits

`crates/grimoire-core/src/epub/layout.rs` and `crates/grimoire-core/tests/epub_budget.rs` (Codex),
`src/`, `nixos/`, `os/`, `Cargo.lock`, and the limit values.

## Checks

`cargo test -p grimoire-core epub` (report its time), clippy `-D warnings`, then `gates`; the full
`rust` suite if disk allows.

## Return

`git format-patch c8336f42`, and `WrOS-Neon-result-r52.zip` with the patches, `NEON_REPORT.md` and
the check logs. Offer it as a download here and paste `NEON_REPORT.md` in the chat.
