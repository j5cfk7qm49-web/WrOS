# WrOS, Neon round 66: a reviewed list for #227, and does the pair leak between projects?

CodeRabbit left seven threads on the round 64 scanner. They're all edge cases in parsing Rust by hand: comments between `fn` and its
name or between `set_data_dir` and `(`, raw C strings hiding a `/*`, const-generic braces taken for
a body, a setter placed before the child-process check, a too-broad exception for
`sessions.rs`, and repeated UTF-8 validation. Fixing each would invite more. Let's change the
design so none of them can matter.

## Part A: the reviewed list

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

## Part B: the EPUB VM test, "Remember the arrangement independently for each project"

With your round 63 fix, the switch back now finds a 60:40 top-bottom pair, but the next step fails:
`Super+2` doesn't move focus to the read pane. The tree at the failure is the restored pair with
focus still on Write (`wros.grimoire` 0.6, `wros.grimoire.companion` 0.4, splitv). The run combined
`rc36/epubsync` (`1b0cab9d`) with `neon/epub-console` (`1735cfa1`); the tree to read is that merge.

The timing is suspicious. From the test driver's log:

```
[356.25s] sending key 'ret'                       # creates "Tidal Field Notes"
[357.30s] novel.toml exists
[357.30s] swaymsg -t get_tree   -> wait_solo() passes on the first poll
[357.39s] ctrl-k, 'Open the project Grimoire'
[358.16s] sending key 'ret'
[358.17s] swaymsg -t get_tree   -> wait_pair("splitv", .60, focus=0) passes on the first poll
[358.29s] sending key 'meta_l-2'
          ... 20 s of polls, focus never reaches the read pane
```

The pair was "restored" within 10 ms of pressing Enter, which is too fast for a project switch,
a companion map and a sway layout. Two explanations to tell apart, with evidence:

1. **A product bug:** after switching to the new project (no saved pair), the desk re-opens the
   companion within about a second using the *previous* project's arrangement. Look at
   `Desk::tick` (`src/display/desk.rs`, the `use_project` block, `was_paired && Mode::Solo =>
   pending = true`, and the flight handling) and `pair::State`. Then the switch back may never have
   happened, and `Super+2` went to a project whose pair isn't really its own.
2. **A test timing problem:** the switch back is fine, and `Super+2` arrives before the restored
   desk is ready to take it.

Write a unit test that shows which it is (for example: a paired project, switch to a project with
no saved pair, tick several times, and assert no companion or flight with the old pair). Then:
- **Product bug:** fix it in `src/display/desk.rs` or `src/app/pair.rs` on a new branch
  `neon/pair-restore` from `rc36/epub` (pull it first), with that test.
- **Test problem:** fix the test on `neon/epub-console` (tip `1735cfa1`). In any case, make the
  test stronger: after switching to "Tidal Field Notes", stay solo for 2 seconds (poll throughout),
  and after switching back, confirm the window title or another sign that the "Grimoire" project
  is open before checking the pair.

## Off limits

Part A: everything except `tests/test_isolation.rs`; `crates/grimoire-core/src/paths.rs` stays as
on `f9cbfdfc`. Part B: the lock screen, `src/display/backend.rs`, `src/console_lock.rs`,
`Cargo.lock`, and anything beyond the desk, the pair state, the EPUB VM test and their tests.

## Checks

Part A: `cargo test --test test_isolation --locked`. Part B: the new unit test, and `py_compile` on
the extracted VM test script. Both: clippy `-D warnings` on the workspace, then `gates`.

## Return

`git format-patch` per branch (Part A from `597e7741`; Part B from the branch it lands on), and
`WrOS-Neon-result-r66.zip` with the patches, `NEON_REPORT.md` (Part A: the change, the reviewed
list and why each entry is safe, the seven replies; Part B: which explanation, the evidence, the
change) and the check logs. Offer it as a download here and paste `NEON_REPORT.md` in the chat.
