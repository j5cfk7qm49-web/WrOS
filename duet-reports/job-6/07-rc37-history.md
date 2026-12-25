DUET REPORT 6 claude/rc37-history 86280f0385ba8ede1d3d065484118d8ab9a121f8

Built on storage-design.
Compiled: yes (whole workspace, all targets; default features and grimoire-tui --no-default-features).
- cargo fmt --all --check: FAILS, 1 diff: crates/grimoire-book/src/store_tests.rs:476, `assert!(!root.join("manuscript/01-Part/01-Harbour/09-Dawn.md").exists());` wants wrapping.
- clippy --workspace --all-targets -D warnings: FAILS, the 3 storage-design errors (typst_text.rs:873, judge.rs:136, judge_sim.rs:76). Nothing new: with duet/fix-rc37-storage-design applied, both clippy runs are clean.
- cargo test --workspace --no-fail-fast: 3786 passed, 15 failed, 14 ignored
- cargo test -p grimoire-tui --no-default-features: 1629 passed, 14 failed, 8 ignored
- typst test: skipped, typst not installed

From the code: only what storage-design already has (3 clippy errors and test_isolation for crates/grimoire-book/src/convert_tests.rs:8), plus the formatting diff.
From this machine: pdf_review x3, prose_ui_tests x10, unlock_pty timing, as before.

Suggested fix: branch duet/fix-rc37-history = storage-design fixes + cargo fmt.
