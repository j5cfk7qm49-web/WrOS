DUET REPORT 6 claude/rc37-editor 7cc61d888f5e24bd52421fa9d421e5b934b2401c

Compiled: NO. `cargo check --workspace --all-targets --keep-going` stops with 5 errors in two crates, so no test ran (cargo test builds every target first).
- cargo fmt --all --check: FAILS, 1 diff (src/desk_bar_ui_tests.rs:289, the `assert!(found.at.width > 60, "wider than the view it was asked for in");` line wants wrapping)
- clippy (both feature sets): FAILS, cannot build
- cargo test --workspace and -p grimoire-tui --no-default-features: 0 run, build fails
- typst test: skipped, typst not installed

Compile errors (all of them that cargo check reaches):
1. crates/grimoire-core/src/export.rs:3653:20 E0061 "this function takes 2 arguments but 1 argument was supplied": `md_paragraphs(source)`; `md_paragraphs(s: &str, pictures: &Pictures)` (export.rs:1658) gained a `&Pictures` argument. lib test only.
2. crates/grimoire-core/src/export.rs:3870:13 E0061, same cause: `html_blocks(ordinary)`; `html_blocks(body: &str, pictures: &Pictures)` (export.rs:2636). lib test only.
3. crates/grimoire-core/src/export.rs:4497:13 E0061, same cause: `md_paragraphs(body)`. lib test only.
4. src/palette.rs:149:5 E0428 "the name `OutlineBeside` is defined multiple times": `Action` has `OutlineBeside` at line 10 (no doc comment) and again at line 149 (with "The outline beside the page, or the chapter alone."). Looks like a merge that kept both.
5. src/ui.rs:1606:21 E0433 "cannot find type `Color` in this scope": `Color::Rgb(r, g, b) => [r, g, b]`; ui.rs imports only `ratatui::style::{Modifier, Style}` and spells `ratatui::style::Color` in full elsewhere.

Suggested fix: tests call the two functions with `&Pictures::default()`; drop the undocumented `OutlineBeside` at palette.rs:10; write `ratatui::style::Color::Rgb` at ui.rs:1606; run cargo fmt. On branch duet/fix-rc37-editor together with the earlier mechanical fixes. Results of the full run with that patch follow below.

Second pass, with duet/fix-rc37-editor applied: it still does not compile. cargo check shows the errors that the first five hid:
6. src/app/chapter_alone.rs:14:5 E0592 "duplicate definitions with name `toggle_outline_beside`"; the other one is src/app/outline.rs:1373:5. That makes four E0034 "multiple applicable items in scope" at src/app.rs:3095:43, src/app.rs:3282:43, src/app/outline.rs:1673:30 and src/app/outline.rs:3505:13. Also warning "unreachable pattern" at src/app/overlays/menu.rs:455:9 (two `Action::OutlineBeside` help arms).
7. src/app.rs:6812:37 E0624 "method `inspector_wheel` is private": it is `pub(super)` in src/app/outline/inspector.rs:448 and called from app.rs. Making it `pub(crate)` fixes it (added to duet/fix-rc37-editor).

Cause of 4 and 6: two different features share one name. WrOS's `OutlineBeside` (outline.rs:1373) opens the project's tagged notes beside the manuscript, or a tile on the graphical desk ("Opens the project's tagged notes beside the manuscript."). Grimoire 0.10.1's `OutlineBeside` (chapter_alone.rs) is the setting *Settings › Writing › Editor › Outline while writing*: the outline stays beside the page, or the chapter has the screen until Tab ("Keeps the outline beside the page while you write, or gives the chapter the screen until you press Tab."). Removing one enum variant is not enough; one of the two needs a new name for its action, method and help text (for example WrOS's becomes `NotesBeside` / `toggle_notes_beside`). This is a product choice, so it is not patched and the tests were not run.
