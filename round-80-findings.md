# CodeRabbit findings, sixth round, PR #242 (against 6f81b43e)

## M1. `src/app/read/epub.rs:377`  (thread PRRT_kwDOVYH2zs7C5Jlc)

** Minor** · **Functional Correctness** · **Quick win**

**Keep reader edits open during a screen-setup restore.**

If a writer types a bookmark name while layout confirmation is pending, a changed-output result can discard that name. `load_project()` checks this predicate before restoring the setup (`src/display/desk.rs:648-665`), but it does not recognize the reader's `Panel::Label` or `Panel::Search`.

`save_paired_epub_place()` saves the reading record, not these editors. Restoration then drops the reader at `src/app/read/epub.rs:384`. The later replay modal check cannot preserve input that restoration already removed.

Defer setup restoration while a reader panel is open, as this code already does for import reviews. Keep restoring immediately when no panel is open.

## M2. `src/display/desk.rs:489`  (thread PRRT_kwDOVYH2zs7C5Jlk)

** Minor** · **Data Integrity & Integration** · **Quick win**

**Do not reopen an EPUB that the writer closed in Solo Read.**

With Read saved as the only view, close an open EPUB with Esc. `src/app/read/epub.rs:574-583` clears the live book, but `src/display/desk.rs:484-489` ignores the resulting `None`. Reopening the project restores the closed EPUB from the old hash.

Persist the cleared hash after an explicit close. Keep the saved hash if an EPUB merely fails to restore, and leave hidden layouts unchanged during a temporary Solo switch.

## M3. `src/display/desk.rs:497`  (thread PRRT_kwDOVYH2zs7C5Jlr)

** Minor** · **Stability & Availability** · **Heavy lift**

**Keep the confirmed pair until Sway confirms the close.**

When a close leaves one view, `src/display/desk.rs:497-499` clears the confirmed pair before Sway checks that the primary is fullscreen. If the check fails, fallback has no pair to restore. The writer stays in Solo, but the old pair remains on disk and returns on reopening the project.

Keep the last confirmed layout and mode separately while closing the companion surfaces. If Solo fails, recreate the pair from that snapshot. If Solo succeeds, discard the snapshot and save the survivor.

## M4. `src/display/desk.rs:1035`  (thread PRRT_kwDOVYH2zs7C5Jlx)

** Minor** · **Functional Correctness** · **Quick win**

**Keep the divider in place on a click without a drag.**

On a migrated 5:95 split, pressing the grip sets both drag ratios to 50 (`src/display/desk.rs:1030-1035`). `preview_ratio` clamps the requested value to 100 even if the pointer never moved. Releasing the grip also commits 100 through `src/app/layout.rs:643-652`. A click can therefore move the divider and replace the saved ratio.

Track whether the pointer moved before previewing or committing. Keep the size limits for actual drags.
