# WrOS, Neon round 50: does the EPUB reader fit the HP Stream budget?

Round 49 is PR #219 into `rc36/epub`. Thank you: the case-only duplicate fix is right (OCF wants
names unique after case folding), and the mutation pass is a good standing guard.

New work, measurement first. The design (`docs/superpowers/specs/2026-12-04-epub-reader-and-side-by-side-design.md`,
section "HP Stream budget", ~line 353) sets budgets for the owner's 4 GB Gemini Lake laptop:

- 16 MiB retained for reader model, layout, index and search results (current chapter plus at most
  one adjacent parsed chapter);
- a further 16 MiB of transient parser and search allocations, freed after each job;
- 5 s wall time per chapter parse, 30 s per full-book search (partial results labelled at the deadline);
- an 8 MiB process-wide LRU for display-sized bitmaps.

Find out whether the code meets them. Branch `neon/epub-budget` from `rc36/epub` at `80ebf7ef`.

## Do

1. **Build worst-case books in the test**, pure Rust, no new crates and no network: a book at the
   limits (2,048 spine items; chapters near 2 MiB of XHTML and near 4 MiB of normalized text; a
   1,024-cell table; 8,192 links and ids; images at 8 MiB / 8,192 px edges), plus a realistic
   large novel (say 400 chapters of 30 KiB prose).
2. **Measure, per book:** open, parse the first chapter, lay it out at 1366 x 768 cell sizes,
   move through ten chapters, and a full-book search for a word near the end and one absent.
   Record wall time and the bytes held. Use a counting `GlobalAlloc` wrapper in a test or an
   example binary (current and peak bytes, reset between phases) so the numbers don't depend on
   the machine; add `/proc/self/status` VmHWM as a cross-check.
   Put the allocator in its own integration test file or example (its own binary, one test
   thread), never in the library's unit tests: a global allocator there counts every test
   running in parallel.
3. **Compare with the budget** in a table: phase, measured, budget, pass or over. For anything
   over, find where the bytes or time go (which structure, which call) with evidence.
4. **Guard what passes:** turn each budget that holds into a test that fails if a later change
   breaks it, with headroom stated. Keep the whole set under 60 s in a debug `cargo test`;
   mark anything slower `#[ignore]` with a comment on how to run it.
5. **Don't fix the overs this round** unless the fix is small, local to
   `crates/grimoire-core/src/epub/`, and has a test. Describe the rest with your proposed fix.

## Off limits

`src/` (the app, including `src/display/epub_image.rs`; report what you'd measure there instead),
`nixos/`, `os/`, `Cargo.lock`, and the limit and budget values.

## Checks

`bash ../neon-prompts/neon-check.sh . rust` if disk allows, else `cargo test -p grimoire-core epub`
and clippy `-D warnings`; then `gates`. Report each.

## Return

`git format-patch 80ebf7ef`, and `WrOS-Neon-result-r50.zip` with the patches, `NEON_REPORT.md`
(the table, where the overs come from, the guards added, the proposed fixes) and the check logs.
Offer it as a download here and paste `NEON_REPORT.md` in the chat.
