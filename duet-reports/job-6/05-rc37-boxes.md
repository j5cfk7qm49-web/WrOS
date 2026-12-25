DUET REPORT 6 claude/rc37-boxes 225cb8c7940b1e4119a165cad5ecf5f100647ed6

Compiled: yes (whole workspace, all targets; default features and grimoire-tui --no-default-features).
- cargo fmt --all --check: clean
- clippy --workspace --all-targets -D warnings: FAILS (carried-over errors plus 14 new)
- clippy -p grimoire-tui --no-default-features -D warnings: FAILS, same
- cargo test --workspace --no-fail-fast: 3928 passed, 15 failed, 14 ignored
- cargo test -p grimoire-tui --no-default-features: 1758 passed, 14 failed, 8 ignored
- typst test: skipped, typst not installed

From the code, new on this branch (lints found with the earlier fixes applied):
1. crates/grimoire-core/src/sessions.rs:1737:9 "this lint expectation is unfulfilled" and :1774:13 "use of `eprintln!`" (clippy::print_stderr). The `#[expect(clippy::print_stderr, ...)]` sits on the test `a_scene_is_found_again_wherever_it_went`, but the `eprintln!` is in the helper `fn book`. Moving the attribute onto `fn book` fixes both (in the patch below).
2. src/hint.rs:192:9, :198:19, :207:19 clippy::expect_used, `rows.last_mut().expect("a row")` x3. Options: `let Some(row) = rows.last_mut() else { ... }`, or build `rows` so the last row is held as a value, or `#[expect(clippy::expect_used, reason = "rows starts with one row and never shrinks")]`. Not patched.
3. Dead code, unused on boxes and still unused on editor:
   - src/app/overlays/kit.rs:41:12 method `open_low`
   - kit.rs:390:15 fn `search`; :436:15 fn `keyed_row`; :448:19 struct `Choice`; :456:15 fn `choices_rows`; :466:15 fn `choices`; :778:19 struct `Ask`; :789:12 method `draw`; :819:18 const `ASK_W`
   - src/app/overlays/shelf.rs:570:4 fn `short_path`
   Looks like an overlay kit written ahead of its callers. Options: wire it up, delete what has no caller, or `#[expect(dead_code, reason = "...")]` until the callers land. Not patched.
4. Carried over from desk-views: tabs.rs:263 `behind` unused, screens.rs:131 and :192 `to_next_screen` naming.
5. Carried over: test_isolation (convert_tests.rs:8) and the lints fixed on duet/fix-rc37-desk.

Patch for the mechanical ones (storage-design + desk + desk-views `&mut` + sessions.rs attribute move): branch duet/fix-rc37-boxes. Items 2-4 are left for the author.

Tests: only the machine failures (pdf_review x3, prose_ui_tests x10, unlock_pty timing) plus test_isolation.
