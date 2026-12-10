# WrOS, Neon round 67: bind #227's reviewed entries to the code around them

Your round 66 list landed on `neon/data-dir-tests` (PR #227). I added two entries for the new pair
tests' helper (`src/app/pair.rs`, `with_isolated_data_dir`) and merged `rc36/epub`; tip `db5176af`.
Pull it.

CodeRabbit's one new thread, `PRRT_kwDOVYH2zs7CHAhT`: an entry matches only the setter line's text.
If someone edits the helper so it no longer runs the setter in its own child process, but leaves the
setter line alone, the guard still passes. It's right. A reviewed entry should stop matching when
the code that makes it safe changes.

## The change (only `tests/test_isolation.rs`)

1. Every `REVIEWED` entry whose line is code (its trimmed text doesn't start with `//`) also carries
   a fingerprint of the **function that contains it**: a 64-bit FNV-1a hash, written in the test as
   a hex constant, of that function's text.
2. Find the function without parsing Rust, and fail closed:
   - start: the nearest line above the occurrence whose trimmed text starts with `fn ` or
     `pub fn ` or `pub(crate) fn `;
   - end: the first line after the start that is exactly that line's indentation followed by `}`;
   - hash every line from start to end inclusive, joined with `\n`, trailing spaces trimmed.
   If either end isn't found, or the occurrence isn't between them, report it and fail.
3. If the fingerprint differs, fail with the file, line, the enclosing `fn` line, and the current
   fingerprint, and tell the reader: "the code around this reviewed call changed; review its
   isolation again, then update the fingerprint in REVIEWED".
4. Comment-only entries (the explanatory comments and the doc comment in `paths.rs`) don't need a
   fingerprint.
5. Fill in the real fingerprints for today's code-line entries (`sessions.rs`, `timeline.rs`,
   `pair.rs`, `ui_tests.rs`), after checking that each function is still isolated as its comment says.
6. Fixtures: a listed setter passes; the same setter with a changed line elsewhere in its function
   (for example the child-process spawn removed) fails with the "review again" message; a setter
   whose function end can't be found fails.

Then a short reply for `PRRT_kwDOVYH2zs7CHAhT`: what changed, and which fixture covers it.

## Off limits

Everything except `tests/test_isolation.rs`. `crates/grimoire-core/src/paths.rs` stays as on
`f9cbfdfc`.

## Checks

`cargo test --test test_isolation --locked`, clippy `-D warnings` on the workspace, then `gates`.

## Return

`git format-patch` from `db5176af`, and `WrOS-Neon-result-r67.zip` with the patch, `NEON_REPORT.md`
(the change, each entry's function and why it's still isolated, the reply) and the check logs.
Offer it as a download here and paste `NEON_REPORT.md` in the chat.
