# WrOS, Neon round 65: two small review findings

Round 64 is pushed to #227 and its thread is resolved. Thank you; the function-scoped scan is
exactly what was needed.

Two branches, one patch set each.

## Part A: #218, verse indentation in quotes

Branch `neon/epub-quote` (PR #218, tip `4875a2e4`; pull it). CodeRabbit's finding on
`assets/help/40-read-an-epub.md:52`:

> A writer who selects indented verse sees the indentation in read, but not in the preview or the
> inserted block quote. `src/app/overlays/sources/quote.rs:244-259` (`block_segments`, the
> `Preformatted` arm) extracts the text runs without their indentation. Preserve the indentation,
> or tell writers that the quote omits it.

Check it against the code: does a verse line (`vline`) carry its indentation, and how does the
inserted quote reach the draft (inline and block forms)?

- **If indentation can be kept safely,** keep it in both the preview and the inserted quote, with a
  unit test. "Safely" means the draft's format still reads it as the same quotation: leading spaces
  must not turn lines into a code block or change the block quote.
- **Otherwise,** change the help so it doesn't promise more than it does. For example, say the quote
  keeps the words and line breaks but not verse indentation. Use the help's tone: casual, plain,
  short sentences, no em dashes.

Say which you chose and why. Keep `cargo test` for the quote code and the help tests in
`src/ui_tests.rs` passing.

## Part B: #229, a stale comparison image

Branch `neon/pdf-bakeoff-report` (PR #229, tip `2091b314`; pull it). CodeRabbit's finding on
`tools/pdf-bakeoff/run_render_bakeoff.py:224`:

> If someone reuses an `--out` directory after a successful run, a Hayro failure leaves the old
> `compare-01-latex-single.png` in place. The new report records the error, but the image shows
> the earlier run.

Remove each selected fixture's existing comparison PNG before evaluating it. Recreate it only when
both renders load. That also covers the early exit when the reference fails. Extend
`test_run_render_bakeoff.py` to seed a stale PNG and check it's gone after a failed render.

## Off limits

The lock screen, `src/display/`, `Cargo.lock`, `crates/grimoire-core/src/paths.rs`, and anything
outside the files these two findings name and their tests.

## Checks

Part A: the quote unit tests, `ui_tests` help tests, clippy `-D warnings`, then `gates`.
Part B: `py_compile` and the script's test.

## Return

`git format-patch` per branch (from `4875a2e4` and from `2091b314`), and
`WrOS-Neon-result-r65.zip` with the patches, `NEON_REPORT.md` (each finding: whether it held, what
changed, a reply for the thread) and the check logs. Offer it as a download here and paste
`NEON_REPORT.md` in the chat.
