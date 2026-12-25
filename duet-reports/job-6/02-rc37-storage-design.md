DUET REPORT 6 claude/rc37-storage-design 9f89ef59788ee51cede0c89e0d0793b5bb65f774

Compiled: yes (whole workspace, all targets; default features and grimoire-tui --no-default-features).
- cargo fmt --all --check: clean
- clippy --workspace --all-targets -D warnings: FAILS, 3 errors from the code (the first one stops every crate that depends on grimoire-core, so the other two only show once it is fixed)
- clippy -p grimoire-tui --no-default-features -D warnings: FAILS, same errors
- cargo test --workspace --no-fail-fast: 3784 passed, 15 failed, 14 ignored
- cargo test -p grimoire-tui --no-default-features: 1629 passed, 14 failed, 8 ignored
- typst test: skipped, typst not installed

From the code:
1. crates/grimoire-core/src/typst_text.rs:873:12 clippy::question_mark, "this block may be rewritten with the `?` operator" (the `else if let Some(rest) = typst.strip_prefix("link(")` arm followed by `else { return None; }`).
2. crates/grimoire-book/src/judge.rs:136:14 clippy::needless_range_loop, "the loop variable `i` is used to index `bg`".
3. crates/grimoire-book/src/judge_sim.rs:76:12 clippy::type_complexity, "very complex type used" (`BTreeMap<String, Vec<(Place, (usize, u32))>>`).
4. Test grimoire-tui --test test_isolation set_data_dir_occurrences_are_all_reviewed (tests/test_isolation.rs:315): "crates/grimoire-book/src/convert_tests.rs:8: unreviewed `set_data_dir` occurrence". The new grimoire-book test helper `own_data` needs a REVIEWED entry. Its fingerprint is 0x167d_00e7_4253_a2ac (checked by computing the existing src/ui_tests.rs entry the same way, which matches).

Suggested fix: branch duet/fix-rc37-storage-design (commit c1db251, 4 files, +16 -6). With it, fmt is clean, both clippy runs are clean, test_isolation passes 8/8, grimoire-book tests pass 49/49, and grimoire-core typst_text tests pass.

From this machine (same as on renderers):
- ui_tests::pdf_review x3 (pdf_review.rs:114, :366, :555): no pdfium library; this file has no WROS_PDFIUM_LIB gate while src/ui_tests/pdf.rs does.
- ui_tests::prose_ui_tests x10 (prose_ui_tests.rs:18): no pinned Python runtime.
- wros-boot --test unlock_pty a_console_that_goes_away_ends_with_nothing_written (unlock_pty.rs:182, "wros-boot never exited"): failed again in the full run. Each failure leaves a `wros-boot unlock` process running on its pty after the test ends; on renderers the file passed 8/8 alone. Timing-sensitive; the SIGHUP may arrive before the program is ready for it. Baseline comparison will say whether it is new.
