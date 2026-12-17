# WrOS, Neon round 152c: four round-152 tests that fail when run

Round 152 (and 152b) are on `neon/sweep-r152`. A full test run outside your sandbox found four of
round 152's new tests failing. They never ran in the sandbox (the app's test binary can't link
there), so each needs checking against the code.

**Start from the current branch:** `git fetch origin neon/sweep-r152 && git checkout -B neon/sweep-r152 origin/neon/sweep-r152`.

In each line, `left` is what the code produced and `right` is what the test expected.

1. `app::today_tests::failed_settlement_undo_preserves_taken_text` (from 7b13fdb0, MAJ-C-013),
   `src/app.rs:7565`: left `"Original scene words.\n"`, right `"Chosen copy words.\n"`. So
   `settle_copy(copy, Settle::TakeCopy)` didn't take the copy here. Find out why: does the test set
   up the conflict copy so that `settle_copy` accepts it (name, project scan, an open scene, the
   MAJ-C-002 changes to how copies are published)? Fix the test if its setup is wrong, the code if
   taking a copy really fails.
2. `app::today_tests::restore_undo_round_trips_front_matter` (8775940f, MAJ-C-014), `src/app.rs:7694`:
   left `(Some("synopsis: Original synopsis\n"), "Original body.\n")`, right
   `(Some("---\nsynopsis: Original synopsis\n---\n"), ...)`. `split_frontmatter` returns the front
   matter **without** its `---` fences, so the test's expectation is wrong (also at line 7753).
   Compare against the inner text.
3. `app::today_tests::replace_requires_current_hit_set` (cab18ad6, MAJ-C-017), `src/app.rs:7991`:
   left `"beacon on the pier.\n"`, right `"lantern on the pier.\n"`. Work out whether the replace
   should have been refused (then the test's expectation is wrong) or whether the fix is
   incomplete.
4. `app::today_tests::destructive_edit_needs_history` (9b7b5676, MAJ-C-027), `src/app.rs:8186`:
   left `Some("synopsis: Scene A\n")`, right `Some("---\nsynopsis: Scene A\n---\n")`. Same as 2:
   `front` is stored without fences. Fix the test's `front_a`/`front_b` comparisons.

For 1 and 3, read the code paths carefully and explain in the report what happens step by step, since
you can't run the test. One commit per test, subject `Fix test <name>: <what was wrong>`, or
`Fix MAJ-C-0xx: <what>` if the code was wrong. No saved-format changes, no new dependencies.

**Building:** don't link the `grimoire-tui` test binary. Run `cargo check -j2 -p grimoire-tui --tests`
(with `CARGO_TARGET_DIR=/tmp/target-r152c`, `CARGO_INCREMENTAL=0`, debug info off) only if `df -h /`
shows at least 2 GB free, and paste its last lines in the report: it must say `Finished`. Delete the
target dir before packaging.

Deliver `WrOS-Neon-result-r152c.zip` (Python's `zipfile`) with `NEON_REPORT.md` and
`git format-patch origin/neon/sweep-r152..HEAD`. No credentials.
