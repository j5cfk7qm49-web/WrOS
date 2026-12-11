# CodeRabbit findings, seventh round, PR #242 (against 206a9497)

## N1. `assets/help/24-every-key.md:119`  (thread PRRT_kwDOVYH2zs7C7GEs)

** Minor** · **Functional Correctness** · **Quick win**

**Limit divider guidance when a box is open.**

A writer cannot widen a narrow tile with a divider while a box is open. The modal notice filter in `src/display/desk.rs:1150-1157` blocks divider keys and mouse input. Tell writers to use Ctrl-D for room or Esc to close the box in that case.

## N2. `src/app/layout.rs:874`  (thread PRRT_kwDOVYH2zs7C7GE2)

** Minor** · **Data Integrity & Integration** · **Quick win**

**Import the legacy pair only when the new record is absent.**

If the writer cannot traverse `desk-layouts/` but can still read `desk-pairs/`, the metadata check returns an access error. This branch treats that error as absence and opens the old pair. The write path rejects the same access error, so it does not overwrite the new record, but the writer sees a stale layout. Import only after a `NotFound` result. Keep read failures separate from absence.

## N3. `src/app/layout.rs:952`  (thread PRRT_kwDOVYH2zs7C7GE8)

** Minor** · **Functional Correctness** · **Quick win**

**Do not offer a split that would exceed the nesting limit.**

With Write beside Read over Outline, focus Read. The View menu offers **Open Study beside**, but the command fails because it would create a third container level (`src/app/layout.rs:379-380,1210`). **Open Study below** fits in the existing split and works. Use `check_open` when building the rows, or disable the row and show why it cannot run.

## N4. `src/display/desk.rs:405`  (thread PRRT_kwDOVYH2zs7C7GFB)

** Minor** · **Stability & Availability** · **Quick win**

**Restore the pair if the EPUB closes during a failed Solo request.**

Close Write from a confirmed Write/Read pair, then press Esc to close the EPUB before the Solo reply. Esc clears `saved.book` (`src/app/read/epub.rs:586-598`), but it does not change the requested placement. If fullscreen fails, the full-layout comparison at `src/display/desk.rs:382` now rejects the rollback. The desk stays in Solo instead of recreating the last confirmed pair. The same fullscreen failure restores the pair if the writer did not press Esc.

Match the rollback against the placement request, not the EPUB hash. When restoring the pair, preserve the explicit EPUB close.

## N5. `src/display/desk.rs:472`  (thread PRRT_kwDOVYH2zs7C7GFG)

** Minor** · **Data Integrity & Integration** · **Quick win**

**Resume saving after the original screens are confirmed again.**

Move a divider while Read is open. If an EPUB Search panel opens and a dock connects before Sway replies, the desk accepts the new geometry but clears `pending` without saving. If the writer then unplugs the dock and closes Search, fresh discovery reports the original setup. `load_project` returns early at `src/display/desk.rs:683-684`, and the already-confirmed layout does not trigger another write. Reopening the project can restore the old divider position.

Keep the save pending separately from the applied geometry. After discovery confirms the original setup, revalidate and save the current layout. If discovery confirms a different setup, keep the existing reload guard.

## N6. `src/display/desk.rs:512`  (thread PRRT_kwDOVYH2zs7C7GFO)

** Minor** · **Stability & Availability** · **Heavy lift**

**Do not repeatedly rearrange Solo Read to remember an EPUB.**

After closing Write, open EPUB B in the remaining Read view while the saved record still names EPUB A. This metadata change starts a new Sway fullscreen request (`src/display/desk.rs:519-530`). If Sway keeps failing, fallback restores A in the layout record state but leaves B open. The next tick detects the same difference and starts another request. This repeats while Sway fails and B stays open.

Separate EPUB-only saves from surface placement. For an already confirmed Solo view, persist the hash without another fullscreen command once the screen setup is verified. Keep fullscreen confirmation for a close that changes the number of surfaces.

## N7. `src/display/desk.rs:660`  (thread PRRT_kwDOVYH2zs7C7GFY)

** Minor** · **Stability & Availability** · **Quick win**

**Keep the deferred screen restore pending if discovery fails.**

If the writer closes EPUB Search with the dock still connected, this branch clears `pending_setup` before the fresh query succeeds. A transient query failure then leaves the laptop layout on screen. The error path at `src/display/desk.rs:576-585` does not reschedule the restore because the project is already loaded. The writer must trigger another layout action or resize to prompt another check.

Retain the restore intent until discovery succeeds. Use a bounded retry or give the writer a direct way to retry without editing the layout.

## N8. `src/display/desk.rs:927`  (thread PRRT_kwDOVYH2zs7C7GFn)

** Minor** · **Functional Correctness** · **Quick win**

**Pass focus loss through the narrow-tile input filter.**

If a notice-only Write tile loses keyboard focus, `notice_input` drops `Event::FocusLost`. The app therefore skips clearing the hover state and pausing its activity clock (`src/main.rs:1242-1245`). If the writer returns to the same scene and edits within the idle limit, the clock can count the time away as writing activity.

Route focus loss to the normal handler before filtering content input. Keep blocking edits, paste, and content clicks on the notice.

## N9. `src/display/desk.rs:1195`  (thread PRRT_kwDOVYH2zs7C7GFz)

** Minor** · **Functional Correctness** · **Quick win**

**Keep the focus from a click made after a queued open.**

From Write beside Read, choose **Open Outline below**, then click Read while screen discovery is pending. The click updates focus but does not cancel the queued open. A same-setup reply replays the open and activates Write again (`src/display/desk.rs:630-633`, `src/app/outline.rs:1008-1010`). Super+2 cancels the same queued open through `src/app/layout.rs:910-913`.

Use the same cancellation rule when writer input activates a different view. Keep queued closes tied to their captured view.

## N10. `src/ui_tests.rs:14712`  (thread PRRT_kwDOVYH2zs7C7GF6)

** Major** · **Stability & Availability** · **Quick win**

**Give the two reader-panel tests different project directories.**

The workspace test run can fail when the bookmark and search tests run concurrently. Both call this helper with the same project tag. `book()` builds the directory from that tag and the process ID, then removes and recreates it (`src/ui_tests.rs:27-34`). One test can therefore delete the other test's project during setup or use.

Choose a different tag for each `bookmark` value, or allocate a unique project directory per invocation. Keep both panel cases enabled.
