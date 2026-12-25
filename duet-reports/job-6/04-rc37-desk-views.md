DUET REPORT 6 claude/rc37-desk-views bff045e817bc92b27be6483710cf70024f405e80

Compiled: yes (whole workspace, all targets; default features and grimoire-tui --no-default-features).
- cargo fmt --all --check: clean
- clippy --workspace --all-targets -D warnings: FAILS (the 4 from desk, plus 4 new in grimoire-tui)
- clippy -p grimoire-tui --no-default-features -D warnings: FAILS, same
- cargo test --workspace --no-fail-fast: 3837 passed, 15 failed, 14 ignored
- cargo test -p grimoire-tui --no-default-features: 1680 passed, 14 failed, 8 ignored
- typst test: skipped, typst not installed

From the code, new on this branch (found with duet/fix-rc37-desk applied; all other lints are then clean):
1. src/app/layout/tabs.rs:263:19 dead_code, "method `behind` is never used" (`pub(crate) fn behind(&self, view: DeskView) -> bool`). Not called on boxes or editor either.
2. src/app/layout/screens.rs:131:9 clippy::wrong_self_convention: `to_next_screen(&mut self, screens, on)` — `to_*` methods are expected to take `&self`.
3. src/app/layout/screens.rs:192:34 clippy::wrong_self_convention: `to_next_screen(&mut self, current: DeskView)`.
4. src/desk_views_ui_tests.rs:145:38 clippy::unnecessary_mut_passed: `ui::draw_top_bar(f, &mut d.app)` — draw_top_bar takes `&App`; use `&d.app`.
Options for 1-3 (naming and an unfinished method, so not decided here): delete `behind` or use it; rename the two methods, e.g. `move_to_next_screen`, or `#[expect(clippy::wrong_self_convention, reason = "...")]`. My pick: rename, and delete `behind` unless a later branch needs it.
Carried over: the 4 lints and test_isolation failure from desk.

Tests: the remaining failures are the machine ones (pdf_review x3, prose_ui_tests x10, unlock_pty timing). a_project_is_moved_once passed this time.
