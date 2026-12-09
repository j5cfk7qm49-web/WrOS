# WrOS, Neon round 59: three findings on #222

Round 58 is PR #225 (side-by-side tests). Thank you: the fake i3-ipc socket with command-shaped
window names is a strong test, and the list of what needs a live compositor is useful.

CodeRabbit and Greptile reviewed #222's tip (`749f01f2`) and found three things. Branch: keep working
on `neon/epub-pictures` (pull it; tip `749f01f2`). Commit on top.

1. **The offline Drive test's child script is broken** (`os/tests/test_backup.py:250`, from round
   55). The outer string turns `\n` into a real newline inside the child's quoted string, so the
   child exits with `SyntaxError`, and the test passes only because unknown errors are also labelled
   offline. Double the backslash in the outer string so the child receives a backslash and an n, and make the test prove the child actually wrote the network error
   (for example, assert the recorded reason, or a marker the child writes after the message).
2. **A GIF at the 3.5-million cap can still exceed scratch.** The worker holds the compressed input,
   the raw output (`logical w x h x 4`) and `GifDecoder`'s cropped frame buffer (`frame w x h x 4`)
   at once; the decoder's `max_alloc` is `SCRATCH - bytes.len()`, which ignores the raw output.
   For a 3500 x 1000 screen with a 3499 x 1000 first frame and a large compressed input, the total
   passes 32 MiB and the worker is killed (the text still shows, but it should be refused cleanly).
   Make the pre-spawn check and the worker account for all three: refuse GIF and WebP when
   `8 x source pixels + input bytes` (plus the decoder's table overhead you measured) exceeds
   `SCRATCH`, and set `max_alloc` to what is left after the raw output. Test with a large,
   incompressible GIF near the cap: refused before spawn, never killed.
3. **The help doesn't say it.** Add to `assets/help/40-read-an-epub.md`, where pictures are
   described: very large GIF and WebP pictures (and any picture over the limits) show their text
   description instead. Plain words, no numbers beyond what a writer needs. Keep the CLAUDE.md
   help style (short sentences, no em dashes).

Write the reply text for each of the four threads (two pairs are the same finding).

## Off limits

`src/app/`, `src/display/`, `src/ui_tests.rs`, `crates/`, `nixos/`, `Cargo.lock`, and the 32 MiB,
96 MiB and 500 ms limits. In the help file, touch only the pictures passage (Codex is editing the
quote section).

## Checks

`cargo test --test epub_pictures`, the `epub_image` unit tests, `python3 -m unittest
os/tests/test_backup.py`, clippy `-D warnings`, then `gates`.

## Return

`git format-patch 749f01f2`, and `WrOS-Neon-result-r59.zip` with the patches, `NEON_REPORT.md` (each
change, the four replies, the tests) and the check logs. Offer it as a download here and paste
`NEON_REPORT.md` in the chat.
