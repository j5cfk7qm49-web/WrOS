Baseline: claude/rc37-grimoire-0.10.1 c6f05ae211b0ecbc52c84eee5a3ee47e1963262b

Compiled: yes. fmt clean, clippy clean (workspace and grimoire-tui --no-default-features).
- cargo test --workspace --no-fail-fast: 3755 passed, 14 failed, 14 ignored
- cargo test -p grimoire-tui --no-default-features: 1621 passed, 13 failed, 8 ignored

The 14 failures are the same set seen on every RC37 branch, so none of them is new in the drafts:
- ui_tests::pdf_review x3 (src/ui_tests/pdf_review.rs:114, :366, :555): no pdfium library on this machine; pdf_review.rs has no WROS_PDFIUM_LIB gate, unlike src/ui_tests/pdf.rs.
- ui_tests::prose_ui_tests x10 (src/prose_ui_tests.rs:18): no pinned Python runtime on this machine.
- wros-boot unlock_pty a_console_that_goes_away_ends_with_nothing_written (crates/wros-boot/tests/unlock_pty.rs:182, "wros-boot never exited"): fails in the full parallel run on this 4-CPU machine and passes when run alone. Each failure leaves a `wros-boot unlock` process running on its pty.

So on the draft branches, only these are new from the code: the lint errors, the test_isolation failure (storage-design onwards), the intermittent grimoire-book a_project_is_moved_once (seen once on desk), the formatting diffs (editor, history) and editor's compile errors.
