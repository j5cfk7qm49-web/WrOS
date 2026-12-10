# WrOS, Neon round 66: replace the isolation scanner with a reviewed list (#227)

CodeRabbit left seven threads on the round 64 scanner. They're all edge cases in parsing Rust by hand: comments between `fn` and its
name or between `set_data_dir` and `(`, raw C strings hiding a `/*`, const-generic braces taken for
a body, a setter placed before the child-process check, a too-broad exception for
`sessions.rs`, and repeated UTF-8 validation. Fixing each would invite more. Let's change the
design so none of them can matter.

## The task

Branch `neon/data-dir-tests` (PR #227, tip `597e7741`; pull it). Rewrite `tests/test_isolation.rs`
as a **fail-closed list of reviewed call sites**:

1. Walk the workspace's `.rs` files, as now. In each, find every occurrence of the identifier
   `set_data_dir`: a whole word, anywhere, **including comments and strings**. No parsing.
2. Skip only the definition in `crates/grimoire-core/src/paths.rs` (the `fn set_data_dir` line).
3. Every other occurrence must match an entry in a `REVIEWED` list in the test: the file path, the
   **exact trimmed line text**, and how many times that line may appear in that file. For each
   entry, add a comment naming the enclosing test or helper and why it's isolated (child process
   with its own folder, or the `sessions` per-process temp dir, as round 61 found).
4. Report any occurrence not in the list, and any list entry that no longer matches (stale), with
   the file and line number, and tell the reader to review the new call and add it to `REVIEWED`.
5. Keep the fixture tests, rewritten for the new rule: an unlisted call fails; a listed call
   passes; a mention in a comment fails unless listed; a listed line that disappears reports stale.

Delete the scanner code (`scan_functions_and_calls` and its helpers).

For each of the seven threads, write a short reply saying the scanner was replaced by a reviewed
list, why that case now fails closed, and which fixture covers it. The threads, in order:
PRRT_kwDOVYH2zs7CEg2W (UTF-8 revalidation), PRRT_kwDOVYH2zs7CEg2b (raw C strings),
PRRT_kwDOVYH2zs7CEg2t (comment before the fn name), PRRT_kwDOVYH2zs7CEg2x (comment before `(`),
PRRT_kwDOVYH2zs7CEg24 (const-generic braces), PRRT_kwDOVYH2zs7CEg2_ (setter before the child
check), PRRT_kwDOVYH2zs7CEg3G (the sessions exception).

## Off limits

Everything except `tests/test_isolation.rs`. `crates/grimoire-core/src/paths.rs` stays as on
`f9cbfdfc`.

## Checks

`cargo test --test test_isolation --locked`, clippy `-D warnings` on the workspace, then `gates`.

## Return

`git format-patch` from `597e7741`, and `WrOS-Neon-result-r66.zip` with the patch,
`NEON_REPORT.md` (the change, the reviewed list and why each entry is safe, the seven replies) and
the check logs. Offer it as a download here and paste `NEON_REPORT.md` in the chat.
