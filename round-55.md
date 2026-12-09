# WrOS, Neon round 55: worst-case GIF and WebP pictures, and EPUB Drive/USB tests

Round 54 is PR #223. Thank you: the shared-edition bug was a real one a writer would have hit,
and the fix is right. Your round 53 (PR #222) is still in review.

Two parts. Branch `neon/epub-pictures-2` from `neon/epub-pictures` (PR #222's branch, tip
`92ee29b7`), so part A builds on your round 53.

## A. Decode worst-case GIF and lossless WebP inside the worker's budget

Your round 53 found that an 8192 x 976 GIF and a transform-encoded lossless WebP (about 8 million
source pixels, inside the per-picture limits) are killed by the worker's 32 MiB scratch limit,
because those decoders keep a second full-frame buffer. The reader then shows the text
description. It's safe, but a picture inside the limits should show.

1. Measure first: peak memory for each codec at the worst case and at 4, 6 and 8 million pixels.
2. Then make one of these work, in order of preference:
   - decode GIF frame 0 without the second buffer (for example the `gif` crate's own decoder
     driven directly with `MemoryLimit`, reading only the first frame, and downscaling rows into
     the 2-million-pixel output as they come);
   - for WebP, the same if the `image-webp` decoder allows it;
   - if a codec can't be done within 32 MiB, a per-codec source-pixel cap (refused before the
     worker starts, with the same text fallback). Say what cap and why.
3. Do not raise the scratch, address-space or time limits, and do not add crates. If a crate
   feature is needed, say so and stop at the measurement.
4. Tests in `tests/epub_pictures.rs`: the worst-case GIF and WebP now decode, or are refused before
   spawning; the output stays at most 2 million pixels; frame 0 only for an animated GIF.

Also time the worst-case JPEG in a release build (`cargo test --release`, or a small bench). The
limit is 500 ms; your debug-build result was 680 ms.

## B. Drive and USB tests for EPUB import (`os/tests/test_backup.py`, Python only)

The design audit's gap 4. With the existing fake Drive (see
`test_epub_picker_lists_and_copies_one_file_from_local_fake_drive`):

1. a nested folder listing, then importing from a subfolder;
2. a download cancelled before publication, which leaves no partial file at the destination;
3. Drive offline or not linked: a clear refusal, nothing written;
4. duplicate and path refusals: the same name twice, and descriptors with control characters,
   Unicode look-alikes of `/` and a trailing `.`;
5. USB: removal during staging (the source file disappears or shrinks mid-copy) leaves no staged
   file and the mount released, if the service has a mount step you can drive in a test.

If one of these can only run in a VM, say so and skip it.

## Off limits

`src/app/`, `src/display/`, `src/ui_tests.rs`, `crates/` (other agents are working there),
`nixos/`, `Cargo.lock`, `Cargo.toml` dependency lines, and limit values.

## Checks

`cargo test --test epub_pictures` and the `epub_image` unit tests; clippy `-D warnings` on the
`grimoire` package; `python3 -m unittest os/tests/test_backup.py`; then `gates`.

## Return

`git format-patch 92ee29b7`, and `WrOS-Neon-result-r55.zip` with the patches, `NEON_REPORT.md`
(the memory table, what you changed, each new test and what it covers) and the check logs. Offer
it as a download here and paste `NEON_REPORT.md` in the chat.
