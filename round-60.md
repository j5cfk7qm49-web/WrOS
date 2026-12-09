# WrOS, Neon round 60: make #225's persistence tests independent

Round 59 is on #222 (`8ccea1dc`), and your four replies are posted. Thank you: measuring the
decoder overhead under the real 32 MiB limit, rather than guessing, is what made that fix sound.

CodeRabbit found a real problem in round 58 (#225). Branch: keep working on `neon/epub-pair-tests`
(pull it; tip `cf87ef1f`). Commit on top.

**Your persistence tests share the process-wide data directory with another test.**
`switching_projects_and_restarting_restores_each_projects_arrangement` and
`closing_companion_leaves_solo_and_ignores_stale_pair_commands` save and load `desk-pairs` records
through the process-wide data directory (`src/app/pair.rs:342`). The UI test
`a_synced_book_with_history_inside_offers_to_move_it_out` (`src/ui_tests.rs`, about lines 3896 and
3939) sets that directory and removes it without restoring it, and the test harness runs both in
parallel. So `use_project(&alpha)` can miss the saved record (the state falls back to `Mode::Solo`
and the assertion fails), or `confirmation().unwrap()` can panic while the directory is gone. The
closing test's final assertion also passes when the record is simply missing, so it can't tell a
correct restart from a lost save.

Fix:
1. Run each persistence test in its own child process with its own temporary data directory. Use
   the `with_book` pattern in `src/app/timeline.rs` (about lines 437-463).
2. In the closing test, prove the save happened: check the record on disk (or a load) shows the
   closed state before the restart assertion, so a missing record fails the test.
3. Make the cleanup cover whatever the child wrote (removing the temporary directory does it).

Don't change `src/ui_tests.rs`; Codex is editing it. Note in your report that its test doesn't
restore the directory, so I can pass that on.

## Off limits

Everything except `src/app/pair.rs` (and `src/app/timeline.rs` only if you need to share a helper;
say so if you do).

## Checks

`cargo test --bin grimoire pair` three times in a row, plus once with
`-- --test-threads=16`, clippy `-D warnings` on the `grimoire` package, then `gates`.

## Return

`git format-patch cf87ef1f`, and `WrOS-Neon-result-r60.zip` with the patches, `NEON_REPORT.md` (the
change, a reply for the thread, the runs) and the check logs. Offer it as a download here and
paste `NEON_REPORT.md` in the chat.
