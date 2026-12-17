# WrOS, Neon round 164: Brain contracts and search

These batches were written by Astra (a separate reviewer) after a full scan of WrOS. They say "Codex
Astra" in places: the owner has given them to Neon, and Astra reviews your fixes afterwards. Ignore
any line about who runs GitHub VMs, which scripts to run on Windows, or who pushes: the coordinator
does all of that.

**Start from the current `origin/neon/sweep-r164`**:
`git fetch origin neon/sweep-r164 && git checkout -B neon/sweep-r164 origin/neon/sweep-r164`.

The findings are information: check each against the code.
- Fix the real ones, one commit each, with the regression test the batch names (it must fail without
  the fix). Subject: `Fix <finding id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working. No new dependencies.
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes, menu paths with `›`), then run
  `python3 -I tools/generate-keyboard-reference.py` and `python3 -I tools/check-wros.py`.
- Do not touch `apps/mobile`, `crates/grimoire-brain/src/storage.rs`, `bounded_store/` or
  `graph/bundle/` (held for a later decision).

**Saved formats:** do not add, remove or rename fields in anything WrOS saves. If a fix needs that,
stop on that finding and say so in the report instead.

**This is a queue.** Read `queue.md` on neon/prompts first
(https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/queue.md). Work down the
batches in order and take as many findings as you can; package when done or near your limit. Some
findings may already be fixed: if so name the commit and test and change nothing.

**Building, and the shared disk:** every Neon session shares one sandbox disk of about 4 GB.
Use `CARGO_TARGET_DIR=/tmp/target-r164`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`,
`CARGO_PROFILE_TEST_DEBUG=0`, `-j2`, and check `df -h /` first (under 1.5 GB free: don't build).
- Brain code: `cargo test -j2 -p grimoire-brain --features runtime --lib <test name>` (or `--test <file>`
  for its tests folder). Show each new test failing before its fix.
- Don't run workspace-wide clippy or link the `grimoire-tui` test binary. Delete `/tmp/target-r164`
  before you package. Never touch another session's `/tmp` folders.

Another Neon session works on Brain projection and rebuild tests at the same time. Stay in the files each batch lists.

Deliver `WrOS-Neon-result-r164.zip` (Python's `zipfile`) with `NEON_REPORT.md` (a table: finding id,
verdict, fix in a line, test, failure before the fix (as run, or as expected if you couldn't run it),
checks run) and `git format-patch origin/neon/sweep-r164..HEAD`. No credentials, and never ask for any.

# B15-contracts · section B

**Codex Astra low for local logic and repository fixtures.** Ordinary. GitHub VMs — none.

Files — crates/grimoire-brain/src/graph/mod.rs, crates/grimoire-brain/src/search.rs, crates/grimoire-brain/tests/bounded_markdown.rs, crates/grimoire-brain/tests/bounded_study.rs, crates/grimoire-brain/tests/graph_items.rs, crates/grimoire-brain/tests/graph_markdown.rs, crates/grimoire-brain/tests/graph_rules.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Use deterministic barriers, exact IDs and a second page. Demonstrate each test detects omitted work with a temporary local mutation. No production behavior changes.

Existing guards — keyset_paging_survives_deletes_and_edits_between_pages, a_stop_mid_export_leaves_the_prior_export_named_and_the_next_export_cleans_up, pagination_reserved_names_unfiled_links_and_invalid_destination

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### B · CR250-009 · Trivial · The module doc says the Outline stays on v1, but the code moves each library to graph reads at its first graph command

crates/grimoire-brain/src/graph/mod.rs — module documentation

Failure case — The comment says the Outline "stays on v1 until the graph replay, index and Go back release checks are complete". The code does something else. graph_active() returns true as soon as the library has any graph command. After that, outline_children reads placements from replay. The PR describes this same per-library switch. The comment will mislead anyone deciding where a new v1 writer is safe. Update it to describe the per-library switch.

First regression — crates/grimoire-brain/src/graph/mod.rs · rc36_cr250_009 — The module doc says the Outline stays on v1, but the code moves each library to graph reads at its first graph command. Exercise the comment says the Outline "stays on v1 until the graph replay, index and Go back release checks are complete".

Change — The module doc says the Outline stays on v1, but the code moves each library to graph reads at its first graph command. Update it to describe the per-library switch.

### B · CR253-035 · Trivial · Assert that paging returns every surviving match

crates/grimoire-brain/src/search.rs:502 — keyset_paging_survives_deletes_and_edits_between_pages

Failure case — Both checks pass if a page cursor skips n3 but still reaches n4. Assert that the second tag page contains exactly n3 and n4. For text, assert the full accumulated set, including the first hit read before its deletion. That checks the gap a cursor regression could introduce after the mutation.

First regression — crates/grimoire-brain/src/search.rs · rc36_cr253_035 — Assert that paging returns every surviving match. Exercise both checks pass if a page cursor skips n3 but still reaches n4.

Change — Assert that paging returns every surviving match. Assert that the second tag page contains exactly n3 and n4.

### B · CR253-018 · Minor · Use a PID that cannot belong to a live process

crates/grimoire-brain/tests/bounded_markdown.rs:350 — a_stop_mid_export_leaves_the_prior_export_named_and_the_next_export_cleans_up

Failure case — If PID 999 exists when this test runs on Linux, cleanup keeps both fixtures because it treats them as in use. The export can succeed and still fail both cleanup assertions. The temporary directory isolates the files, not the PID check. Use the same unreachable PID as the publisher's cleanup test.

First regression — crates/grimoire-brain/tests/bounded_markdown.rs · rc36_cr253_018 — Use a PID that cannot belong to a live process. Exercise if PID 999 exists when this test runs on Linux, cleanup keeps both fixtures because it treats them as in use.

Change — Use a PID that cannot belong to a live process. Use the same unreachable PID as the publisher's cleanup test.

### B · CR253-028 · Minor · Measure history materialization, not calls to one wrapper

crates/grimoire-brain/tests/bounded_markdown.rs:503 — preparing_an_export_leaves_reading_the_history_to_the_export_thread

Failure case — This test would still pass if preparation eagerly read the full history through read_graph_history_raw. Only graph_history increments the counter. The content assertions would also pass because the eagerly read revision would still exclude the later note. Instrument the shared history reader for this test, or add a dedicated counter for actual materialization.

First regression — crates/grimoire-brain/tests/bounded_markdown.rs · rc36_cr253_028 — Measure history materialization, not calls to one wrapper. Exercise this test would still pass if preparation eagerly read the full history through read_graph_history_raw.

Change — Count actual materialization beneath all wrappers during preparation and worker execution.

### B · CR253-036 · Trivial · Assert that the saved filter keeps all 10,001 matches

crates/grimoire-brain/tests/bounded_study.rs:588 — tag_study_handles_over_ten_thousand_matching_notes

Failure case — This test would still pass if Study silently kept only the first 10,000 matches. SQL sorts the serialized note keys, not the numeric clocks. A standalone sort of the fixture keys put the only due card sixth. Assert that session.filter_items() contains 10,001 IDs, and keep the due-card assertions.

First regression — crates/grimoire-brain/tests/bounded_study.rs · rc36_cr253_036 — Assert that the saved filter keeps all 10,001 matches. Exercise this test would still pass if Study silently kept only the first 10,000 matches.

Change — Assert that the saved filter keeps all 10,001 matches. Assert that session.filter_items() contains 10,001 IDs, and keep the due-card assertions.

### B · CR250-036 · Minor · Assert which commands take the delta path

crates/grimoire-brain/tests/graph_items.rs:1215 — advancing_by_one_local_command_matches_a_full_replay

Failure case — The total count can pass even if the middle create falls back to full replay. If delete instead takes a correct delta path, fast still reaches ten and both final assertions pass. Give each check call an expected path and assert the return from advance. Keep the full-replay comparison for accepted deltas and the unchanged-state check for refused deltas.

First regression — crates/grimoire-brain/tests/graph_items.rs · rc36_cr250_036 — Assert which commands take the delta path. Exercise the total count can pass even if the middle create falls back to full replay.

Change — Assert which commands take the delta path. Give each check call an expected path and assert the return from advance.

### B · CR250-077 · Trivial · Exercise a second page of outgoing links

crates/grimoire-brain/tests/graph_markdown.rs:989 — pagination_reserved_names_unfiled_links_and_invalid_destination

Failure case — This test sets page_size to 1, but the source note has only one outgoing edge. The cycle test has several edges and uses the default page size. Both tests would pass if the exporter stopped after its first outgoing page. Add a second edge to the same source here and assert that both links appear.

First regression — crates/grimoire-brain/tests/graph_markdown.rs · rc36_cr250_077 — Exercise a second page of outgoing links. Exercise this test sets page_size to 1, but the source note has only one outgoing edge.

Change — Exercise a second page of outgoing links. Add a second edge to the same source here and assert that both links appear.

### B · CR250-062 · Minor · Test non-blocking submission without a 100 ms scheduling assumption

crates/grimoire-brain/tests/graph_rules.rs:974 — coordinator_is_non_blocking_and_discards_late_and_stale_revision_completions

Failure case — A loaded CI runner can pause the test thread for 100 ms even when submit_reference returns without waiting for the worker. The elapsed-time assertion then fails for correct code. Hold the worker at a test-controlled barrier and verify that submission returns before releasing it. Keep a generous timeout only to fail the test if it hangs.

First regression — crates/grimoire-brain/tests/graph_rules.rs · rc36_cr250_062 — Test non-blocking submission without a 100 ms scheduling assumption. Exercise a loaded CI runner can pause the test thread for 100 ms even when submit_reference returns without waiting for the worker.

Change — Test non-blocking submission without a 100 ms scheduling assumption. Keep a generous timeout only to fail the test if it hangs.

## Boundaries and checks

Use deterministic barriers, exact IDs and a second page. Demonstrate each test detects omitted work with a temporary local mutation. No production behavior changes.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — test or comment changes only. No writer-facing change expected. Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.
