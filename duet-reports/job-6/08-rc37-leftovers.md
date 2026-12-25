DUET REPORT 6 claude/rc37-leftovers 01bb3a9b02867eb86628f1703bf5ce87c9ea34fd

Built on claude/rc37-grimoire-0.10.1.
Compiled: yes (whole workspace, all targets; default features and grimoire-tui --no-default-features).
- cargo fmt --all --check: clean
- clippy --workspace --all-targets -D warnings: clean
- clippy -p grimoire-tui --no-default-features -D warnings: clean
- cargo test --workspace --no-fail-fast: 3763 passed, 14 failed, 14 ignored
- cargo test -p grimoire-tui --no-default-features: 1625 passed, 13 failed, 8 ignored
- typst test: skipped, typst not installed

From the code: nothing found.
From this machine, the same 14 as elsewhere:
- ui_tests::pdf_review x3 (src/ui_tests/pdf_review.rs:114, :366, :555): no pdfium library; this file has no WROS_PDFIUM_LIB gate.
- ui_tests::prose_ui_tests x10 (src/prose_ui_tests.rs:18): no pinned Python runtime.
- wros-boot unlock_pty a_console_that_goes_away_ends_with_nothing_written (crates/wros-boot/tests/unlock_pty.rs:182): timing under load; passes alone.
