DUET REPORT 6 claude/rc37-desk 1a4110cea5ff18ca58d8ae379c12149e241ebc47

Compiled: yes (whole workspace, all targets; default features and grimoire-tui --no-default-features).
- cargo fmt --all --check: clean
- clippy --workspace --all-targets -D warnings: FAILS (4 errors from the code; 3 carried over from storage-design, 1 new)
- clippy -p grimoire-tui --no-default-features -D warnings: FAILS, same errors
- cargo test --workspace --no-fail-fast: 3806 passed, 16 failed, 14 ignored
- cargo test -p grimoire-tui --no-default-features: 1651 passed, 14 failed, 8 ignored
- typst test: skipped, typst not installed

From the code:
1. Carried over from storage-design: crates/grimoire-core/src/typst_text.rs:873:12 (clippy::question_mark), crates/grimoire-book/src/judge.rs:136:14 (needless_range_loop), crates/grimoire-book/src/judge_sim.rs:76:12 (type_complexity).
2. New: src/display/desk.rs:511:29 clippy::question_mark, "this block may be rewritten with the `?` operator": `if flight.solo_rollback.is_none() { return None; }` -> `flight.solo_rollback.as_ref()?;`.
3. Carried over: grimoire-tui --test test_isolation set_data_dir_occurrences_are_all_reviewed, crates/grimoire-book/src/convert_tests.rs:8 unreviewed.
4. Intermittent: grimoire-book convert::tests::a_project_is_moved_once (crates/grimoire-book/src/convert_tests.rs:61): `left: None, right: Some(".../The Lamp (new)")`. Passed 3/3 when the convert tests ran alone and passed on storage-design. Likely cause: `convert::remember` (crates/grimoire-book/src/convert.rs:213) reads, changes and rewrites the shared moved-to-new-format.json in the data folder with no lock, and the convert tests share one data folder per process (own_data). Two conversions at the same moment can drop each other's entry, so `moved_to` without the note finds nothing. Suggested fix: hold a process-wide `static Mutex<()>` around the read-modify-write in `remember` (and a file lock if two app processes can convert at once).

Suggested fix: branch duet/fix-rc37-desk (commit 4e47779) = the storage-design fixes + the desk.rs change. With it both clippy runs are clean and test_isolation passes 8/8. The remember() race is not in the patch.

From this machine (same as before): pdf_review x3 (no pdfium, no WROS_PDFIUM_LIB gate in pdf_review.rs), prose_ui_tests x10 (no pinned Python runtime), unlock_pty a_console_that_goes_away_ends_with_nothing_written (timing under load; leaves a `wros-boot unlock` process behind each time it fails).
