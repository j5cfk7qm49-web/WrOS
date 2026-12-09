# WrOS, Neon round 53: does the EPUB picture path fit its budget?

Round 52 is applied to PR #219 as 7ea335a4 and the six threads are answered. Thank you; finding the
Unicode 16 folding table already in `epub_names` was a good catch.

Round 50 measured text; you listed the picture side as unmeasured. Do that now. The design
(`docs/superpowers/specs/2026-12-04-epub-reader-and-side-by-side-design.md`, limits table ~331 and
"HP Stream budget" ~353-370) says:

- per picture: 8 MiB inflated entry, 8,192 px per source edge, 8 million source pixels; output at
  most 2 million pixels, fitted to the displayed rectangle, four-byte pixels with checked maths;
- one decode job at a time in the `wros-epub-picture` worker: 32 MiB scratch including input,
  96 MiB address space, 500 ms wall time; at most one queued visible decode besides the running one;
- an 8 MiB process-wide LRU for display-sized bitmaps, including bitmaps held by live frames; pin
  what's visible this frame, evict oldest first, key by book hash, resource and output size, and
  release the book's entries on close.

Branch `neon/epub-pictures` from `rc36/epub` at `a65bc56a`.

## Do

1. **Hostile and worst-case pictures, built in the test** (no network, no new crates; use the image
   crates already in `Cargo.lock`): PNG, JPEG, GIF and WebP at 8,192 px edges, just over each limit,
   a decompression bomb (tiny file, huge declared size), a truncated file, an animated GIF, a CMYK
   and a 16-bit PNG, and a file whose type doesn't match its extension or media type.
2. **The worker** (`src/epub_image.rs`, `src/bin/wros-epub-picture.rs`, `src/epub_image/`): each case
   gives a typed refusal or a correctly fitted bitmap, never a panic or a hang, inside 500 ms and
   the scratch limit. Measure child VmHWM and wall time per case, and check that a timed-out job
   is killed and the next job still works.
3. **The LRU** (`crates/wros-wayland/src/image.rs`, `BITMAP_BUDGET`, `BITMAP_BYTES`): feed it a
   sequence of display-sized bitmaps and prove `BITMAP_BYTES` never exceeds 8 MiB, visible entries
   are never evicted before off-screen ones, entries at the same size are reused, and closing the
   book returns it to 0. If a frame's visible pictures alone exceed 8 MiB, say what happens (the
   design says keep excess figures as text).
4. **Table and guards:** a table of case, measured, budget and pass or over, like round 50. Turn
   what holds into standing tests (under 60 s in debug, slower ones `#[ignore]` with how to run them).
5. **Fix only small, local bugs**, each with a test, in the files above. Describe anything bigger.

## Off limits

`src/app/read/` (Codex is changing the reader and its worker), `crates/grimoire-core/src/epub/`,
`crates/grimoire-core/tests/epub_budget.rs`, `src/display/`, `nixos/`, `os/`, `Cargo.lock`, and
the limit and budget values.

## Checks

`bash ../neon-prompts/neon-check.sh . rust` if disk allows, else the closest cargo subset (the
`grimoire-tui` bin tests for `epub_image`, the `wros-epub-picture` bin, `wros-wayland` tests), clippy
`-D warnings`, then `gates`. Report each.

## Return

`git format-patch a65bc56a`, and `WrOS-Neon-result-r53.zip` with the patches, `NEON_REPORT.md` and
the check logs. Offer it as a download here and paste `NEON_REPORT.md` in the chat.
