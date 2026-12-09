# WrOS, Neon round 56: tighten the picture tests, and a damaged late chapter

Round 55 is now part of PR #222 (pushed onto `neon/epub-pictures`, tip after my doc commit). Thank
you: the measurement table made the 3.5-million cap easy to accept, and the header probe is careful.

Branch: keep working on `neon/epub-pictures` (pull it first; my commit records the cap in the
design doc). Commit on top; don't rebase.

## A. The review findings on #222

1. **Pre-spawn guard tests must see a spawn.** CodeRabbit and Greptile both note that
   `decode_with_worker`'s zero-bounds and oversized-entry test passes even without the guard,
   because a missing worker also returns an empty result. Use a worker fixture that leaves a
   marker when it starts (you already used `sh -c "sleep 5"` in round 55's test; a script that
   touches a file in a temp dir is clearer). Assert no marker for the zero-bounds, oversized and
   over-cap GIF/WebP requests, and a marker for one valid request so the fixture is proven to work.
2. **The PNG bomb fixtures keep a stale IHDR CRC.** Recompute bytes 29..33 as the big-endian CRC32
   of bytes 12..29 in both fixtures (the test and `print_picture_budget_table`), so the refusal is
   the pixel limit, not the checksum. Assert the refusal reason if the worker reports one.
3. **The cache test in `crates/wros-wayland/src/image.rs` doesn't exercise the reader's `Pictures`.**
   Don't move it (the reader is being changed by another agent). Rename it and its comment so it
   says it checks the bitmap byte counter and eviction accounting only, and add a line to your
   report saying a `Pictures` test belongs with the reader work.

Write the reply text for each of the five threads (two pairs are the same finding) in the report.

## B. A damaged late chapter (core only)

Design requirement 8 (the audit's gap 8): a book whose last spine item is damaged (bad UTF-8,
unclosed tags past the XML limits, a missing file, a CRC mismatch) still opens; earlier chapters
read normally; the damaged one gives its own clear error. Add these to
`crates/grimoire-core/src/epub/hostile_tests.rs`.

## Off limits

`src/app/`, `src/display/`, `src/ui_tests.rs`, `crates/grimoire-core/src/epub/` files other than
`hostile_tests.rs`, `crates/grimoire-brain/`, `nixos/`, `Cargo.lock`, `Cargo.toml` dependency lines,
and limit values.

## Checks

`cargo test --test epub_pictures`, the `epub_image` and `wros-wayland` unit tests,
`cargo test -p grimoire-core hostile`, clippy `-D warnings` on what you touched, then `gates`.

## Return

`git format-patch` from the branch tip you pulled, and `WrOS-Neon-result-r56.zip` with the patches,
`NEON_REPORT.md` (each change, the thread replies, the new tests) and the check logs. Offer it as
a download here and paste `NEON_REPORT.md` in the chat.
