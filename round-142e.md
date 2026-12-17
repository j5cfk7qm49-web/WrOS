# WrOS, Neon round 142, part e: Outline and EPUB reattach

Rounds 141 to 143 are merged into `development`. Astra (a separate reviewer) kept reading Neon's
round 142 and 143 files line by line and found the Majors below. They go on `neon/sweep-r144`, which
now holds round 144 and the latest `development`. **Start from the current `origin/neon/sweep-r144`**:
`git fetch origin neon/sweep-r144 && git checkout -B neon/sweep-r144 origin/neon/sweep-r144`.

The findings are information: check each against the code.
- Fix the real ones, one commit each, with a test that fails without the fix (each finding names
  the test it wants). Subject: `Fix <finding id>: <what changed>`.
- **Show the test failing first:** run each new test before your fix and put the failure line in
  the report.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working, **and compile all the tests**: `cargo test --no-run` for the
  whole `grimoire-tui` binary must succeed. (Last round, part b changed a type and the older tests
  in the same file no longer compiled.)
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes, menu paths with `›`).

Your files: `src/app/outline.rs`, `src/app/outline/*.rs`, `src/app/read/epub_capture.rs`, their
tests, and the help topics for the Outline, export and the EPUB reader. Nothing else. Another Neon
session is working on the PDF reader and catalogue on a different branch. **Do not touch
`apps/mobile`.**

**The sandbox disk is shared with other Neon sessions** (about 4 GB, and a build takes up to 2).
Name your target dir for this round (`/tmp/target-r142e`), delete it when you finish, and if the
disk fills, delete your own target, wait a few minutes and retry. Don't skip the tests.

**Compile before you deliver:** one target dir, `-j2`, then
`cargo clippy --workspace --all-targets -- -D warnings`, your new tests and the existing tests of
the modules you touched.

Deliver `WrOS-Neon-result-r142e.zip` with `NEON_REPORT.md` (a table: finding id, verdict, fix
in a line, test, failure before the fix, result after, as actually run) and
`git format-patch origin/neon/sweep-r144..HEAD`. No credentials, and never ask for any.

## Astra's findings

### NREV-142-003 · Major · real

src/app/outline.rs:1663 on_desk_key dispatches Ctrl-Z/Y before on_brain_markdown_export_key. Move a placement, open Export Markdown, type a path and undo. undo_desk_input calls CommonplaceDesk::edit_history and can undo the persisted placement behind the prompt. With a draft behind it, Undo removes draft text instead. ConfirmReplace also lets history through. CR253-019 only protects paste.

Handle history at the modal first, including menu Undo. Route it to the path editor and consume it during confirmation. Leave background Running alone.

Use the placement setup in rc36_cr258_4958175098. Send Ctrl-Z through on_desk_key while editing the export path and again while confirming. Verify the placement and undo record remain intact and only the path changes.

### NREV-142-004 · Major · real

src/app/outline.rs:607 CommonplaceDesk::save only handles note and card drafts. Edit a PDF or EPUB note with Shift-E, type new words, switch to Write in solo mode and quit normally. App::save_before_leaving calls save_outline_panes, which returns success with the source edit still in memory. Reopening loses the edit. In the project side pane, switching books also discards it through close_project_pane.

Refuse a normal exit or project switch with a pending source edit and direct the writer to finish or cancel the form. Check both Outline slots.

Extend rc36_rb249_003 with a modified Shift-E form and try_quit after switching to Write. Assert exit is blocked and the words remain. Repeat with EPUB and with a side-pane project switch.

### NREV-142-005 · Major · real

src/app/outline/connections.rs:298–301,662–728 run_connection_action omits the panel guard added to run_outline_action. In Types and fields edit a field value, type new prose, then use Ctrl-K and choose Edit query. main.rs:1491 and palette.rs:592 allow this. open_panel replaces the entire stack, so Esc cannot recover the pending value. Reopening Edit query through Ctrl-K while composing a query also loses its text.

Refuse destructive panel replacement during input. Preserve the intentional Show placements push and return path.

Drive the actual palette from a field prompt with changed text, then verify the same text is still editable and can be saved. Repeat with a partially typed query.

### NREV-143-002 · Major · real

src/app/read/epub_capture.rs:336 on_outline_epub_edit_key saves the opening reference without checking for later changes. In Solo start Shift-R on a highlight, wait for the preview, switch to Outline and begin Shift-E on that note. Switch to Read, press v then Enter to save a point target, return to Outline and save the edited wording. The old highlight replaces the newly saved point. reader.rs:563 suspend keeps the retarget and bounded_store.rs:607,677 writes over the latest token.

Compare the original with the latest saved reference and note. Preserve the new target or keep the form open on a conflict.

Reverse the order in saving_a_new_target_keeps_note_edits_made_while_choosing_it. Keep Shift-E open across retarget confirmation, then save it and verify the point survives.

