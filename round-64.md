# WrOS, Neon round 64: tighten the test-isolation guard (#227)

Round 63 was exactly right: the test had picked the Grimoire *theme*. Your one-line fix is on
`neon/epub-console`, the EPUB VM test is running with it, and the PDF fix is PR #229.

## The task

Branch `neon/data-dir-tests` (PR #227, tip `8abae4bc`; pull it). CodeRabbit's finding on
`tests/test_isolation.rs:38`:

> Parallel tests can still interfere while this guard passes. Put an unisolated test immediately
> before `src/ui_tests.rs:3883`. Its `set_data_dir` call falls within 35 lines of the existing
> test's `var_os`, `current_exe` and `"--exact"` markers, so the detector accepts it without any
> child-process branch.

Check it against the code. If it holds, make the guard look for those markers only inside the
**enclosing function** of each `set_data_dir(` call (the `fn` whose body contains the call, found
by brace matching from the `fn` line), or inside an isolation helper that function calls, rather
than a line window. Add a negative fixture with an isolated test and an unisolated test next to
each other, and check the unisolated one is rejected however close it is. Keep the existing
positive and negative fixtures passing.

## Off limits

Everything except `tests/test_isolation.rs`. In particular `crates/grimoire-core/src/paths.rs`
stays as it is on `f9cbfdfc`.

## Checks

`cargo test --test test_isolation --locked`, the synced-book UI test, clippy `-D warnings` on the
workspace, then `gates`.

## Return

`git format-patch` from `8abae4bc`, and `WrOS-Neon-result-r64.zip` with the patch, `NEON_REPORT.md`
(whether the finding held, the change, a reply for the thread) and the check logs. Offer it as a
download here and paste `NEON_REPORT.md` in the chat.
